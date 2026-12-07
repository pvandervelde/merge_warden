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
use github_bot_sdk::error::ApiError;

use crate::config::{TrackerConfig, TrackerKind};
use crate::{
    CrossProjectHint, IssueTrackerError, IssueTrackerProvider, WorkItemReference,
    WorkItemResolution, WorkItemState,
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
        // 1. Determine the target (owner, repo): an explicit
        //    `reference.cross_project` hint always wins over this adapter's
        //    own configured default — including over a configured
        //    `GitHubRepository` override (issue-tracker.md §5 point 5's
        //    last sentence). A malformed hint (not a well-formed
        //    `owner/repo` pair) is handled defensively as `NotFound` rather
        //    than panicking or silently falling back to `self.owner`/
        //    `self.repo`.
        let (owner, repo): (&str, &str) = match &reference.cross_project {
            Some(hint) => match split_owner_repo(&hint.project) {
                Some(pair) => pair,
                None => return Ok(WorkItemResolution::NotFound),
            },
            None => (self.owner.as_str(), self.repo.as_str()),
        };

        // 2. Parse the native key as the `u64` issue number the SDK's
        //    `issues().get()` requires. A non-numeric or empty key fails
        //    fast, without spending a network round trip — this adapter's
        //    own design decision, not dictated by the interface spec.
        let issue_number: u64 = match reference.key.parse() {
            Ok(number) => number,
            Err(_) => {
                return Err(IssueTrackerError::RequestFailed(format!(
                    "GitHub issue key {:?} is not a valid issue number",
                    reference.key
                )));
            }
        };

        // 3. Call the shared installation credential's issues client.
        match self.client.issues().get(owner, repo, issue_number).await {
            // 4. Map per issue-tracker.md §4's GitHub row: `"open"`/
            //    `"closed"` are the only two native values the SDK's
            //    `Issue::state` ever carries.
            Ok(issue) => match issue.state.as_str() {
                "open" => Ok(WorkItemResolution::Found {
                    state: WorkItemState::Open,
                }),
                "closed" => Ok(WorkItemResolution::Found {
                    state: WorkItemState::Closed,
                }),
                other => Err(IssueTrackerError::RequestFailed(format!(
                    "unexpected GitHub issue state: {other:?}"
                ))),
            },
            Err(error) => {
                let message = error.to_string();
                match error {
                    // Not an error — also covers an inaccessible
                    // cross-project target, since a repository the
                    // installation cannot see 404s the same way a
                    // non-existent issue does.
                    ApiError::NotFound => Ok(WorkItemResolution::NotFound),
                    ApiError::AuthenticationFailed | ApiError::AuthorizationFailed => {
                        Err(IssueTrackerError::AuthenticationFailed(message))
                    }
                    _ => Err(IssueTrackerError::RequestFailed(message)),
                }
            }
        }
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::GitHub
    }
}

/// Splits a `cross_project.project` hint's `"owner/repo"` text into its two
/// segments, defensively — used by [`GitHubAdapter::resolve`] rather than
/// [`parse_cross_project_reference`] because the hint has already had its
/// `#N` suffix stripped by whichever extraction pipeline produced the
/// [`CrossProjectHint`] in the first place (Task 10's responsibility, not
/// this module's); `parse_cross_project_reference` requires that suffix to
/// match at all, so it is the wrong tool for this already-isolated value.
///
/// Returns `None` when `project` does not contain exactly one `/` separating
/// two non-empty segments — a leading/trailing/missing/duplicated `/`,
/// however it occurs, is rejected rather than guessed at.
///
/// # Security (Task 11.0 audit — confused-deputy dot-segment traversal)
///
/// Also rejects `owner`/`repo` when either is a WHOLE `.` or `..` segment
/// (e.g. `project == "../.."`). This function must not trust its caller:
/// `CrossProjectHint.project` crosses the `core`/`issue_trackers` crate
/// boundary as a plain, unvalidated `String`, and this is this adapter's own
/// last line of defence before the value reaches
/// `github_bot_sdk::client::issue::IssueOperations::get`, whose internal
/// `format!` + `reqwest::Url::parse` request-path construction applies
/// RFC3986 dot-segment normalisation — collapsing `/repos/../../issues/5`
/// to `/issues/5` and redirecting the bot's authenticated request to a
/// different API endpoint entirely. Only a WHOLE segment match is rejected —
/// a literal `.` WITHIN a longer segment (e.g. `"my.org"`) remains a valid,
/// pre-existing naming convention and must continue to be accepted.
fn split_owner_repo(project: &str) -> Option<(&str, &str)> {
    let slash_index = project.find('/')?;
    let (owner, rest) = (&project[..slash_index], &project[slash_index + 1..]);
    if rest.contains('/') {
        return None;
    }
    if owner.is_empty() || rest.is_empty() {
        return None;
    }
    if owner == "." || owner == ".." || rest == "." || rest == ".." {
        return None;
    }
    Some((owner, rest))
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
///
/// # Security (Task 11.0 audit — confused-deputy dot-segment traversal)
///
/// The charset check below (`in_charset`) validates the character SET of
/// each segment only — every character of `.` and `..` is individually
/// permitted (`.` is explicitly allowed for dotted repository names such as
/// `"my.org"`), so the charset check alone is **not** sufficient defense
/// against a WHOLE segment that is exactly `.` or `..`. A dedicated
/// whole-segment check below rejects that shape explicitly, independently
/// of (and in addition to) [`split_owner_repo`]'s own equivalent guard —
/// this function must not rely solely on a callee it happens to delegate
/// to for a security-relevant rejection. Without this, text such as
/// `"../..#5"` would produce `Some(CrossProjectHint { project: "../.." })`,
/// which `GitHubAdapter::resolve` would forward unchecked into a request
/// whose path is subject to RFC3986 dot-segment normalisation, redirecting
/// the bot's authenticated GitHub API request to a different endpoint
/// entirely. Only a WHOLE segment match is rejected — a literal `.` WITHIN
/// a longer segment remains valid and must continue to be accepted.
pub fn parse_cross_project_reference(text: &str) -> Option<CrossProjectHint> {
    // `text` must contain exactly one `#`, with at least one ASCII digit
    // after it and nothing else.
    let hash_index = text.find('#')?;
    let (before_hash, after_hash) = (&text[..hash_index], &text[hash_index + 1..]);
    if after_hash.contains('#') {
        return None;
    }
    if after_hash.is_empty() || !after_hash.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    // Everything before the `#` must be a well-formed `owner/repo` pair —
    // exactly one `/` separating two non-empty segments.
    let (owner, repo) = split_owner_repo(before_hash)?;

    if owner == "." || owner == ".." || repo == "." || repo == ".." {
        return None;
    }

    let in_charset = |segment: &str| {
        segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    if !in_charset(owner) || !in_charset(repo) {
        return None;
    }

    Some(CrossProjectHint {
        project: format!("{owner}/{repo}"),
    })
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
    match config {
        TrackerConfig::GitHub => Some(GitHubAdapter::new(client, pr_owner, pr_repo)),
        TrackerConfig::GitHubRepository { owner, repo } => {
            Some(GitHubAdapter::new(client, owner, repo))
        }
        TrackerConfig::AzureDevOps { .. }
        | TrackerConfig::Jira { .. }
        | TrackerConfig::GitLab { .. }
        | TrackerConfig::Linear { .. } => None,
    }
}

#[cfg(test)]
#[path = "github_tests.rs"]
mod tests;
