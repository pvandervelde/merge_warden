//! The `azure_devops` adapter — the first non-`github` [`IssueTrackerProvider`]
//! implementation (Task 9.1 of the issue-tracker abstraction, ADR-007 /
//! [issue-tracker.md §4/§5/§6/§9.1](../../../../docs/spec/interfaces/issue-tracker.md)).
//!
//! This module establishes the wiring pattern Tasks 9.2-9.4 (`jira`,
//! `gitlab`, `linear`) are expected to follow: every outbound request goes
//! through [`crate::http::build_hardened_client`] (constructed once, at
//! [`AzureDevOpsAdapter::new`] time, from the operator-defined
//! [`TrackerProfile::AzureDevOps`]) and every response body is read through
//! [`crate::http::send_and_read_capped`] — this crate's only two sanctioned
//! outbound-HTTP primitives (issue-tracker.md §6, full checklist, no
//! exemptions for this adapter).
//!
//! # Two sequential calls per `resolve`
//!
//! Azure DevOps's work-item response does not carry a state *category*
//! directly — only the raw `System.State` name, which is per-process-template
//! custom text. A second call against the work item's `System.WorkItemType`
//! is required to look up which category that state name belongs to:
//!
//! 1. `GET {base_url}/{organization}/{project}/_apis/wit/workitems/{id}?api-version=7.1`
//! 2. `GET {base_url}/{organization}/{project}/_apis/wit/workitemtypes/{type}?api-version=7.1`
//!
//! [`map_state_category`] is the pure function translating the category
//! string recovered from call 2 into a [`WorkItemState`], per issue-tracker.md
//! §4's Azure DevOps row. It is deliberately free of any HTTP concern so it
//! can be exhaustively unit- and property-tested without a mock server.
//!
//! # Defensive cross-project handling (issue-tracker.md §5 point 4)
//!
//! Azure DevOps has no cross-project reference concept in this design —
//! [`WorkItemReference.cross_project`] must always be `None` for this
//! adapter in correct operation. If it is ever `Some(_)` anyway,
//! [`AzureDevOpsAdapter::resolve`] returns `Ok(WorkItemResolution::NotFound)`
//! immediately, without issuing any outbound request at all — never a panic,
//! and never a silent fallback to querying `self.organization`/`self.project`.
//!
//! # Auth
//!
//! Azure DevOps PAT auth is HTTP Basic with an **empty username** and the PAT
//! as the password. The PAT is read from `std::env::var(auth_token_env)` at
//! call time (never cached on `self`, never logged, never embedded in any
//! error message or `Debug` output) and handed to
//! `reqwest::RequestBuilder::basic_auth`, which performs the
//! `base64(":" + pat)` encoding internally — this module never constructs
//! that header value by hand.

use async_trait::async_trait;
use serde::Deserialize;

use crate::config::{TrackerKind, TrackerProfile};
use crate::http::{build_hardened_client, send_and_read_capped};
use crate::{
    IssueTrackerError, IssueTrackerProvider, WorkItemReference, WorkItemResolution, WorkItemState,
};

/// `api-version` query parameter value every request this adapter issues
/// uses — pinned once, here, rather than repeated as a literal at each call
/// site.
const API_VERSION: &str = "7.1";

/// The `azure_devops` [`IssueTrackerProvider`] implementation. Constructed
/// once per resolved [`crate::config::TrackerConfig::AzureDevOps`] entry;
/// every field is immutable for the adapter's lifetime — the PAT itself is
/// deliberately *not* a field here (see the module doc comment's "Auth"
/// section): only the environment-variable *name* is held, and the actual
/// secret value is read fresh on every [`AzureDevOpsAdapter::resolve`] call.
///
/// Derives `Debug` so test assertions can format a `Result<AzureDevOpsAdapter, _>`
/// directly (e.g. `{result:?}` in a failed-assertion message) — safe to
/// derive because every field is either non-secret (`base_url`,
/// `organization`, `project`, and `auth_token_env`, which is the
/// environment-variable *name*, never the PAT value it points at) or
/// `reqwest::Client` (which has its own, already-redaction-safe `Debug` impl).
#[derive(Debug)]
pub struct AzureDevOpsAdapter {
    /// The hardened outbound HTTP client, built once (at [`AzureDevOpsAdapter::new`]
    /// time) via [`build_hardened_client`]. Never a bare `reqwest::Client::new()`
    /// in production — only this crate's own tests construct this field
    /// directly, via [`AzureDevOpsAdapter::with_client`].
    client: reqwest::Client,
    /// Operator-fixed connection target, from [`TrackerProfile::AzureDevOps::base_url`].
    base_url: String,
    /// Repository-controlled project-scoping identifier. Already validated
    /// against its permitted charset by `crate::config::validate_scoping_identifier`
    /// at config-resolution time, before this adapter is ever constructed —
    /// this field is still percent-encoded defensively when concatenated
    /// into a request path, as ordinary HTTP-client hygiene.
    organization: String,
    /// Repository-controlled project-scoping identifier — see `organization`'s
    /// doc comment for the same charset-validation note.
    project: String,
    /// Name of the environment variable holding the PAT. Never the secret
    /// value itself.
    auth_token_env: String,
}

impl AzureDevOpsAdapter {
    /// Builds an [`AzureDevOpsAdapter`] from an operator-defined `profile`
    /// (must be [`TrackerProfile::AzureDevOps`] — any other variant is
    /// [`IssueTrackerError::InvalidConfiguration`], a defensive check against
    /// a caller mis-wiring the kind-to-profile lookup) and the
    /// repository-controlled `organization`/`project` scoping identifiers.
    ///
    /// Constructs the adapter's hardened `reqwest::Client` via
    /// [`build_hardened_client`] — this is the *only* production path that
    /// ever builds this adapter's client, which is how issue-tracker.md §6's
    /// full checklist (HTTPS-only, no redirects, post-DNS-resolution IP
    /// blocking, timeout, response-size cap) ends up applied to every
    /// request this adapter issues.
    pub fn new(
        profile: &TrackerProfile,
        organization: impl Into<String>,
        project: impl Into<String>,
    ) -> Result<Self, IssueTrackerError> {
        let _ = profile;
        let _ = build_hardened_client;
        let _ = organization;
        let _ = project;
        todo!("Task 9.1 implementation — see azure_devops_tests.rs for the full contract")
    }

    /// Test-only constructor that injects an already-built `client` and
    /// connection details directly, bypassing [`build_hardened_client`].
    ///
    /// Production code must never call this — [`AzureDevOpsAdapter::new`] is
    /// the only adapter-construction path reachable outside `#[cfg(test)]`.
    /// It exists solely because this crate's own test suite needs to point
    /// the adapter at a loopback-bound `wiremock::MockServer`/raw-socket test
    /// double, which [`build_hardened_client`]'s post-DNS-resolution
    /// IP-blocking (issue-tracker.md §6 point 3) would otherwise correctly
    /// refuse to connect to — see `azure_devops_tests.rs`'s module doc
    /// comment for the full test-double strategy, including the dedicated
    /// tests that *do* exercise the real [`AzureDevOpsAdapter::new`] +
    /// [`build_hardened_client`] path end-to-end to prove the wiring itself
    /// is correct.
    #[cfg(test)]
    fn with_client(
        client: reqwest::Client,
        base_url: impl Into<String>,
        organization: impl Into<String>,
        project: impl Into<String>,
        auth_token_env: impl Into<String>,
    ) -> Self {
        Self {
            client,
            base_url: base_url.into(),
            organization: organization.into(),
            project: project.into(),
            auth_token_env: auth_token_env.into(),
        }
    }
}

/// Azure DevOps work-item response shape (first call) — only the fields this
/// adapter actually consumes.
///
/// `#[allow(dead_code)]`: not yet read anywhere — `resolve`'s body is still
/// `todo!()` pending Task 9.1's real implementation. The real implementation
/// is expected to remove this attribute along with the stub.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct WorkItemResponse {
    /// `fields` sub-object, carrying `System.WorkItemType` and `System.State`.
    fields: WorkItemFields,
}

/// The two `fields.*` entries [`WorkItemResponse`] needs.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct WorkItemFields {
    /// `System.WorkItemType` — the process-template work-item type name
    /// (e.g. `"User Story"`), used to build the second call's URL.
    #[serde(rename = "System.WorkItemType")]
    work_item_type: String,
    /// `System.State` — the raw, per-process-template state name (e.g.
    /// `"Active"`), looked up in the second call's `states` array to find
    /// its category.
    #[serde(rename = "System.State")]
    state: String,
}

/// Azure DevOps work-item-type response shape (second call) — only the
/// fields this adapter actually consumes.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct WorkItemTypeResponse {
    /// Every state this work-item type's process template defines, each
    /// carrying the category [`map_state_category`] needs.
    states: Vec<WorkItemTypeState>,
}

/// A single entry of [`WorkItemTypeResponse::states`].
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct WorkItemTypeState {
    /// The state's display name (e.g. `"Active"`) — matched against
    /// [`WorkItemFields::state`].
    name: String,
    /// The state's process-template category (e.g. `"InProgress"`) — the
    /// value [`map_state_category`] actually interprets.
    category: String,
}

/// Maps an Azure DevOps work-item-type `category` string (recovered from the
/// second call's `states[].category` field) onto the tracker-agnostic
/// [`WorkItemState`], per issue-tracker.md §4's Azure DevOps row:
///
/// - `"Proposed"` / `"InProgress"` → `Some(WorkItemState::Open)`
/// - `"Resolved"` / `"Completed"` / `"Removed"` → `Some(WorkItemState::Closed)`
/// - anything else (including an empty string, or a category Azure DevOps
///   could introduce in the future) → `None` — the caller must treat this as
///   a data-integrity failure ([`IssueTrackerError::RequestFailed`]), not a
///   silent default.
///
/// Pure and synchronous specifically so it can be exhaustively unit- and
/// property-tested without any HTTP mocking (`azure_devops_tests.rs`).
pub fn map_state_category(category: &str) -> Option<WorkItemState> {
    let _ = category;
    todo!("Task 9.1 implementation — see azure_devops_tests.rs for the full category table")
}

#[async_trait]
impl IssueTrackerProvider for AzureDevOpsAdapter {
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        let _ = reference;
        let _ = &self.client;
        let _ = &self.base_url;
        let _ = &self.organization;
        let _ = &self.project;
        let _ = &self.auth_token_env;
        let _ = send_and_read_capped;
        let _ = API_VERSION;
        todo!("Task 9.1 implementation — see azure_devops_tests.rs for the full contract")
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::AzureDevOps
    }
}

#[cfg(test)]
#[path = "azure_devops_tests.rs"]
mod tests;
