//! The `linear` adapter — the fourth and final non-`github`
//! [`IssueTrackerProvider`] implementation (Task 9.4 of the issue-tracker
//! abstraction, ADR-007 /
//! [issue-tracker.md §4/§5/§6/§9.1](../../../../docs/spec/interfaces/issue-tracker.md)).
//!
//! This is the first adapter in this crate that talks **GraphQL**, not REST
//! — every other non-GitHub adapter (`azure_devops`, `jira`, `gitlab`) issues
//! one or more `GET` requests against a path built from the operator's
//! `base_url`. Linear has no `base_url` at all
//! ([`TrackerProfile::Linear`] carries only `auth_token_env`): it is
//! cloud-only, with a single fixed endpoint,
//! [`LINEAR_GRAPHQL_ENDPOINT`], that every [`LinearAdapter`] in production
//! posts a GraphQL query to.
//!
//! # `build_hardened_client`'s role for a profile with no `base_url`
//!
//! [`crate::http::build_hardened_client`] takes `&TrackerProfile`, calls
//! `profile.validate()` (trivially `Ok(())` for
//! [`TrackerProfile::Linear`] — there is no `base_url` string to check), then
//! builds a `reqwest::Client` with `https_only(true)`,
//! [`crate::http::HardenedResolver`] installed as the DNS resolver,
//! `redirect::Policy::none()`, and the shared per-request timeout. None of
//! that construction logic inspects or needs a target URL at all — the
//! *client* is generic; the *target URL* is supplied by the caller on each
//! individual request (`self.client.post(url)...`), exactly the same
//! division of responsibility every other adapter already relies on.
//! Confirmed by reading `http.rs` directly (not assumed): there is nothing
//! `linear`-specific `build_hardened_client` needs to special-case. This
//! adapter is the one that must supply the fixed target URL itself, since
//! unlike every other adapter, no operator-supplied `base_url` exists for it
//! to read.
//!
//! # Single GraphQL call per `resolve`
//!
//! `POST https://api.linear.app/graphql`, body
//! `{"query": "...", "variables": {"id": "<reference.key>"}}`:
//!
//! ```graphql
//! query($id: String!) { issue(id: $id) { identifier state { type } } }
//! ```
//!
//! Linear's `issue(id: ...)` field accepts the human-readable identifier
//! directly (e.g. `"ENG-123"`) — no separate UUID lookup is needed.
//! [`crate::WorkItemReference::key`] is used verbatim as the `id` variable.
//! Per [`crate::WorkItemReference`]'s own doc comment, `key` is already the
//! *full* team-key-plus-number string for Linear (e.g. `"ENG-12"`, not a bare
//! `"12"`) — unlike GitHub/GitLab/Azure DevOps, where `key` is a bare number.
//! [`crate::config::TrackerConfig::Linear::team_key`] plays no role in
//! building this request, for the same reason
//! [`crate::jira::JiraAdapter`]'s `project_key` does not: the reference's own
//! key already fully determines the GraphQL variable. `team_key` is accepted
//! by [`LinearAdapter::new`] and stored on `self` only for signature symmetry
//! with every other adapter's constructor and because the repository-
//! controlled config carries it — never consulted by `resolve`.
//!
//! [`map_state_type`] translates the response's `issue.state.type` into the
//! tracker-agnostic [`WorkItemState`], per issue-tracker.md §4's Linear row:
//!
//! - `"triage"` / `"backlog"` / `"unstarted"` / `"started"` →
//!   `Some(WorkItemState::Open)`
//! - `"completed"` / `"cancelled"` → `Some(WorkItemState::Closed)`
//! - anything else → `None` — a data-integrity failure
//!   ([`IssueTrackerError::RequestFailed`]), never a silent default.
//!
//! # Auth: `Authorization: {token}` — raw API key, NO `"Bearer "` prefix
//!
//! Confirmed directly against Linear's own API documentation at planning
//! time: `Authorization: <API_KEY>`, the raw key with no scheme prefix at
//! all. This is distinct from every other adapter in this crate (Jira uses
//! `Bearer`, Azure DevOps uses Basic with an empty username, GitLab uses a
//! dedicated `PRIVATE-TOKEN` header) — `resolve` must call
//! `.header("Authorization", &token)` directly, never
//! `reqwest::RequestBuilder::bearer_auth`/`basic_auth`. The token is read via
//! [`crate::http::read_auth_token`]`(auth_token_env, "linear")`, fresh on
//! every call — never cached on `self`, never logged, never embedded in any
//! error message.
//!
//! # Defensive cross-project handling (issue-tracker.md §5 point 4)
//!
//! Linear has no cross-project reference concept in this design —
//! [`crate::WorkItemReference::cross_project`] must always be `None` for this
//! adapter in correct operation. If it is ever `Some(_)` anyway,
//! [`LinearAdapter::resolve`] returns `Ok(WorkItemResolution::NotFound)`
//! immediately, without issuing any outbound request at all — never a panic,
//! and never a silent query against the identifier alone, mirroring
//! [`crate::jira::JiraAdapter::resolve`]'s/
//! [`crate::azure_devops::AzureDevOpsAdapter::resolve`]'s identical backstop.
//!
//! # GENUINE DESIGN SURFACE — classifying a GraphQL-shaped response
//!
//! Linear's GraphQL endpoint returns **HTTP 200 even for in-band GraphQL
//! errors** (confirmed against Linear's docs: a query can partially succeed
//! with a 200 status, with errors surfaced in a top-level `"errors"` array —
//! each entry carrying `message`/`path`/`extensions`). A bare status-code
//! check is therefore insufficient on its own. It is *plausible* (a common
//! GraphQL-API pattern, not confirmed in Linear's docs specifically) that an
//! invalid/expired API key instead fails at the HTTP transport layer *before*
//! GraphQL execution even begins (401/403, no GraphQL body at all) — Linear's
//! docs did not confirm or deny this either way. This adapter is therefore
//! written to handle **both** mechanisms robustly rather than assuming only
//! one exists:
//!
//! 1. **HTTP status checked first**, via
//!    [`crate::http::parse_tracker_response`] (which internally applies
//!    [`crate::http::is_authentication_failure`]): 401/403 →
//!    `Err(AuthenticationFailed)` immediately (the transport-layer-rejection
//!    case, same convention as every other adapter). Any other non-2xx
//!    (5xx, etc.) → `Err(RequestFailed)`. A parse failure of the JSON body
//!    itself (malformed body even at a 2xx status) → `Err(RequestFailed)`.
//! 2. **If HTTP 200 and the parsed body carries a non-empty top-level
//!    `"errors"` array**, [`classify_graphql_errors`] inspects each entry:
//!    if *any* entry looks authentication-shaped (its `message` contains
//!    `"authentication"` or `"unauthorized"`, case-insensitively, OR its
//!    `extensions.code` case-insensitively equals `"AUTHENTICATION_ERROR"` or
//!    `"UNAUTHENTICATED"`) → `Err(AuthenticationFailed)`. This heuristic is
//!    explicitly **best-effort**, not a guaranteed-correct mapping — there is
//!    no live Linear response in this task's research confirming the *exact*
//!    error code/message Linear uses for an authentication failure signalled
//!    this way, if it ever does. Otherwise (a generic GraphQL-level error,
//!    e.g. a malformed query or a genuine server-side issue) →
//!    `Err(RequestFailed)`. This is deliberately **not** how "work item not
//!    found" is signalled — see point 3.
//! 3. **If HTTP 200 with no `"errors"` array (or an empty one) but
//!    `data.issue` is `null`/absent** → `Ok(WorkItemResolution::NotFound)`.
//!    This is the expected, most-likely shape for "issue not found," per
//!    general GraphQL/Linear schema convention (the `issue` field is
//!    nullable) — though, like point 2's heuristic, this specific behaviour
//!    was not 100%-confirmed against a live response at planning time. It is
//!    written as the primary path. A "not-found"-shaped in-band error
//!    (reaching point 2 instead of this null-data shape) is deliberately
//!    *not* forced into `NotFound` by guesswork — mis-classifying a genuine
//!    error as "the work item doesn't exist" is worse than a conservative
//!    `RequestFailed`, so that case falls through to point 2's generic-error
//!    branch instead.
//!
//! # `build_url_with_path_segments` does not apply
//!
//! A GraphQL API has exactly one fixed endpoint URL — there are no
//! per-request path segments to build, and `TrackerProfile::Linear` has no
//! `base_url` to build one from in the first place. This adapter posts
//! directly to [`LINEAR_GRAPHQL_ENDPOINT`] (or, in this crate's own tests
//! only, to an injected override — see [`LinearAdapter::with_client`]/
//! [`LinearAdapter::with_hardened_client_and_endpoint`]).
//!
//! # Error mapping summary
//!
//! - `reference.cross_project.is_some()` → `Ok(NotFound)`, no network call.
//! - HTTP 401/403 → `Err(AuthenticationFailed)`.
//! - HTTP 200, `errors` array present, any entry authentication-shaped →
//!   `Err(AuthenticationFailed)`.
//! - HTTP 200, `errors` array present, no entry authentication-shaped →
//!   `Err(RequestFailed)`.
//! - HTTP 200, no `errors`, `data.issue` is `null` → `Ok(NotFound)`.
//! - HTTP 200, no `errors`, `data.issue.state.type` unrecognised (i.e.
//!   [`map_state_type`] returns `None`) → `Err(RequestFailed)`.
//! - Any other non-2xx, network error, timeout, oversized response, or
//!   JSON-parse failure → `Err(RequestFailed)`.
//! - A missing `auth_token_env` environment variable at call time →
//!   `Err(InvalidConfiguration)`, with no network call at all.
//!
//! # SKIPPED per task brief: "non-`https://` profile rejected"
//!
//! [`TrackerProfile::Linear`] has no `base_url` field at all, so there is no
//! operator-supplied connection-string value for `TrackerProfile::validate`
//! to reject as non-`https://` — that specific §9.1 contract-test bullet has
//! no analogue for this adapter and is deliberately not present in
//! `linear_tests.rs`, rather than silently omitted without explanation. The
//! fixed endpoint itself is trivially `https://` by construction (hardcoded),
//! and the *runtime* hardening properties (redirect-none, timeout, size-cap,
//! and the DNS-rebinding-safe resolver — `api.linear.app` is still a DNS name
//! resolved fresh on every call) still apply in full and are still tested.

use async_trait::async_trait;
use serde::Deserialize;

use crate::config::{TrackerKind, TrackerProfile};
// `is_authentication_failure` is not referenced directly in this module —
// `parse_tracker_response` applies it internally (see http.rs) — mirroring
// `crate::jira`'s/`crate::gitlab`'s identical wiring, minus
// `build_url_with_path_segments` (no purpose for a single fixed GraphQL
// endpoint — see the module doc comment).
use crate::http::{
    build_hardened_client, parse_tracker_response, read_auth_token, send_and_read_capped,
};
use crate::{
    IssueTrackerError, IssueTrackerProvider, WorkItemReference, WorkItemResolution, WorkItemState,
};

/// Linear's fixed, cloud-only GraphQL endpoint. Not operator-configurable —
/// there is no `base_url` field on [`TrackerProfile::Linear`] to override it
/// with. Only this crate's own tests ever point a [`LinearAdapter`] at a
/// different URL, via [`LinearAdapter::with_client`]/
/// [`LinearAdapter::with_hardened_client_and_endpoint`].
pub const LINEAR_GRAPHQL_ENDPOINT: &str = "https://api.linear.app/graphql";

/// The fixed GraphQL query this adapter sends for every `resolve` call.
/// `$id` is bound to [`crate::WorkItemReference::key`] verbatim via the
/// request body's `variables` object — see the module doc comment's "Single
/// GraphQL call per `resolve`" section.
const LINEAR_ISSUE_QUERY: &str =
    "query($id: String!) { issue(id: $id) { identifier state { type } } }";

/// The `linear` [`IssueTrackerProvider`] implementation. Constructed once per
/// resolved [`crate::config::TrackerConfig::Linear`] entry; every field is
/// immutable for the adapter's lifetime — the API key itself is deliberately
/// *not* a field here (see the module doc comment's "Auth" section): only the
/// environment-variable *name* is held, and the actual secret value is read
/// fresh on every [`LinearAdapter::resolve`] call.
///
/// Derives `Debug` so test assertions can format a `Result<LinearAdapter, _>`
/// directly — safe to derive because every field is either non-secret
/// (`endpoint`, `team_key`, and `auth_token_env`, which is the
/// environment-variable *name*, never the token value it points at) or
/// `reqwest::Client` (which has its own, already-redaction-safe `Debug`
/// impl).
#[derive(Debug)]
pub struct LinearAdapter {
    /// The hardened outbound HTTP client, built once (at
    /// [`LinearAdapter::new`] time) via [`crate::http::build_hardened_client`].
    /// Never a bare `reqwest::Client::new()` in production — only this
    /// crate's own tests construct this field directly.
    client: reqwest::Client,
    /// The GraphQL endpoint this adapter posts to. Always
    /// [`LINEAR_GRAPHQL_ENDPOINT`] in production ([`LinearAdapter::new`]
    /// hardcodes it — there is no `base_url` field on
    /// [`TrackerProfile::Linear`] to read one from); only this crate's own
    /// tests override it, to point at a `wiremock::MockServer` or a
    /// deliberately-loopback-resolving host.
    endpoint: String,
    /// Repository-controlled project-scoping identifier, from
    /// [`crate::config::TrackerConfig::Linear::team_key`]. Already validated
    /// against its permitted charset by
    /// `crate::config::validate_scoping_identifier` at config-resolution
    /// time, before this adapter is ever constructed. Accepted and stored
    /// only for signature symmetry with every other adapter's constructor —
    /// see the module doc comment's "Single GraphQL call per `resolve`"
    /// section for why `resolve` never reads it when building a request.
    #[allow(dead_code)]
    team_key: String,
    /// Name of the environment variable holding the Linear API key. Never
    /// the secret value itself.
    auth_token_env: String,
}

impl LinearAdapter {
    /// Builds a [`LinearAdapter`] from an operator-defined `profile` (must be
    /// [`TrackerProfile::Linear`] — any other variant is
    /// [`IssueTrackerError::InvalidConfiguration`], a defensive check against
    /// a caller mis-wiring the kind-to-profile lookup) and the
    /// repository-controlled `team_key` scoping identifier.
    ///
    /// Constructs the adapter's hardened `reqwest::Client` via
    /// [`crate::http::build_hardened_client`] — this is the *only* production
    /// path that ever builds this adapter's client, which is how
    /// issue-tracker.md §6's full checklist (HTTPS-only, no redirects,
    /// post-DNS-resolution IP blocking, timeout, response-size cap) ends up
    /// applied to every request this adapter issues, even though there is no
    /// operator-supplied `base_url` for this particular tracker kind. The
    /// endpoint itself is always hardcoded to [`LINEAR_GRAPHQL_ENDPOINT`] —
    /// never read from `profile`.
    pub fn new(
        profile: &TrackerProfile,
        team_key: impl Into<String>,
    ) -> Result<Self, IssueTrackerError> {
        let auth_token_env = linear_auth_token_env(profile)?;
        // build_hardened_client re-validates the profile (trivially Ok(()) for
        // TrackerProfile::Linear, which has no base_url to check) and installs
        // the DNS-rebinding-safe resolver (§6, full checklist) — the only
        // production path that ever builds this adapter's client.
        let client = build_hardened_client(profile)?;
        Ok(Self {
            client,
            endpoint: LINEAR_GRAPHQL_ENDPOINT.to_string(),
            team_key: team_key.into(),
            auth_token_env,
        })
    }

    /// Test-only constructor that injects an already-built `client` and
    /// connection details directly, bypassing
    /// [`crate::http::build_hardened_client`] entirely. Used by the majority
    /// of `linear_tests.rs`'s functional tests, which need a client able to
    /// reach a plaintext `wiremock::MockServer` (so `https_only` must be
    /// left off) and therefore cannot go through the real
    /// [`LinearAdapter::new`]/[`crate::http::build_hardened_client`] path at
    /// all.
    ///
    /// Production code must never call this — [`LinearAdapter::new`] is the
    /// only adapter-construction path reachable outside `#[cfg(test)]`.
    #[cfg(test)]
    fn with_client(
        client: reqwest::Client,
        endpoint: impl Into<String>,
        team_key: impl Into<String>,
        auth_token_env: impl Into<String>,
    ) -> Self {
        Self {
            client,
            endpoint: endpoint.into(),
            team_key: team_key.into(),
            auth_token_env: auth_token_env.into(),
        }
    }

    /// Test-only constructor that builds its client via the *real*
    /// [`crate::http::build_hardened_client`] (so `https_only` and
    /// [`crate::http::HardenedResolver`] are genuinely installed, exactly as
    /// [`LinearAdapter::new`] would), while still allowing the endpoint to be
    /// overridden away from [`LINEAR_GRAPHQL_ENDPOINT`].
    ///
    /// This exists specifically because, unlike every other adapter in this
    /// crate, [`LinearAdapter::new`]'s production endpoint is not
    /// configurable through `profile` at all (no `base_url` field) — so there
    /// is no way to point the *real* production constructor at a test target
    /// the way `jira_tests.rs`'s/`gitlab_tests.rs`'s DNS-rebinding tests point
    /// `JiraAdapter::new`/`GitLabAdapter::new` at `https://localhost:PORT`
    /// through their profile's `base_url`. This constructor is the
    /// equivalent lever for this adapter: it proves
    /// `build_hardened_client`'s DNS-rebinding-safe resolver and `https_only`
    /// enforcement are genuinely wired into this adapter's request path,
    /// without needing a `base_url` field to do it through.
    #[cfg(test)]
    fn with_hardened_client_and_endpoint(
        profile: &TrackerProfile,
        endpoint: impl Into<String>,
        team_key: impl Into<String>,
    ) -> Result<Self, IssueTrackerError> {
        let auth_token_env = linear_auth_token_env(profile)?;
        let client = build_hardened_client(profile)?;
        Ok(Self {
            client,
            endpoint: endpoint.into(),
            team_key: team_key.into(),
            auth_token_env,
        })
    }
}

/// Extracts [`TrackerProfile::Linear::auth_token_env`] from `profile`, or
/// [`IssueTrackerError::InvalidConfiguration`] naming the profile's actual
/// [`TrackerKind`] for any other variant.
///
/// Shared between [`LinearAdapter::new`] and the test-only
/// [`LinearAdapter::with_hardened_client_and_endpoint`] — both genuinely
/// construct this adapter through the real [`build_hardened_client`] path
/// and so both genuinely need this same profile-variant check, unlike every
/// other adapter in this crate, whose test-only constructor
/// (`with_client`) bypasses the profile match entirely by taking its fields
/// directly.
fn linear_auth_token_env(profile: &TrackerProfile) -> Result<String, IssueTrackerError> {
    match profile {
        TrackerProfile::Linear { auth_token_env } => Ok(auth_token_env.clone()),
        other => Err(IssueTrackerError::InvalidConfiguration(format!(
            "LinearAdapter requires a TrackerProfile::Linear profile, got {:?}",
            other.kind()
        ))),
    }
}

/// Maps a Linear `issue.state.type` string (recovered from the GraphQL
/// response's `data.issue.state.type` field) onto the tracker-agnostic
/// [`WorkItemState`], per issue-tracker.md §4's Linear row:
///
/// - `"triage"` / `"backlog"` / `"unstarted"` / `"started"` →
///   `Some(WorkItemState::Open)`
/// - `"completed"` / `"cancelled"` → `Some(WorkItemState::Closed)`
/// - anything else (including an empty string, or a workflow-state type
///   Linear could introduce in the future) → `None` — the caller must treat
///   this as a data-integrity failure ([`IssueTrackerError::RequestFailed`]),
///   not a silent default.
///
/// Pure and synchronous specifically so it can be exhaustively unit- and
/// property-tested without any HTTP mocking (`linear_tests.rs`), mirroring
/// [`crate::jira::map_status_category`]'s/[`crate::gitlab::map_issue_state`]'s
/// contract shape exactly.
pub fn map_state_type(state_type: &str) -> Option<WorkItemState> {
    match state_type {
        "triage" | "backlog" | "unstarted" | "started" => Some(WorkItemState::Open),
        "completed" | "cancelled" => Some(WorkItemState::Closed),
        _ => None,
    }
}

/// Returns `true` iff `error` looks authentication-shaped, per the module doc
/// comment's "GENUINE DESIGN SURFACE" section, point 2: its `message`
/// contains `"authentication"` or `"unauthorized"` (case-insensitive), OR its
/// `extensions.code` case-insensitively equals `"AUTHENTICATION_ERROR"` or
/// `"UNAUTHENTICATED"`.
///
/// **Best-effort heuristic, not a guaranteed-correct mapping** — there is no
/// live Linear response confirming the exact error shape Linear uses for an
/// in-band (HTTP-200-with-`errors`-array) authentication failure, if it ever
/// signals one this way at all (see the module doc comment). This function
/// exists so [`classify_graphql_errors`] has a single, documented place this
/// heuristic lives, rather than being inlined and un-named inside `resolve`.
fn is_authentication_shaped_graphql_error(error: &GraphQlErrorEntry) -> bool {
    let message = error.message.to_lowercase();
    if message.contains("authentication") || message.contains("unauthorized") {
        return true;
    }
    match error.extensions.as_ref().and_then(|ext| ext.code.as_ref()) {
        Some(code) => {
            let code = code.to_lowercase();
            code == "authentication_error" || code == "unauthenticated"
        }
        None => false,
    }
}

/// Classifies a non-empty top-level GraphQL `"errors"` array (HTTP status was
/// already 200 by the time this is called) into the
/// [`IssueTrackerError`] this adapter's `resolve` must return: `errors`
/// containing any entry [`is_authentication_shaped_graphql_error`] considers
/// authentication-shaped → [`IssueTrackerError::AuthenticationFailed`];
/// otherwise → [`IssueTrackerError::RequestFailed`] (a generic GraphQL-level
/// error). Never returns `Ok` — callers only reach this function once
/// `errors` is known to be non-empty (see the module doc comment's "GENUINE
/// DESIGN SURFACE" section, point 2).
fn classify_graphql_errors(errors: &[GraphQlErrorEntry]) -> IssueTrackerError {
    if errors.iter().any(is_authentication_shaped_graphql_error) {
        IssueTrackerError::AuthenticationFailed(
            "linear rejected the credential for the issue request (in-band GraphQL error)"
                .to_string(),
        )
    } else {
        IssueTrackerError::RequestFailed(format!(
            "linear issue request returned {} in-band GraphQL error(s)",
            errors.len()
        ))
    }
}

/// Top-level Linear GraphQL response envelope
/// (`POST https://api.linear.app/graphql`) — only the fields this adapter
/// actually consumes. Both `data` and `errors` are optional/nullable per
/// standard GraphQL response conventions: a response can carry `data` only,
/// `errors` only, or (per Linear's own documented partial-success behaviour)
/// both at once.
#[derive(Debug, Deserialize)]
struct GraphQlResponse {
    /// `data` — present (though its `issue` field may itself be `null`) on a
    /// successful or partially-successful response; absent on some
    /// outright-failed responses.
    #[serde(default)]
    data: Option<GraphQlData>,
    /// `errors` — a non-empty array signals at least one in-band GraphQL
    /// error occurred, even though the HTTP status is 200. Absent or an
    /// empty array means no in-band error occurred.
    #[serde(default)]
    errors: Option<Vec<GraphQlErrorEntry>>,
}

/// `data` — only the `issue` field this adapter's query requests.
#[derive(Debug, Deserialize)]
struct GraphQlData {
    /// `data.issue` — `null`/absent when no issue matches the queried `id`
    /// (issue-tracker.md §4/§9.1's expected "not found" shape for this
    /// adapter; see the module doc comment's "GENUINE DESIGN SURFACE"
    /// section, point 3).
    #[serde(default)]
    issue: Option<IssueNode>,
}

/// `data.issue` — only the `state` sub-object this adapter's query requests.
#[derive(Debug, Deserialize)]
struct IssueNode {
    /// `data.issue.state`.
    state: IssueState,
}

/// `data.issue.state` — only the `type` field this adapter actually
/// consumes (the value [`map_state_type`] interprets).
#[derive(Debug, Deserialize)]
struct IssueState {
    /// `data.issue.state.type` — e.g. `"triage"`, `"started"`,
    /// `"completed"`; see [`map_state_type`]. `#[serde(rename = "type")]`
    /// because `type` is a reserved keyword in Rust.
    #[serde(rename = "type")]
    state_type: String,
}

/// A single entry of the top-level `errors` array — only the fields
/// [`is_authentication_shaped_graphql_error`] actually inspects.
#[derive(Debug, Deserialize)]
struct GraphQlErrorEntry {
    /// `errors[].message` — human-readable error text. Defaults to an empty
    /// string if absent (a GraphQL error entry's `message` field is
    /// technically required by the spec, but this adapter must not panic on
    /// a non-conformant response either).
    #[serde(default)]
    message: String,
    /// `errors[].extensions` — optional, implementation-specific metadata;
    /// only its `code` sub-field is inspected here.
    #[serde(default)]
    extensions: Option<GraphQlErrorExtensions>,
}

/// `errors[].extensions` — only the `code` field this adapter inspects.
#[derive(Debug, Deserialize)]
struct GraphQlErrorExtensions {
    /// `errors[].extensions.code` — e.g. a hypothetical
    /// `"AUTHENTICATION_ERROR"`/`"UNAUTHENTICATED"` value; see
    /// [`is_authentication_shaped_graphql_error`].
    #[serde(default)]
    code: Option<String>,
}

#[async_trait]
impl IssueTrackerProvider for LinearAdapter {
    /// Implements the full flow documented at the top of this module:
    /// defensive cross-project backstop, fresh `std::env::var` read of
    /// `self.auth_token_env`, the single POST request
    /// (`Authorization: {token}`-authenticated, no `"Bearer "` prefix, body
    /// `{"query": LINEAR_ISSUE_QUERY, "variables": {"id": reference.key}}`),
    /// the status-check-then-in-band-errors-then-null-data three-path
    /// response classification documented in the module doc comment's
    /// "GENUINE DESIGN SURFACE" section, and [`map_state_type`].
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        // Defensive cross-project backstop (issue-tracker.md §5 point 4):
        // Linear has no cross-project reference concept, so a
        // `cross_project: Some(_)` reference must never reach the network —
        // never a panic, never a silent query against the identifier alone.
        if reference.cross_project.is_some() {
            return Ok(WorkItemResolution::NotFound);
        }

        // The token is read fresh on every call — never cached on `self`,
        // never logged, never embedded in any error message.
        let token = read_auth_token(&self.auth_token_env, "linear")?;

        let body = serde_json::json!({
            "query": LINEAR_ISSUE_QUERY,
            "variables": { "id": reference.key },
        });

        let response = send_and_read_capped(
            self.client
                .post(self.endpoint.as_str())
                .header("Authorization", &token)
                .json(&body),
        )
        .await?;

        let parsed: GraphQlResponse = parse_tracker_response(response, "linear", "issue")?;

        if let Some(errors) = parsed.errors {
            if !errors.is_empty() {
                return Err(classify_graphql_errors(&errors));
            }
        }

        let issue = match parsed.data.and_then(|data| data.issue) {
            Some(issue) => issue,
            None => return Ok(WorkItemResolution::NotFound),
        };

        let state = map_state_type(&issue.state.state_type).ok_or_else(|| {
            IssueTrackerError::RequestFailed(format!(
                "unrecognised linear state.type {:?}",
                issue.state.state_type
            ))
        })?;

        Ok(WorkItemResolution::Found { state })
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::Linear
    }
}

#[cfg(test)]
#[path = "linear_tests.rs"]
mod tests;
