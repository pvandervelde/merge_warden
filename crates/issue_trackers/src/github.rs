//! The `github` adapter — the zero-config default every repository gets
//! (Task 7.0 of the issue-tracker abstraction, ADR-007 /
//! [issue-tracker.md §1/§4/§5](../../../../docs/spec/interfaces/issue-tracker.md)).
//!
//! [`GitHubAdapter`] resolves [`WorkItemReference`]s against GitHub's REST
//! API through the same `github_bot_sdk::client::InstallationClient` /
//! installation credential `crates/developer_platforms` already uses for
//! issue-metadata propagation — this crate does not roll its own GitHub
//! REST client or re-authenticate independently.
//!
//! # State mapping (issue-tracker.md §4, GitHub row)
//!
//! `issue.state` is exactly `"open"` or `"closed"` (confirmed from the SDK's
//! own `Issue` struct, `github_bot_sdk::client::issue::Issue::state: String`)
//! and maps 1:1 onto [`WorkItemState`](crate::WorkItemState) — there is no
//! third native value to account for.
//!
//! # Cross-project / `GitHubRepository` routing (issue-tracker.md §5)
//!
//! [`GitHubAdapter`] is constructed with a default `(owner, repo)` pair —
//! the PR's own repository for [`TrackerConfig::GitHub`], or the
//! configured override for [`TrackerConfig::GitHubRepository`] (§5 point 5;
//! see [`select_github_adapter`]). `resolve` routes to
//! `reference.cross_project`'s target instead, when present — that explicit
//! target always wins over whichever default the adapter was constructed
//! with (§5 point 5's last sentence), including over a configured
//! `GitHubRepository` override.
//!
//! [`parse_cross_project_reference`] recognises the `owner/repo#N` text
//! shape (matching the charset `core::checks::extract_closing_issue_reference`
//! already uses for `IssueReference::CrossRepo`:
//! `[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+#\d+`) but is deliberately **not** wired
//! into any "extract a reference from a live PR body" pipeline here — that
//! pipeline is Task 10's responsibility. It operates on an already-isolated
//! reference token (the caller is expected to have located the candidate
//! substring first), not on an arbitrary PR body, which is why it requires
//! a full match of the whole input rather than searching for the shape
//! inside surrounding prose.
//!
//! # Known SDK limitation — §6 outbound-request hardening (Task 7.4)
//!
//! Every other adapter in this crate builds its own `reqwest::Client`
//! through `crate::http`, which unconditionally disables automatic
//! redirect-following (§6 point 2) and caps the response body while
//! streaming it (§6 point 5). **This adapter cannot do either of those
//! things**: `github_bot_sdk::client::GitHubClientBuilder::build()` (SDK
//! version 0.2.1, the version pinned by this workspace) constructs its own
//! internal `reqwest::Client` and does not expose any way to inject a
//! custom one, set a redirect policy, or stream/cap the response body —
//! `GitHubClient::http_client()` is `pub(crate)` inside the SDK crate, not
//! reachable from here.
//!
//! This is **not** unmitigated, however: `reqwest`'s own *default* redirect
//! policy (the one the SDK gets, since it never calls `.redirect(...)`)
//! unconditionally strips the `Authorization`/`Cookie`/`Proxy-Authorization`/
//! `WWW-Authenticate` headers on any redirect that crosses host, port, or
//! scheme (`reqwest-0.13.5/src/redirect.rs::remove_sensitive_headers`,
//! called unconditionally from the redirect-following code path regardless
//! of which `Policy` is installed) — see `github_tests.rs`'s
//! `test_reqwest_default_redirect_policy_strips_authorization_header_on_cross_origin_redirect`
//! for an empirical, non-mocked-at-the-adapter-level proof of this using a
//! bare `reqwest::Client` built the same way the SDK builds its own. A
//! same-host, same-port, same-scheme redirect on `api.github.com` itself
//! (this adapter's only ever target host) would *not* strip the header —
//! but that is a risk GitHub's own infrastructure would have to introduce,
//! not one this adapter's configuration surface can create (unlike the
//! `base_url`-bearing adapters in `crate::http`, which must defend against
//! an operator- or repository-supplied `base_url` doing so).
//!
//! The §6 point 5 response-size cap genuinely has no mitigation here: a
//! malicious or malfunctioning `api.github.com` response of unbounded size
//! would be buffered in full by the SDK's internal client before this
//! adapter ever sees it. This is flagged here, deliberately, for the
//! Security Reviewer's attention — it is an accepted, SDK-version-specific
//! limitation of Task 7's scope, not an oversight silently left untested.
//! §6 point 4 (timeout) *is* achievable, but only at the point the shared
//! `InstallationClient` is originally constructed (via `ClientConfig`,
//! which defaults to a 30s timeout) — a decision that belongs to whichever
//! code constructs the `InstallationClient` passed into
//! [`GitHubAdapter::new`]/[`select_github_adapter`], not to this module.

use async_trait::async_trait;
use github_bot_sdk::client::InstallationClient;

use crate::config::{TrackerConfig, TrackerKind};
use crate::{
    CrossProjectHint, IssueTrackerError, IssueTrackerProvider, WorkItemReference,
    WorkItemResolution,
};

/// The zero-config default [`IssueTrackerProvider`] every repository gets
/// (`TrackerConfig::GitHub`), or the adapter selected for
/// `TrackerConfig::GitHubRepository` — both are the same underlying
/// implementation, differing only in which `(owner, repo)` pair `resolve`
/// targets by default when `reference.cross_project` is `None`. See
/// [`select_github_adapter`] for the construction path that distinguishes
/// the two.
pub struct GitHubAdapter {
    /// The authenticated GitHub App installation client used for every
    /// outbound request this adapter makes. Never re-authenticates
    /// independently — reuses whichever installation credential
    /// `developer_platforms` already established for this PR's
    /// repository.
    client: InstallationClient,
    /// Default repository owner targeted by `resolve` when
    /// `reference.cross_project` is `None` — the PR's own repository for
    /// `TrackerConfig::GitHub`, or the configured override's owner for
    /// `TrackerConfig::GitHubRepository`.
    owner: String,
    /// Default repository name targeted by `resolve` when
    /// `reference.cross_project` is `None` — see `owner`'s doc comment for
    /// which value this is for each `TrackerConfig` variant.
    repo: String,
}

impl GitHubAdapter {
    /// Builds a [`GitHubAdapter`] targeting `(owner, repo)` by default
    /// (absent an explicit `reference.cross_project` hint), using `client`
    /// for every outbound request.
    pub fn new(
        client: InstallationClient,
        owner: impl Into<String>,
        repo: impl Into<String>,
    ) -> Self {
        Self {
            client,
            owner: owner.into(),
            repo: repo.into(),
        }
    }
}

#[async_trait]
impl IssueTrackerProvider for GitHubAdapter {
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        // Intentionally incomplete (TDD RED): this never actually calls
        // `self.client`, never routes `reference.cross_project` to a
        // different repository, and never parses `reference.key` into a
        // numeric issue number. See `github_tests.rs` for the full
        // adversarial/contract suite this stub is not yet expected to
        // satisfy — GREEN must:
        //   1. Determine the target `(owner, repo)`: `reference.cross_project`
        //      when present (splitting its `project` field on `/`, falling
        //      back to `Ok(WorkItemResolution::NotFound)` defensively if it
        //      is not a well-formed `owner/repo` pair), else `self.owner`/
        //      `self.repo`.
        //   2. Parse `reference.key` as a `u64` issue number.
        //   3. Call `self.client.issues().get(owner, repo, issue_number)`.
        //   4. Map the result per issue-tracker.md §4's GitHub row and the
        //      `ApiError` table in this module's own doc comment:
        //      `Ok(issue)` → `issue.state.as_str()` `"open"`/`"closed"` →
        //      `WorkItemState::Open`/`Closed`; `Err(ApiError::NotFound)` →
        //      `Ok(WorkItemResolution::NotFound)` (not an `Err`);
        //      `Err(ApiError::AuthenticationFailed | AuthorizationFailed)` →
        //      `Err(IssueTrackerError::AuthenticationFailed(_))`; every other
        //      `ApiError` variant → `Err(IssueTrackerError::RequestFailed(_))`.
        let _ = (&self.client, &self.owner, &self.repo, reference);
        Ok(WorkItemResolution::NotFound)
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::GitHub
    }
}

/// Recognises the `owner/repo#N` cross-project reference shape — the same
/// charset `core::checks::extract_closing_issue_reference` already uses for
/// `IssueReference::CrossRepo` (`[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+#\d+`) — and
/// produces a [`CrossProjectHint`] carrying the `owner/repo` portion.
///
/// Operates on `text` as a whole (a full match, not a substring search):
/// this function is intended to be called with an already-isolated
/// reference token, not an arbitrary PR body — locating that token within
/// surrounding prose is a different concern (Task 10's pipeline), which
/// this function is deliberately not wired into.
///
/// Returns `None` when `text` does not match the shape exactly, including
/// when the issue-number suffix or `#` separator is missing, when either
/// segment is empty, or when either segment contains a character outside
/// the permitted charset.
pub fn parse_cross_project_reference(text: &str) -> Option<CrossProjectHint> {
    // Intentionally incomplete (TDD RED): always rejects. See
    // `github_tests.rs` for the Tier 1/2/3 suite this stub is not yet
    // expected to satisfy — GREEN must implement the `owner/repo#N` match
    // described in this function's own doc comment.
    let _ = text;
    None
}

/// Task 7.6's minimal selection path: given a repository-controlled
/// [`TrackerConfig`] and an already-authenticated `InstallationClient`,
/// returns the configured [`GitHubAdapter`] when `config` resolves to
/// [`TrackerKind::GitHub`] (i.e. [`TrackerConfig::GitHub`] or
/// [`TrackerConfig::GitHubRepository`]), or `None` for every other kind —
/// those are out of scope for this crate until Task 9's adapters exist, and
/// the full operator/repository factory (naming a `profile`, validating it
/// against the right `TrackerKind`, etc.) is Task 8's responsibility, not
/// this function's.
///
/// `pr_owner`/`pr_repo` name the repository hosting the pull request being
/// evaluated: used verbatim for [`TrackerConfig::GitHub`] (the PR's own
/// repository is the whole point of that variant), and overridden by
/// `config`'s own `owner`/`repo` fields for
/// [`TrackerConfig::GitHubRepository`] (issue-tracker.md §5 point 5).
pub fn select_github_adapter(
    config: &TrackerConfig,
    client: InstallationClient,
    pr_owner: &str,
    pr_repo: &str,
) -> Option<GitHubAdapter> {
    // Intentionally incomplete (TDD RED): always declines to select this
    // adapter, regardless of `config`. See `github_tests.rs` for the Tier 1
    // selection-path tests this stub is not yet expected to satisfy — GREEN
    // must match `TrackerConfig::GitHub` and `TrackerConfig::GitHubRepository`
    // per this function's own doc comment, returning `None` only for every
    // other variant.
    let _ = (config, client, pr_owner, pr_repo);
    None
}

#[cfg(test)]
#[path = "github_tests.rs"]
mod tests;
