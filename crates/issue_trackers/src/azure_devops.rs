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
        let (base_url, auth_token_env) = match profile {
            TrackerProfile::AzureDevOps {
                base_url,
                auth_token_env,
            } => (base_url.clone(), auth_token_env.clone()),
            other => {
                return Err(IssueTrackerError::InvalidConfiguration(format!(
                    "AzureDevOpsAdapter requires a TrackerProfile::AzureDevOps profile, got {:?}",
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
            organization: organization.into(),
            project: project.into(),
            auth_token_env,
        })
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
#[derive(Debug, Deserialize)]
struct WorkItemResponse {
    /// `fields` sub-object, carrying `System.WorkItemType` and `System.State`.
    fields: WorkItemFields,
}

/// The two `fields.*` entries [`WorkItemResponse`] needs.
#[derive(Debug, Deserialize)]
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
struct WorkItemTypeResponse {
    /// Every state this work-item type's process template defines, each
    /// carrying the category [`map_state_category`] needs.
    states: Vec<WorkItemTypeState>,
}

/// A single entry of [`WorkItemTypeResponse::states`].
#[derive(Debug, Deserialize)]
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
    match category {
        "Proposed" | "InProgress" => Some(WorkItemState::Open),
        "Resolved" | "Completed" | "Removed" => Some(WorkItemState::Closed),
        _ => None,
    }
}

/// Builds `{base_url}/{segments joined by '/'}?api-version={API_VERSION}`,
/// percent-encoding every path segment via `reqwest::Url`'s
/// `.path_segments_mut()` — covers both this adapter's `organization`/
/// `project` scoping identifiers (defensive hygiene, per their doc comments
/// on [`AzureDevOpsAdapter`]) and the work-item key / work-item-type name,
/// the latter of which can contain characters (e.g. a space in `"User
/// Story"`) that must not reach the wire literally.
fn build_request_url(base_url: &str, segments: &[&str]) -> Result<reqwest::Url, IssueTrackerError> {
    let mut url = reqwest::Url::parse(base_url).map_err(|err| {
        IssueTrackerError::InvalidConfiguration(format!(
            "tracker profile base_url {base_url:?} is not a valid URL: {err}"
        ))
    })?;
    {
        let mut path_segments = url.path_segments_mut().map_err(|()| {
            IssueTrackerError::InvalidConfiguration(format!(
                "tracker profile base_url {base_url:?} cannot be used as a base for a relative path"
            ))
        })?;
        for segment in segments {
            path_segments.push(segment);
        }
    }
    url.query_pairs_mut()
        .append_pair("api-version", API_VERSION);
    Ok(url)
}

/// Returns `true` iff `status` is Azure DevOps's signal that the presented
/// credential was rejected (expired/invalid PAT, insufficient scope) —
/// shared between both of [`AzureDevOpsAdapter::resolve`]'s sequential
/// calls, since either can fail authentication independently.
fn is_authentication_failure(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN
}

#[async_trait]
impl IssueTrackerProvider for AzureDevOpsAdapter {
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        // Defensive cross-project backstop (issue-tracker.md §5 point 4):
        // Azure DevOps has no cross-project reference concept, so a
        // `cross_project: Some(_)` reference must never reach the network —
        // never a panic, never a silent fallback to this adapter's own
        // `organization`/`project`.
        if reference.cross_project.is_some() {
            return Ok(WorkItemResolution::NotFound);
        }

        // The PAT is read fresh on every call — never cached on `self`,
        // never logged, never embedded in any error message.
        let pat = std::env::var(&self.auth_token_env).map_err(|_| {
            IssueTrackerError::InvalidConfiguration(format!(
                "environment variable {:?} (this Azure DevOps profile's auth_token_env) is not set",
                self.auth_token_env
            ))
        })?;

        let work_item_url = build_request_url(
            &self.base_url,
            &[
                &self.organization,
                &self.project,
                "_apis",
                "wit",
                "workitems",
                &reference.key,
            ],
        )?;
        let work_item_response =
            send_and_read_capped(self.client.get(work_item_url).basic_auth("", Some(&pat))).await?;

        if work_item_response.status == reqwest::StatusCode::NOT_FOUND {
            return Ok(WorkItemResolution::NotFound);
        }
        if is_authentication_failure(work_item_response.status) {
            return Err(IssueTrackerError::AuthenticationFailed(format!(
                "azure devops rejected the credential for the work-item request (status {})",
                work_item_response.status
            )));
        }
        if !work_item_response.status.is_success() {
            return Err(IssueTrackerError::RequestFailed(format!(
                "azure devops work-item request failed with status {}",
                work_item_response.status
            )));
        }
        let work_item: WorkItemResponse = serde_json::from_slice(&work_item_response.body)
            .map_err(|err| {
                IssueTrackerError::RequestFailed(format!(
                    "failed to parse azure devops work-item response: {err}"
                ))
            })?;

        let work_item_type_url = build_request_url(
            &self.base_url,
            &[
                &self.organization,
                &self.project,
                "_apis",
                "wit",
                "workitemtypes",
                &work_item.fields.work_item_type,
            ],
        )?;
        let work_item_type_response = send_and_read_capped(
            self.client
                .get(work_item_type_url)
                .basic_auth("", Some(&pat)),
        )
        .await?;

        if is_authentication_failure(work_item_type_response.status) {
            return Err(IssueTrackerError::AuthenticationFailed(format!(
                "azure devops rejected the credential for the work-item-type request (status {})",
                work_item_type_response.status
            )));
        }
        // Deliberately NOT mapped to `NotFound` for a 404 here: the work
        // item itself was already found by the first call, so a missing
        // work-item-type is an infrastructure anomaly, not "work item not
        // found".
        if !work_item_type_response.status.is_success() {
            return Err(IssueTrackerError::RequestFailed(format!(
                "azure devops work-item-type request failed with status {}",
                work_item_type_response.status
            )));
        }
        let work_item_type: WorkItemTypeResponse =
            serde_json::from_slice(&work_item_type_response.body).map_err(|err| {
                IssueTrackerError::RequestFailed(format!(
                    "failed to parse azure devops work-item-type response: {err}"
                ))
            })?;

        let category = work_item_type
            .states
            .iter()
            .find(|state| state.name == work_item.fields.state)
            .map(|state| state.category.as_str())
            .ok_or_else(|| {
                IssueTrackerError::RequestFailed(format!(
                    "work item state {:?} is not present in work-item-type {:?}'s states list",
                    work_item.fields.state, work_item.fields.work_item_type
                ))
            })?;

        let state = map_state_category(category).ok_or_else(|| {
            IssueTrackerError::RequestFailed(format!(
                "unrecognised azure devops work-item-type state category {category:?}"
            ))
        })?;

        Ok(WorkItemResolution::Found { state })
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::AzureDevOps
    }
}

#[cfg(test)]
#[path = "azure_devops_tests.rs"]
mod tests;
