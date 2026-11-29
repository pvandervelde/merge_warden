//! The `jira` adapter — the second non-`github` [`IssueTrackerProvider`]
//! implementation (Task 9.2 of the issue-tracker abstraction, ADR-007 /
//! [issue-tracker.md §4/§5/§6/§9.1](../../../../docs/spec/interfaces/issue-tracker.md)).
//!
//! Follows the wiring pattern [`crate::azure_devops`] established in Task
//! 9.1: every outbound request goes through [`crate::http::build_hardened_client`]
//! (constructed once, at [`JiraAdapter::new`] time, from the operator-defined
//! [`TrackerProfile::Jira`]) and every response body is read through
//! [`crate::http::send_and_read_capped`] (issue-tracker.md §6, full checklist,
//! no exemptions for this adapter).
//!
//! # RED-phase skeleton (Task 9.2 Tester)
//!
//! This module is written by the Tester as a compilable, intentionally-
//! unimplemented skeleton: [`JiraAdapter::new`], [`JiraAdapter::resolve`],
//! [`map_status_category`], and [`IssueTrackerProvider::kind`] for this
//! adapter all currently `todo!()`. The struct shape and function signatures
//! below are the actual design the Coder (Task 9.2 GREEN phase) must
//! implement against — `jira_tests.rs` exercises only this public surface.
//!
//! # Single HTTP call per `resolve` (simpler than `azure_devops`)
//!
//! Unlike Azure DevOps (two sequential calls — the raw state name and a
//! separate work-item-type lookup to recover its category), a single Jira
//! REST call carries both the native status and its category directly:
//!
//! `GET {base_url}/rest/api/3/issue/{issueIdOrKey}?fields=status`
//!
//! `{issueIdOrKey}` is [`crate::WorkItemReference::key`] verbatim (e.g.
//! `"PROJ-123"`) — Jira issue keys already encode their project, so no
//! parsing is needed. [`map_status_category`] translates the response's
//! `fields.status.statusCategory.key` into the tracker-agnostic
//! [`WorkItemState`], per issue-tracker.md §4's Jira row:
//!
//! - `"new"` / `"indeterminate"` → `Some(WorkItemState::Open)`
//! - `"done"` → `Some(WorkItemState::Closed)`
//! - anything else → `None` — the caller must treat this as a
//!   data-integrity failure ([`IssueTrackerError::RequestFailed`]), never a
//!   silent default, mirroring [`crate::azure_devops::map_state_category`]'s
//!   contract exactly.
//!
//! # Auth: `Authorization: Bearer {token}` — a documented, binding scope
//! decision, not a Jira Cloud compliance claim
//!
//! Jira Cloud's REST API v3 actually requires HTTP Basic auth with
//! `email:api_token` as the credential pair (confirmed directly against
//! Atlassian's own documentation at planning time) — bearer-only auth is
//! **not** supported for classic Jira Cloud REST API v3. Jira Server/Data
//! Center, by contrast, supports simple Bearer-token Personal Access Token
//! auth, which fits this crate's [`TrackerProfile::Jira`] shape natively
//! (`base_url` + `auth_token_env`, no email/username field — that shape was
//! already shipped in Task 4 and is out of scope to reopen here).
//!
//! This adapter therefore implements `Authorization: Bearer {token}`
//! uniformly, documented here as a genuine, known limitation: this profile
//! shape is Jira-Server/Data-Center-oriented by construction, matching the
//! same `base_url`-distinguishes-cloud-vs-server pattern [`TrackerProfile::AzureDevOps`]
//! already uses. Jira **Cloud** compatibility depends on the operator's own
//! tenant/token configuration and is not guaranteed by this implementation.
//! See `.llm/findings/multiple-issue-trackers.md`'s Task 9.2 entry for the
//! Tech Lead/Security Reviewer's disposition of this gap (accept as
//! documented vs. extend `TrackerProfile::Jira` with an email field in a
//! future PR) — this module does not change `TrackerProfile::Jira`'s shape.
//!
//! # `project_key` is accepted but never consulted by `resolve`
//!
//! [`TrackerConfig::Jira::project_key`] (`crate::config`) is accepted by
//! [`JiraAdapter::new`] for signature symmetry with
//! [`crate::azure_devops::AzureDevOpsAdapter::new`] and because the
//! repository-controlled config carries it, and is stored on `self` — but
//! [`JiraAdapter::resolve`] never reads it when building a request: the Jira
//! issue key in `WorkItemReference.key` already fully determines the request
//! URL (Jira has no separate "project" path segment the way Azure DevOps
//! does). This is flagged as an open spec question in
//! `.llm/findings/multiple-issue-trackers.md` (is `project_key` meant to be a
//! future defensive cross-project-mismatch check against the resolved
//! issue's own `fields.project.key`?) rather than resolved by inventing a
//! check the specification does not ask for.
//!
//! # Defensive cross-project handling (issue-tracker.md §5 point 4)
//!
//! Jira has no cross-project reference concept in this design —
//! [`crate::WorkItemReference::cross_project`] must always be `None` for this
//! adapter in correct operation. If it is ever `Some(_)` anyway,
//! [`JiraAdapter::resolve`] must return `Ok(WorkItemResolution::NotFound)`
//! immediately, without issuing any outbound request at all — never a panic,
//! and never a silent fallback to querying `self.project_key`.
//!
//! # Error mapping
//!
//! - HTTP 404 → `Ok(WorkItemResolution::NotFound)`.
//! - HTTP 401/403 → `Err(IssueTrackerError::AuthenticationFailed)`.
//! - Any other non-2xx, network error, timeout, oversized response, or
//!   JSON-parse failure → `Err(IssueTrackerError::RequestFailed)`.
//! - An unrecognised `statusCategory.key` value (i.e.
//!   [`map_status_category`] returns `None`) → `Err(IssueTrackerError::RequestFailed)`,
//!   a data-integrity anomaly — never a silent default state.
//! - A missing `auth_token_env` environment variable at call time →
//!   `Err(IssueTrackerError::InvalidConfiguration)`, with no network call at
//!   all (checked before any request is issued).

use async_trait::async_trait;
use serde::Deserialize;

use crate::config::{TrackerKind, TrackerProfile};
use crate::http::{build_hardened_client, build_url_with_path_segments, send_and_read_capped};
use crate::{
    IssueTrackerError, IssueTrackerProvider, WorkItemReference, WorkItemResolution, WorkItemState,
};

/// The `jira` [`IssueTrackerProvider`] implementation. Constructed once per
/// resolved [`crate::config::TrackerConfig::Jira`] entry; every field is
/// immutable for the adapter's lifetime — the API token itself is
/// deliberately *not* a field here (see the module doc comment's "Auth"
/// section): only the environment-variable *name* is held, and the actual
/// secret value is read fresh on every [`JiraAdapter::resolve`] call.
///
/// Derives `Debug` so test assertions can format a `Result<JiraAdapter, _>`
/// directly — safe to derive because every field is either non-secret
/// (`base_url`, `project_key`, and `auth_token_env`, which is the
/// environment-variable *name*, never the token value it points at) or
/// `reqwest::Client` (which has its own, already-redaction-safe `Debug`
/// impl).
#[derive(Debug)]
pub struct JiraAdapter {
    /// The hardened outbound HTTP client, built once (at [`JiraAdapter::new`]
    /// time) via [`crate::http::build_hardened_client`]. Never a bare
    /// `reqwest::Client::new()` in production — only this crate's own tests
    /// construct this field directly, via [`JiraAdapter::with_client`].
    client: reqwest::Client,
    /// Operator-fixed connection target, from [`TrackerProfile::Jira::base_url`].
    base_url: String,
    /// Repository-controlled project-scoping identifier, from
    /// [`crate::config::TrackerConfig::Jira::project_key`]. Already validated
    /// against its permitted charset by
    /// `crate::config::validate_scoping_identifier` at config-resolution
    /// time, before this adapter is ever constructed. See the module doc
    /// comment's "`project_key` is accepted but never consulted by `resolve`"
    /// section for why this field is stored but not read when building a
    /// request. `#[allow(dead_code)]` because that non-use is intentional
    /// (documented, not an oversight) and the derived `Debug` impl's own
    /// read of this field does not satisfy clippy's dead-code analysis.
    #[allow(dead_code)]
    project_key: String,
    /// Name of the environment variable holding the Jira API
    /// token/Personal Access Token. Never the secret value itself.
    auth_token_env: String,
}

impl JiraAdapter {
    /// Builds a [`JiraAdapter`] from an operator-defined `profile` (must be
    /// [`TrackerProfile::Jira`] — any other variant is
    /// [`IssueTrackerError::InvalidConfiguration`], a defensive check against
    /// a caller mis-wiring the kind-to-profile lookup) and the
    /// repository-controlled `project_key` scoping identifier.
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
    /// Intentionally `todo!()` — the Coder (Task 9.2 GREEN phase) implements
    /// the profile-variant match and `build_hardened_client` call, mirroring
    /// [`crate::azure_devops::AzureDevOpsAdapter::new`]'s shape exactly.
    pub fn new(
        profile: &TrackerProfile,
        project_key: impl Into<String>,
    ) -> Result<Self, IssueTrackerError> {
        let (base_url, auth_token_env) = match profile {
            TrackerProfile::Jira {
                base_url,
                auth_token_env,
            } => (base_url.clone(), auth_token_env.clone()),
            other => {
                return Err(IssueTrackerError::InvalidConfiguration(format!(
                    "JiraAdapter requires a TrackerProfile::Jira profile, got {:?}",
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
            project_key: project_key.into(),
            auth_token_env,
        })
    }

    /// Test-only constructor that injects an already-built `client` and
    /// connection details directly, bypassing [`crate::http::build_hardened_client`].
    ///
    /// Production code must never call this — [`JiraAdapter::new`] is the
    /// only adapter-construction path reachable outside `#[cfg(test)]`. See
    /// `jira_tests.rs`'s module doc comment for the full test-double
    /// strategy, mirroring `azure_devops_tests.rs`'s.
    #[cfg(test)]
    fn with_client(
        client: reqwest::Client,
        base_url: impl Into<String>,
        project_key: impl Into<String>,
        auth_token_env: impl Into<String>,
    ) -> Self {
        Self {
            client,
            base_url: base_url.into(),
            project_key: project_key.into(),
            auth_token_env: auth_token_env.into(),
        }
    }
}

/// Maps a Jira `statusCategory.key` string (recovered from
/// `GET {base_url}/rest/api/3/issue/{key}?fields=status`'s
/// `fields.status.statusCategory.key` field) onto the tracker-agnostic
/// [`WorkItemState`], per issue-tracker.md §4's Jira row:
///
/// - `"new"` / `"indeterminate"` → `Some(WorkItemState::Open)`
/// - `"done"` → `Some(WorkItemState::Closed)`
/// - anything else (including an empty string, or a category Jira could
///   introduce in the future) → `None` — the caller must treat this as a
///   data-integrity failure ([`IssueTrackerError::RequestFailed`]), not a
///   silent default.
///
/// Pure and synchronous specifically so it can be exhaustively unit- and
/// property-tested without any HTTP mocking (`jira_tests.rs`), mirroring
/// [`crate::azure_devops::map_state_category`]'s contract shape exactly.
///
/// # RED-phase skeleton
///
/// Intentionally `todo!()` — the Coder (Task 9.2 GREEN phase) implements the
/// three-entry match above.
pub fn map_status_category(category_key: &str) -> Option<WorkItemState> {
    match category_key {
        "new" | "indeterminate" => Some(WorkItemState::Open),
        "done" => Some(WorkItemState::Closed),
        _ => None,
    }
}

/// Jira issue response shape (`GET {base_url}/rest/api/3/issue/{key}?fields=status`)
/// — only the fields this adapter actually consumes.
#[derive(Debug, Deserialize)]
struct IssueResponse {
    /// `fields` sub-object, carrying the `status` entry.
    fields: IssueFields,
}

/// The single `fields.status` entry [`IssueResponse`] needs.
#[derive(Debug, Deserialize)]
struct IssueFields {
    /// `fields.status` — carries both the native status name (unused by this
    /// adapter) and its `statusCategory`, the value actually interpreted.
    status: IssueStatus,
}

/// `fields.status` — only the `statusCategory` sub-object this adapter
/// actually consumes.
#[derive(Debug, Deserialize)]
struct IssueStatus {
    /// `fields.status.statusCategory`.
    #[serde(rename = "statusCategory")]
    status_category: StatusCategory,
}

/// `fields.status.statusCategory` — only the `key` field this adapter
/// actually consumes (the value [`map_status_category`] interprets).
#[derive(Debug, Deserialize)]
struct StatusCategory {
    /// e.g. `"new"`, `"indeterminate"`, `"done"` — see [`map_status_category`].
    key: String,
}

/// Returns `true` iff `status` is Jira's signal that the presented credential
/// was rejected (expired/invalid token, insufficient scope).
fn is_authentication_failure(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN
}

#[async_trait]
impl IssueTrackerProvider for JiraAdapter {
    /// # RED-phase skeleton
    ///
    /// Intentionally `todo!()` — the Coder (Task 9.2 GREEN phase) implements
    /// the full flow documented at the top of this module: defensive
    /// cross-project backstop, fresh `std::env::var` read of
    /// `self.auth_token_env`, the single GET request (bearer-authenticated,
    /// via [`crate::http::build_url_with_path_segments`] +
    /// [`crate::http::send_and_read_capped`]), 404/401/403/other-non-2xx
    /// mapping, JSON parsing, and [`map_status_category`].
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        // Defensive cross-project backstop (issue-tracker.md §5 point 4):
        // Jira has no cross-project reference concept, so a
        // `cross_project: Some(_)` reference must never reach the network —
        // never a panic, never a silent fallback to this adapter's own
        // `project_key`.
        if reference.cross_project.is_some() {
            return Ok(WorkItemResolution::NotFound);
        }

        // The token is read fresh on every call — never cached on `self`,
        // never logged, never embedded in any error message.
        let token = std::env::var(&self.auth_token_env).map_err(|_| {
            IssueTrackerError::InvalidConfiguration(format!(
                "environment variable {:?} (this Jira profile's auth_token_env) is not set",
                self.auth_token_env
            ))
        })?;

        let mut url = build_url_with_path_segments(
            &self.base_url,
            &["rest", "api", "3", "issue", &reference.key],
        )?;
        url.query_pairs_mut().append_pair("fields", "status");

        let response = send_and_read_capped(self.client.get(url).bearer_auth(&token)).await?;

        if response.status == reqwest::StatusCode::NOT_FOUND {
            return Ok(WorkItemResolution::NotFound);
        }
        if is_authentication_failure(response.status) {
            return Err(IssueTrackerError::AuthenticationFailed(format!(
                "jira rejected the credential for the issue request (status {})",
                response.status
            )));
        }
        if !response.status.is_success() {
            return Err(IssueTrackerError::RequestFailed(format!(
                "jira issue request failed with status {}",
                response.status
            )));
        }

        let issue: IssueResponse = serde_json::from_slice(&response.body).map_err(|err| {
            IssueTrackerError::RequestFailed(format!("failed to parse jira issue response: {err}"))
        })?;

        let state =
            map_status_category(&issue.fields.status.status_category.key).ok_or_else(|| {
                IssueTrackerError::RequestFailed(format!(
                    "unrecognised jira status category {:?}",
                    issue.fields.status.status_category.key
                ))
            })?;

        Ok(WorkItemResolution::Found { state })
    }

    /// # RED-phase skeleton
    ///
    /// Intentionally `todo!()` even though the real implementation is a
    /// single-line `TrackerKind::Jira` literal — kept unimplemented here so
    /// `test_kind_returns_jira_tracker_kind` genuinely fails against this
    /// skeleton rather than coincidentally passing before any other part of
    /// this adapter exists.
    fn kind(&self) -> TrackerKind {
        TrackerKind::Jira
    }
}

#[cfg(test)]
#[path = "jira_tests.rs"]
mod tests;
