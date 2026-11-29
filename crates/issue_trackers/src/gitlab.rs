//! The `gitlab` adapter — the third non-`github` [`IssueTrackerProvider`]
//! implementation (Task 9.3 of the issue-tracker abstraction, ADR-007 /
//! [issue-tracker.md §4/§5/§6/§9.1](../../../../docs/spec/interfaces/issue-tracker.md)).
//!
//! Follows the wiring pattern [`crate::azure_devops`] established in Task
//! 9.1 and [`crate::jira`] confirmed in Task 9.2: every outbound request
//! goes through [`crate::http::build_hardened_client`] (constructed once, at
//! [`GitLabAdapter::new`] time, from the operator-defined
//! [`TrackerProfile::GitLab`]) and every response body is read through
//! [`crate::http::send_and_read_capped`] (issue-tracker.md §6, full
//! checklist, no exemptions for this adapter).
//!
//! # RED-phase skeleton (Task 9.3 Tester)
//!
//! This module is written by the Tester as a compilable, intentionally-
//! unimplemented skeleton: [`GitLabAdapter::new`], [`GitLabAdapter::resolve`],
//! and [`IssueTrackerProvider::kind`] for this adapter all currently
//! `todo!()`. [`map_issue_state`] is likewise `todo!()`. The struct shape and
//! function signatures below are the actual design the Coder (Task 9.3 GREEN
//! phase) must implement against — `gitlab_tests.rs` exercises only this
//! public surface. This adapter is **not** wired into the Task 8 factory by
//! this task (that is Task 9.6's responsibility).
//!
//! # Single HTTP call per `resolve`
//!
//! `GET {base_url}/api/v4/projects/{id}/issues/{issue_iid}`
//!
//! `{id}` is GitLab's native project identifier parameter: it natively
//! accepts either a numeric project ID or a URL-encoded `"group/project"`
//! path string. This adapter always supplies the path-string form (either
//! the configured [`crate::config::TrackerConfig::GitLab::project_path`], or
//! the cross-project hint's `project` value — see "Cross-project routing"
//! below), never a numeric ID, so no separate project-ID lookup call is ever
//! needed. `{issue_iid}` is [`crate::WorkItemReference::key`] verbatim — the
//! issue's project-scoped internal ID (what a user writes as `#42` in
//! GitLab's own UI).
//!
//! `issue.state` is exactly `"opened"` or `"closed"` (issue-tracker.md §4's
//! GitLab row) — [`map_issue_state`] is the pure function translating it
//! into the tracker-agnostic [`WorkItemState`]. There is no third native
//! value to account for.
//!
//! # `%2F`-encoding of the project path — REQUIRED, not optional
//!
//! GitLab's `:id` path parameter requires the `"group/project"` string to
//! appear as a single URL path *segment*, with its internal `/` characters
//! percent-encoded as `%2F` — unlike an ordinary path segment where `/` is a
//! literal separator. [`crate::http::build_url_with_path_segments`] already
//! provides exactly this behaviour when the whole project path is passed as
//! **one** element of its `segments` slice (never split into multiple
//! elements): `reqwest::Url`'s `PathSegmentsMut::push` percent-encodes any
//! `/` character appearing *within* a pushed segment, since `/` is not a
//! member of that API's permitted-character set for a single segment. This
//! was confirmed empirically before this skeleton was written (see the Task
//! 9.3 Tester's report) — `build_url_with_path_segments(base_url,
//! &["api", "v4", "projects", "group/project", "issues", "42"])` produces
//! `.../projects/group%2Fproject/issues/42`, exactly as GitLab's API
//! requires. The Coder must call it this way — passing `project_path`
//! (or the cross-project hint's `project`) as a single `&str` element of the
//! `segments` slice, never pre-split on `/` into separate elements (which
//! would instead produce unencoded `/`-separated segments, breaking the
//! GitLab API's `:id` parameter parsing).
//!
//! # Cross-project routing (issue-tracker.md §5) — GitLab is NOT
//! defensive-only, unlike Jira/Azure DevOps/Linear
//!
//! GitLab is explicitly named in issue-tracker.md §5 point 1 as one of the
//! two tracker kinds (alongside GitHub) whose reference syntax can express a
//! cross-project prefix under a maintainer's custom pattern — this is a real,
//! supported routing decision, not merely a defensive backstop against an
//! invariant violation (contrast [`crate::jira::JiraAdapter::resolve`] /
//! [`crate::azure_devops::AzureDevOpsAdapter::resolve`], which both treat
//! `cross_project: Some(_)` as an impossible-in-correct-operation case and
//! return `NotFound` without ever consulting the hint's value).
//!
//! This adapter mirrors [`crate::github::GitHubAdapter::resolve`]'s
//! precedence rule exactly: if `reference.cross_project.is_some()`, the
//! lookup targets that hint's `project` value *instead of* the configured
//! `project_path` — the explicit cross-project target always wins. If
//! `cross_project` is `None`, the lookup targets the configured
//! `project_path`. There is no "malformed hint" defensive case analogous to
//! [`crate::github::split_owner_repo`]'s validation for this adapter: a
//! `CrossProjectHint.project` value is used verbatim as the `:id` parameter
//! (single path segment, `%2F`-encoded as described above) — GitLab's own
//! API will 404 for a value that does not name a real project, which this
//! adapter maps to `Ok(WorkItemResolution::NotFound)` the same way an
//! inaccessible or non-existent target is handled for the configured-path
//! case.
//!
//! An inaccessible cross-project target (the configured credential cannot
//! see that project) is indistinguishable, from this adapter's perspective,
//! from a non-existent issue or a non-existent project — GitLab's API 404s
//! for all three, and this adapter maps every 404 to
//! `Ok(WorkItemResolution::NotFound)` uniformly (issue-tracker.md §5 point
//! 3).
//!
//! # Open question — `CrossProjectHint.project`'s lack of validation
//!
//! [`crate::config::TrackerConfig::GitLab::project_path`] is
//! charset/traversal-validated by `crate::config::validate_scoping_identifier`
//! at config-resolution time (Task 4/6), before this adapter is ever
//! constructed. A `cross_project.project` value, by contrast, is **not**
//! routed through that validator anywhere in this task's scope — it
//! originates from matched PR text (a future maintainer-pattern match, Task
//! 11's responsibility), not from resolved repository configuration. This
//! adapter, per its Task 9.3 brief, routes whatever value it is given
//! verbatim (single `%2F`-encoded path segment) without adding new
//! validation logic of its own. Whether `cross_project.project` should be
//! charset/traversal-validated the same way `project_path` is (and if so,
//! where — inside this adapter, or upstream wherever the hint is produced)
//! is flagged here as an open question for Task 11 to resolve, not decided
//! either way by this task.
//!
//! # Auth: `PRIVATE-TOKEN: {token}` — GitLab's standard PAT header
//!
//! Not `Authorization: Bearer` — GitLab's REST API (GitLab.com and
//! self-managed alike) authenticates via a `PRIVATE-TOKEN` request header
//! carrying the raw PAT value. Token from
//! [`crate::http::read_auth_token`]`(auth_token_env, "gitlab")`, read fresh
//! on every [`GitLabAdapter::resolve`] call — never cached on `self`, never
//! logged, never embedded in any error message.
//!
//! # Error mapping
//!
//! - HTTP 404 → `Ok(WorkItemResolution::NotFound)` — covers both
//!   "issue doesn't exist" and "cross-project target inaccessible to this
//!   credential or non-existent," the same pattern as every other adapter's
//!   404 handling.
//! - HTTP 401/403 → `Err(IssueTrackerError::AuthenticationFailed)`, via
//!   [`crate::http::is_authentication_failure`].
//! - Any other non-2xx, network error, timeout, oversized response, or
//!   JSON-parse failure → `Err(IssueTrackerError::RequestFailed)`, via
//!   [`crate::http::parse_tracker_response`] (called only after the 404
//!   branch above has already returned).
//! - An unrecognised `issue.state` value (i.e. [`map_issue_state`] returns
//!   `None`) → `Err(IssueTrackerError::RequestFailed)`, a data-integrity
//!   anomaly — never a silent default state.
//! - A missing `auth_token_env` environment variable at call time →
//!   `Err(IssueTrackerError::InvalidConfiguration)`, with no network call at
//!   all (checked before any request is issued).

use async_trait::async_trait;
use serde::Deserialize;

use crate::config::{TrackerKind, TrackerProfile};
use crate::http::{
    build_hardened_client, build_url_with_path_segments, parse_tracker_response, read_auth_token,
    send_and_read_capped,
};
use crate::{
    IssueTrackerError, IssueTrackerProvider, WorkItemReference, WorkItemResolution, WorkItemState,
};

/// The `gitlab` [`IssueTrackerProvider`] implementation. Constructed once per
/// resolved [`crate::config::TrackerConfig::GitLab`] entry; every field is
/// immutable for the adapter's lifetime — the PAT itself is deliberately
/// *not* a field here (see the module doc comment's "Auth" section): only
/// the environment-variable *name* is held, and the actual secret value is
/// read fresh on every [`GitLabAdapter::resolve`] call.
///
/// Derives `Debug` so test assertions can format a `Result<GitLabAdapter, _>`
/// directly — safe to derive because every field is either non-secret
/// (`base_url`, `project_path`, and `auth_token_env`, which is the
/// environment-variable *name*, never the token value it points at) or
/// `reqwest::Client` (which has its own, already-redaction-safe `Debug`
/// impl).
///
/// RED-phase skeleton note: every field below is currently unread outside
/// `#[cfg(test)]` (`resolve`/`new` are `todo!()`), so rustc's `dead_code`
/// lint flags all four as "never read" despite the derived `Debug` impl
/// (which the lint intentionally ignores — see the module-level build
/// output this Tester observed). `#[allow(dead_code)]` here records that
/// this is expected and temporary: the Coder's GREEN-phase implementation
/// of `resolve` reads every one of these fields, resolving the warning
/// without needing this attribute at all at that point.
#[derive(Debug)]
pub struct GitLabAdapter {
    /// The hardened outbound HTTP client, built once (at
    /// [`GitLabAdapter::new`] time) via [`crate::http::build_hardened_client`].
    /// Never a bare `reqwest::Client::new()` in production — only this
    /// crate's own tests construct this field directly, via
    /// [`GitLabAdapter::with_client`].
    client: reqwest::Client,
    /// Operator-fixed connection target, from
    /// [`TrackerProfile::GitLab::base_url`].
    base_url: String,
    /// Repository-controlled project-scoping identifier, from
    /// [`crate::config::TrackerConfig::GitLab::project_path`]. Already
    /// validated against its permitted charset (and, since the
    /// path-traversal hardening fix, its segment structure) by
    /// `crate::config::validate_scoping_identifier` at config-resolution
    /// time, before this adapter is ever constructed. Used by `resolve` as
    /// the default `:id` target when `reference.cross_project` is `None` —
    /// see the module doc comment's "Cross-project routing" section for when
    /// this field is NOT consulted.
    project_path: String,
    /// Name of the environment variable holding the GitLab PAT. Never the
    /// secret value itself.
    auth_token_env: String,
}

impl GitLabAdapter {
    /// Builds a [`GitLabAdapter`] from an operator-defined `profile` (must be
    /// [`TrackerProfile::GitLab`] — any other variant is
    /// [`IssueTrackerError::InvalidConfiguration`], a defensive check against
    /// a caller mis-wiring the kind-to-profile lookup) and the
    /// repository-controlled `project_path` scoping identifier.
    ///
    /// Constructs the adapter's hardened `reqwest::Client` via
    /// [`crate::http::build_hardened_client`] — this is the *only* production
    /// path that ever builds this adapter's client, which is how
    /// issue-tracker.md §6's full checklist (HTTPS-only, no redirects,
    /// post-DNS-resolution IP blocking, timeout, response-size cap) ends up
    /// applied to every request this adapter issues.
    ///
    /// # RED-phase skeleton
    ///
    /// Intentionally `todo!()` — the Coder (Task 9.3 GREEN phase) implements
    /// the profile-variant match and `build_hardened_client` call, mirroring
    /// [`crate::jira::JiraAdapter::new`]'s shape exactly.
    pub fn new(
        profile: &TrackerProfile,
        project_path: impl Into<String>,
    ) -> Result<Self, IssueTrackerError> {
        let (base_url, auth_token_env) = match profile {
            TrackerProfile::GitLab {
                base_url,
                auth_token_env,
            } => (base_url.clone(), auth_token_env.clone()),
            other => {
                return Err(IssueTrackerError::InvalidConfiguration(format!(
                    "GitLabAdapter requires a TrackerProfile::GitLab profile, got {:?}",
                    other.kind()
                )))
            }
        };
        // build_hardened_client re-validates the https-only requirement and
        // installs the DNS-rebinding-safe resolver (§6, full checklist) — the
        // only production path that ever builds this adapter's client.
        let client = build_hardened_client(profile)?;
        Ok(Self {
            client,
            base_url,
            project_path: project_path.into(),
            auth_token_env,
        })
    }

    /// Test-only constructor that injects an already-built `client` and
    /// connection details directly, bypassing [`crate::http::build_hardened_client`].
    ///
    /// Production code must never call this — [`GitLabAdapter::new`] is the
    /// only adapter-construction path reachable outside `#[cfg(test)]`. See
    /// `gitlab_tests.rs`'s module doc comment for the full test-double
    /// strategy, mirroring `jira_tests.rs`'s/`azure_devops_tests.rs`'s.
    #[cfg(test)]
    fn with_client(
        client: reqwest::Client,
        base_url: impl Into<String>,
        project_path: impl Into<String>,
        auth_token_env: impl Into<String>,
    ) -> Self {
        Self {
            client,
            base_url: base_url.into(),
            project_path: project_path.into(),
            auth_token_env: auth_token_env.into(),
        }
    }
}

/// Maps a GitLab issue `state` string (recovered from
/// `GET {base_url}/api/v4/projects/{id}/issues/{issue_iid}`'s `state` field)
/// onto the tracker-agnostic [`WorkItemState`], per issue-tracker.md §4's
/// GitLab row:
///
/// - `"opened"` → `Some(WorkItemState::Open)`
/// - `"closed"` → `Some(WorkItemState::Closed)`
/// - anything else (including an empty string, or a state GitLab could
///   introduce in the future) → `None` — the caller must treat this as a
///   data-integrity failure ([`IssueTrackerError::RequestFailed`]), not a
///   silent default.
///
/// Pure and synchronous specifically so it can be exhaustively unit- and
/// property-tested without any HTTP mocking (`gitlab_tests.rs`), mirroring
/// [`crate::jira::map_status_category`]'s/[`crate::azure_devops::map_state_category`]'s
/// contract shape exactly.
///
/// # RED-phase skeleton
///
/// Intentionally `todo!()` — the Coder (Task 9.3 GREEN phase) implements the
/// two-entry match above.
pub fn map_issue_state(state: &str) -> Option<WorkItemState> {
    match state {
        "opened" => Some(WorkItemState::Open),
        "closed" => Some(WorkItemState::Closed),
        _ => None,
    }
}

/// GitLab issue response shape
/// (`GET {base_url}/api/v4/projects/{id}/issues/{issue_iid}`) — only the
/// field this adapter actually consumes.
///
/// RED-phase skeleton note: never constructed yet (`resolve` is `todo!()`),
/// hence `#[allow(dead_code)]` — the Coder's GREEN-phase implementation of
/// `resolve` deserializes a response into this type via
/// [`crate::http::parse_tracker_response`], resolving the warning without
/// needing this attribute at all at that point.
#[derive(Debug, Deserialize)]
struct IssueResponse {
    /// `state` — `"opened"` or `"closed"`; see [`map_issue_state`].
    state: String,
}

#[async_trait]
impl IssueTrackerProvider for GitLabAdapter {
    /// # RED-phase skeleton
    ///
    /// Intentionally `todo!()` — the Coder (Task 9.3 GREEN phase) implements
    /// the full flow documented at the top of this module: cross-project
    /// routing (NOT defensive-only — see the module doc comment), fresh
    /// `std::env::var` read of `self.auth_token_env`, the single GET request
    /// (`PRIVATE-TOKEN`-authenticated, via
    /// [`crate::http::build_url_with_path_segments`] with the target project
    /// path as a single, `%2F`-encoded segment +
    /// [`crate::http::send_and_read_capped`]), 404/401/403/other-non-2xx
    /// mapping, JSON parsing, and [`map_issue_state`].
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        // Cross-project routing (issue-tracker.md §5 point 1): GitLab is NOT
        // defensive-only here — an explicit `cross_project` hint always wins
        // over the adapter's own configured `project_path`, and the lookup
        // genuinely targets that hint's project over the network (never a
        // `NotFound` short-circuit), mirroring
        // `crate::github::GitHubAdapter::resolve`'s precedence rule exactly.
        let target_project: &str = match &reference.cross_project {
            Some(hint) => hint.project.as_str(),
            None => self.project_path.as_str(),
        };

        // The token is read fresh on every call — never cached on `self`,
        // never logged, never embedded in any error message.
        let token = read_auth_token(&self.auth_token_env, "gitlab")?;

        // `target_project` is passed as a single `&str` element of the
        // `segments` slice (never pre-split on `/`), so
        // `build_url_with_path_segments` percent-encodes its internal `/`
        // characters as `%2F` — GitLab's `:id` path parameter requires
        // exactly this encoding (see this module's doc comment).
        let url = build_url_with_path_segments(
            &self.base_url,
            &[
                "api",
                "v4",
                "projects",
                target_project,
                "issues",
                &reference.key,
            ],
        )?;

        let response =
            send_and_read_capped(self.client.get(url).header("PRIVATE-TOKEN", &token)).await?;

        if response.status == reqwest::StatusCode::NOT_FOUND {
            return Ok(WorkItemResolution::NotFound);
        }
        let issue: IssueResponse = parse_tracker_response(response, "gitlab", "issue")?;

        let state = map_issue_state(&issue.state).ok_or_else(|| {
            IssueTrackerError::RequestFailed(format!(
                "unrecognised gitlab issue state {:?}",
                issue.state
            ))
        })?;

        Ok(WorkItemResolution::Found { state })
    }

    /// # RED-phase skeleton
    ///
    /// Intentionally `todo!()` even though the real implementation is a
    /// single-line `TrackerKind::GitLab` literal — kept unimplemented here so
    /// a `test_kind_returns_gitlab_tracker_kind` test genuinely fails against
    /// this skeleton rather than coincidentally passing before any other part
    /// of this adapter exists.
    fn kind(&self) -> TrackerKind {
        TrackerKind::GitLab
    }
}

#[cfg(test)]
#[path = "gitlab_tests.rs"]
mod tests;
