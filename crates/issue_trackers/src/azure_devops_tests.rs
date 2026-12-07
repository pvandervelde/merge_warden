//! Contract tests for the `azure_devops` adapter (Task 9.1 of the
//! issue-tracker abstraction, ADR-007 / issue-tracker.md §4/§5/§6/§9.1).
//!
//! # Intent
//!
//! - Tier 1 (specification): [`map_state_category`]'s happy-path mapping for
//!   every category named in issue-tracker.md §4's Azure DevOps row, both
//!   directions (`Proposed`/`InProgress` → `Open`, `Resolved`/`Completed`/
//!   `Removed` → `Closed`), each also exercised end to end through
//!   [`AzureDevOpsAdapter::resolve`] against a `wiremock::MockServer`
//!   standing in for the two sequential Azure DevOps REST calls (work item,
//!   then work item type) — not merely at the pure-function level — plus
//!   `kind()`.
//! - Tier 2 (adversarial/boundary): every `IssueTrackerError` variant this
//!   adapter can produce, each with at least two distinct triggering inputs
//!   (`NotFound`: 404-on-work-item vs. the defensive cross-project case;
//!   `AuthenticationFailed`: 401/403 on either call; `RequestFailed`: 5xx on
//!   either call, an oversized response, a never-followed redirect, a
//!   DNS-rebinding-blocked target, a request that times out, a work-item-type
//!   404 (deliberately *not* `NotFound` — the work item itself was found),
//!   a state name absent from the type's `states` list, and an unrecognised
//!   category); the defensive `cross_project: Some(_)` backstop (never a
//!   panic, never a silent query against the adapter's own configured
//!   project — proven by a `.expect(0)` mock assertion, not merely by the
//!   return value); the PAT read from `std::env::var` at call time, sent as
//!   an empty-username/PAT-password HTTP Basic credential, and never
//!   embedded in any `IssueTrackerError` message; percent-encoding of a
//!   work-item-type name containing a space; and the two thin
//!   construction-time checks (`AzureDevOpsAdapter::new` rejects a
//!   non-`AzureDevOps` profile variant and a non-`https://` `base_url`,
//!   proving the real production constructor actually calls
//!   `build_hardened_client` rather than merely type-checking against it).
//! - Tier 3 (property): [`map_state_category`] never panics for arbitrary
//!   input, and any string outside the exact five-entry category table
//!   always maps to `None` — not just the literals exercised by Tier 1/2.
//!
//! # Test-double strategy
//!
//! Every test below drives [`AzureDevOpsAdapter`] through its public
//! [`IssueTrackerProvider`] API — never by reaching into its private
//! fields. Two client-construction paths are used, deliberately:
//!
//! - [`AzureDevOpsAdapter::with_client`] (test-only) injects a client built
//!   via [`build_client_with_hardening`] with `resolver: None` — every §6
//!   hardening property *except* post-DNS-resolution IP blocking (points 2,
//!   4, 5 apply; point 1's `https_only` is left off so the client can reach
//!   a plaintext `wiremock::MockServer`/local server at all). Blocking is
//!   deliberately excluded here only because every test double in this file
//!   binds to a loopback address, which the real [`build_hardened_client`]
//!   would (correctly) refuse to connect to — using it here would make every
//!   functional test in this file fail for the *wrong* reason.
//! - [`AzureDevOpsAdapter::new`] (the real, only-production constructor) is
//!   used directly by the handful of tests whose whole point is proving the
//!   production wiring itself: the HTTPS-only / non-`AzureDevOps`-profile
//!   rejection tests (no network needed — both fail inside
//!   `build_hardened_client`/this adapter's own profile-kind check before any
//!   request is attempted), and the DNS-rebinding-blocked test (`localhost`
//!   resolves to a loopback address via the real system resolver, which
//!   [`crate::http::HardenedResolver`] blocks *before* any TCP connect is
//!   attempted — no live server is needed at that target at all).
//!
//! `wiremock::MockServer` backs every test that needs a full two-call round
//! trip (happy path, every error-mapping branch, the auth-header and
//! percent-encoding proofs, the response-size cap, and the never-followed
//! redirect — wiremock can return an oversized body or a bare `302` just as
//! declaratively as any other canned response, so no raw-socket double is
//! needed for this adapter's own tests; that lower-level proof already lives
//! in `http_tests.rs`).

use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use proptest::prelude::*;
use serde_json::json;
use wiremock::{
    matchers::{method, path, path_regex},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::http::{build_client_with_hardening, MAX_RESPONSE_BODY_BYTES};
use crate::CrossProjectHint;

// ---------------------------------------------------------------------------
// Shared test infrastructure
// ---------------------------------------------------------------------------

/// Runs `fut` under an external `bound`, panicking with a diagnostic message
/// if it is not reached — the same "a test whose whole point is 'this must
/// fail fast' must not instead hang the suite" guard `http_tests.rs` uses,
/// reimplemented locally since that helper is private to `http.rs`'s own
/// test module.
async fn with_test_bound<F: std::future::Future>(fut: F, bound: Duration) -> F::Output {
    tokio::time::timeout(bound, fut)
        .await
        .expect("operation exceeded its test-level time bound — it hung instead of failing fast")
}

/// Builds the `reqwest::Client` every functional test in this file injects
/// via [`AzureDevOpsAdapter::with_client`]: every §6 hardening property this
/// crate's `build_client_with_hardening` can apply to a plaintext,
/// loopback-bound test double (redirect-disabled, 10s-timeout) — see the
/// module doc comment's "Test-double strategy" section for why `resolver` is
/// `None` and `https_only` is `false` here specifically.
fn default_test_client() -> reqwest::Client {
    build_client_with_hardening(None, false, Duration::from_secs(10))
        .expect("a permissive-but-still-redirect-disabled test client must build")
}

/// Builds an [`AzureDevOpsAdapter`] pointed at `server_uri`, using
/// [`default_test_client`].
fn adapter(
    server_uri: &str,
    organization: &str,
    project: &str,
    auth_token_env: &str,
) -> AzureDevOpsAdapter {
    AzureDevOpsAdapter::with_client(
        default_test_client(),
        server_uri,
        organization,
        project,
        auth_token_env,
    )
}

/// A `WorkItemReference` with native key `key` and no cross-project hint —
/// the only shape this adapter should ever receive in correct operation.
fn reference(key: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: None,
    }
}

/// A `WorkItemReference` carrying a `cross_project` hint — Azure DevOps can
/// never produce this in correct operation (issue-tracker.md §5 point 1),
/// but this adapter must still handle it defensively (§5 point 4) rather
/// than panicking or silently falling back to its own configured
/// `organization`/`project`.
fn cross_project_reference(key: &str, project: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: Some(CrossProjectHint {
            project: project.to_string(),
        }),
    }
}

/// Minimal Azure DevOps work-item REST response body (call 1) satisfying
/// `WorkItemResponse`/`WorkItemFields`, with `System.WorkItemType` and
/// `System.State` parameterised — the two fields this adapter's tests
/// actually vary.
fn work_item_json(work_item_type: &str, state: &str) -> serde_json::Value {
    json!({
        "id": 456,
        "rev": 3,
        "fields": {
            "System.WorkItemType": work_item_type,
            "System.State": state,
        }
    })
}

/// Minimal Azure DevOps work-item-type REST response body (call 2)
/// satisfying `WorkItemTypeResponse`/`WorkItemTypeState`, with `type_name`
/// and the `(state_name, category)` pairs of its `states` array
/// parameterised.
fn work_item_type_json(type_name: &str, states: &[(&str, &str)]) -> serde_json::Value {
    let states_json: Vec<serde_json::Value> = states
        .iter()
        .map(|(name, category)| json!({ "name": name, "category": category }))
        .collect();
    json!({ "name": type_name, "states": states_json })
}

/// Shared scoping identifiers every test uses unless a test specifically
/// needs to vary them — matches §3.6's sample TOML (`organization =
/// "my-collection"`, `project = "MyProject"`).
const ORG: &str = "my-collection";
const PROJECT: &str = "MyProject";

/// The work-item path segment every test's default work item key (`"456"`)
/// produces — shared so a path literal is not repeated at every call site.
fn work_item_path(key: &str) -> String {
    format!("/{ORG}/{PROJECT}/_apis/wit/workitems/{key}")
}

/// The work-item-type path segment for `type_name` — shared for the same
/// reason as [`work_item_path`]. Callers needing a type name containing a
/// character requiring percent-encoding (e.g. a space) do not use this
/// helper for their `Mock` registration (wiremock's `path()` matcher expects
/// the literal encoded form); see
/// `test_resolve_percent_encodes_a_work_item_type_name_containing_a_space`.
fn work_item_type_path(type_name: &str) -> String {
    format!("/{ORG}/{PROJECT}/_apis/wit/workitemtypes/{type_name}")
}

/// Mounts both the work-item and work-item-type mocks for the common happy-
/// path shape: work item `key` has native state `state_name` under work-item
/// type `type_name`, and that type's `states` table is exactly `states`
/// (which must contain an entry named `state_name`, or `resolve` is expected
/// to fail — some tests call the two mocks directly instead of this helper
/// specifically to omit that entry).
async fn mount_happy_path(
    server: &MockServer,
    key: &str,
    type_name: &str,
    state_name: &str,
    states: &[(&str, &str)],
) {
    Mock::given(method("GET"))
        .and(path(work_item_path(key)))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(work_item_json(type_name, state_name)),
        )
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path(type_name)))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(work_item_type_json(type_name, states)),
        )
        .expect(1)
        .mount(server)
        .await;
}

/// Asserts `result` is `Ok(WorkItemResolution::Found { state: expected })`.
///
/// `IssueTrackerError` deliberately derives neither `PartialEq` nor `Clone`
/// in the production contract (`lib.rs`), so a bare `assert_eq!(result,
/// Ok(...))` does not type-check — every "must be `Found`" assertion in this
/// file goes through this helper instead, matching the pattern
/// `github_tests.rs`/`lib_tests.rs` already use.
fn assert_found(result: Result<WorkItemResolution, IssueTrackerError>, expected: WorkItemState) {
    match result {
        Ok(WorkItemResolution::Found { state }) if state == expected => {}
        other => panic!("expected Ok(Found {{ state: {expected:?} }}), got {other:?}"),
    }
}

/// Asserts `result` is `Ok(WorkItemResolution::NotFound)` — see
/// [`assert_found`]'s doc comment for why a bare `assert_eq!` cannot be used
/// here either.
fn assert_not_found(result: Result<WorkItemResolution, IssueTrackerError>) {
    match result {
        Ok(WorkItemResolution::NotFound) => {}
        other => panic!("expected Ok(NotFound), got {other:?}"),
    }
}

/// A fresh, guaranteed-unique environment variable name for a single test's
/// PAT, so concurrently-running tests (the default `cargo test` behaviour)
/// never observe each other's `std::env::set_var`/absence of it. Every
/// caller passes a literal unique to its own test function; this helper only
/// centralises the naming convention (`ADO_TEST_PAT_<suffix>`), not the
/// uniqueness guarantee itself.
fn test_pat_env_var(suffix: &str) -> String {
    format!("ADO_TEST_PAT_{suffix}")
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — map_state_category, both directions
// ---------------------------------------------------------------------------

#[test]
fn test_map_state_category_proposed_maps_to_open() {
    assert_eq!(map_state_category("Proposed"), Some(WorkItemState::Open));
}

#[test]
fn test_map_state_category_in_progress_maps_to_open() {
    assert_eq!(map_state_category("InProgress"), Some(WorkItemState::Open));
}

#[test]
fn test_map_state_category_resolved_maps_to_closed() {
    assert_eq!(map_state_category("Resolved"), Some(WorkItemState::Closed));
}

#[test]
fn test_map_state_category_completed_maps_to_closed() {
    assert_eq!(map_state_category("Completed"), Some(WorkItemState::Closed));
}

#[test]
fn test_map_state_category_removed_maps_to_closed() {
    assert_eq!(map_state_category("Removed"), Some(WorkItemState::Closed));
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — kind()
// ---------------------------------------------------------------------------

#[test]
fn test_kind_returns_azure_devops_tracker_kind() {
    let provider = adapter(
        "http://unused.invalid",
        ORG,
        PROJECT,
        "ADO_TEST_PAT_UNUSED_KIND",
    );

    assert_eq!(provider.kind(), TrackerKind::AzureDevOps);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — resolve() end-to-end, every table category
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_open_work_item_in_proposed_category_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "456", "Bug", "New", &[("New", "Proposed")]).await;
    let env_var = test_pat_env_var("OPEN_PROPOSED");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_open_work_item_in_in_progress_category_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "456", "Bug", "Active", &[("Active", "InProgress")]).await;
    let env_var = test_pat_env_var("OPEN_IN_PROGRESS");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_closed_work_item_in_resolved_category_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(
        &server,
        "456",
        "Bug",
        "Resolved",
        &[("Resolved", "Resolved")],
    )
    .await;
    let env_var = test_pat_env_var("CLOSED_RESOLVED");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_closed_work_item_in_completed_category_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "456", "Bug", "Closed", &[("Closed", "Completed")]).await;
    let env_var = test_pat_env_var("CLOSED_COMPLETED");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_closed_work_item_in_removed_category_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "456", "Bug", "Removed", &[("Removed", "Removed")]).await;
    let env_var = test_pat_env_var("CLOSED_REMOVED");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: map_state_category — adversarial / boundary
// ---------------------------------------------------------------------------

#[test]
fn test_map_state_category_unknown_category_returns_none() {
    assert_eq!(map_state_category("SomeFutureCategory"), None);
}

#[test]
fn test_map_state_category_empty_string_returns_none() {
    assert_eq!(map_state_category(""), None);
}

#[test]
fn test_map_state_category_is_case_sensitive() {
    // Azure DevOps's own category strings are exactly "Proposed",
    // "InProgress", etc. (issue-tracker.md §4) — a lowercase variant is not
    // one of the five table entries and must not coincidentally match.
    assert_eq!(map_state_category("proposed"), None);
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — NotFound (two distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_non_existent_work_item_returns_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("999")))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("NOT_FOUND");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("999")).await;

    assert_not_found(result);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_defensive_cross_project_hint_returns_not_found_without_panic() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("CROSS_PROJECT_DEFENSIVE");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider
        .resolve(&cross_project_reference("456", "some-other-project"))
        .await;

    assert_not_found(result);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — RequestFailed (many distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_transient_5xx_on_work_item_call_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("TRANSIENT_WORK_ITEM");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_transient_5xx_on_work_item_type_call_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(200).set_body_json(work_item_json("Bug", "Active")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("TRANSIENT_WORK_ITEM_TYPE");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_not_found_on_work_item_type_call_returns_request_failed_not_not_found() {
    // The work item itself was found (call 1 succeeded) — a 404 on the
    // *second* call is an infrastructure anomaly (the type should always
    // exist once the work item does), not "work item not found". A naive
    // implementation that maps every 404 to NotFound uniformly fails this.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(200).set_body_json(work_item_json("Bug", "Active")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("TYPE_404");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "expected RequestFailed (not NotFound) for a 404 on the work-item-type call; got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_state_name_absent_from_work_item_type_states_returns_request_failed() {
    let server = MockServer::start().await;
    // The work item reports state "Mysterious", but the type's own `states`
    // table (looked up from call 2) never lists a state by that name — a
    // data-integrity failure, not a mapping this adapter can resolve.
    mount_happy_path(
        &server,
        "456",
        "Bug",
        "Mysterious",
        &[("New", "Proposed"), ("Active", "InProgress")],
    )
    .await;
    let env_var = test_pat_env_var("STATE_NAME_ABSENT");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_unrecognised_state_category_returns_request_failed() {
    let server = MockServer::start().await;
    // The state is found in the type's `states` table, but its `category`
    // value is not one of the five table entries this adapter knows how to
    // map — also a data-integrity failure.
    mount_happy_path(
        &server,
        "456",
        "Bug",
        "Active",
        &[("Active", "SomeFutureCategory")],
    )
    .await;
    let env_var = test_pat_env_var("UNRECOGNISED_CATEGORY");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_never_follows_a_redirect_from_the_work_item_endpoint() {
    let target = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/final"))
        .respond_with(ResponseTemplate::new(200).set_body_json(work_item_json("Bug", "Active")))
        .expect(0)
        .mount(&target)
        .await;

    let origin = MockServer::start().await;
    let redirect_location = format!("{}/final", target.uri());
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", redirect_location.as_str()),
        )
        .expect(1)
        .mount(&origin)
        .await;

    let env_var = test_pat_env_var("REDIRECT_NEVER_FOLLOWED");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&origin.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "a 302 response must never be followed and must surface as an error, not a silently \
         followed success; got {result:?}"
    );
    origin.verify().await;
    target.verify().await;
}

#[tokio::test]
async fn test_resolve_blocks_when_base_url_host_resolves_to_a_loopback_address() {
    // `AzureDevOpsAdapter::new` (the real, only-production constructor) is
    // used directly here — proving `build_hardened_client`'s
    // post-DNS-resolution IP blocking (issue-tracker.md §6 point 3) is wired
    // all the way through this adapter's actual resolve() path, not merely
    // unit-testing the resolver in isolation again (http_tests.rs already
    // does that). "localhost" resolves to a loopback address via the real
    // system resolver, which HardenedResolver blocks *before* any TCP
    // connect is attempted — no live server is needed at that target.
    let env_var = test_pat_env_var("LOOPBACK_BLOCK");
    std::env::set_var(&env_var, "pat-value");
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://localhost:9999".to_string(),
        auth_token_env: env_var,
    };
    let provider = AzureDevOpsAdapter::new(&profile, ORG, PROJECT)
        .expect("a valid https:// AzureDevOps profile must construct successfully");

    let result = with_test_bound(provider.resolve(&reference("456")), Duration::from_secs(5)).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "a base_url whose host resolves only to a loopback address must be blocked by the same \
         DNS-rebinding-safe HardenedResolver build_hardened_client installs for every other \
         non-GitHub adapter; got {result:?}"
    );
}

#[tokio::test]
async fn test_resolve_times_out_when_the_tracker_never_responds_in_time() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(work_item_json("Bug", "Active")),
        )
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("TIMEOUT");
    std::env::set_var(&env_var, "pat-value");
    let client = build_client_with_hardening(None, false, Duration::from_millis(100))
        .expect("a short-timeout test client must build");
    let provider = AzureDevOpsAdapter::with_client(client, server.uri(), ORG, PROJECT, &env_var);

    let started = Instant::now();
    let result = with_test_bound(provider.resolve(&reference("456")), Duration::from_secs(5)).await;
    let elapsed = started.elapsed();

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "expected the configured 100ms per-request timeout to fire well before the 5s test-level \
         safety bound; took {elapsed:?} instead, suggesting no timeout is applied"
    );
}

#[tokio::test]
async fn test_resolve_returns_request_failed_when_response_exceeds_the_size_cap() {
    let server = MockServer::start().await;
    let oversized_body = vec![b'x'; (MAX_RESPONSE_BODY_BYTES + 1) as usize];
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(oversized_body))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("RESPONSE_CAP");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — AuthenticationFailed (multiple distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_401_on_work_item_call_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("AUTH_401_WORK_ITEM");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_403_on_work_item_call_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("AUTH_403_WORK_ITEM");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_401_on_work_item_type_call_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(200).set_body_json(work_item_json("Bug", "Active")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(work_item_type_path("Bug")))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("AUTH_401_WORK_ITEM_TYPE");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — PAT handling (never consulted until needed, never
// leaked, sent exactly as Basic auth with an empty username)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_missing_auth_token_env_var_returns_invalid_configuration() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    // Deliberately never set — and unique enough that no other test in this
    // file (or run concurrently in this binary) could set it.
    let env_var = "ADO_TEST_PAT_DELIBERATELY_NEVER_SET_FOR_MISSING_VAR_TEST";
    std::env::remove_var(env_var);
    let provider = adapter(&server.uri(), ORG, PROJECT, env_var);

    let result = provider.resolve(&reference("456")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "a missing auth_token_env variable is a configuration problem, not a transient one; got \
         {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_sends_empty_username_and_pat_as_basic_auth_password() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "456", "Bug", "Active", &[("Active", "InProgress")]).await;
    let pat = "fake-test-ado-pat-not-a-real-secret";
    let env_var = test_pat_env_var("BASIC_AUTH_HEADER");
    std::env::set_var(&env_var, pat);
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;
    assert!(
        result.is_ok(),
        "sanity check: the round trip must succeed; got {result:?}"
    );

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let work_item_request = received
        .iter()
        .find(|request| request.url.path() == work_item_path("456"))
        .expect("the work item request must have been recorded");

    let expected_header = format!("Basic {}", STANDARD.encode(format!(":{pat}")));
    let actual_header = work_item_request
        .headers
        .get("authorization")
        .expect("an Authorization header must be present")
        .to_str()
        .expect("the Authorization header value must be valid UTF-8");
    assert_eq!(
        actual_header, expected_header,
        "expected HTTP Basic auth with an empty username and the PAT as the password"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_error_message_never_contains_the_raw_pat_value() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .expect(1)
        .mount(&server)
        .await;
    let pat = "super-secret-pat-must-never-leak";
    let env_var = test_pat_env_var("NO_LEAK");
    std::env::set_var(&env_var, pat);
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;

    let message = match result {
        Err(error) => error.to_string(),
        other => panic!("expected an Err for this test's setup, got {other:?}"),
    };
    assert!(
        !message.contains(pat),
        "the raw PAT value must never appear in an IssueTrackerError message; got {message:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — percent-encoding of a work-item-type name with a space
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_percent_encodes_a_work_item_type_name_containing_a_space() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(work_item_path("456")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(work_item_json("User Story", "Active")),
        )
        .expect(1)
        .mount(&server)
        .await;
    // The second call's exact encoded path is asserted via
    // `received_requests()` below rather than a `path()` matcher literal, so
    // this test does not itself assume which percent-encoding library/API
    // the implementation uses — only that the raw path it sends over the
    // wire has no literal, un-encoded space in it. `path_regex` (rather than
    // a second `path()` literal) deliberately avoids pinning the exact
    // encoded form here, and — just as importantly — avoids ambiguity with
    // the work-item mock above: an unconstrained `method("GET")`-only mock
    // would also match the work-item request itself.
    Mock::given(method("GET"))
        .and(path_regex(r"^/.*/_apis/wit/workitemtypes/.*$"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(work_item_type_json(
                "User Story",
                &[("Active", "InProgress")],
            )),
        )
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_pat_env_var("PERCENT_ENCODING");
    std::env::set_var(&env_var, "pat-value");
    let provider = adapter(&server.uri(), ORG, PROJECT, &env_var);

    let result = provider.resolve(&reference("456")).await;
    assert!(
        result.is_ok(),
        "sanity check: the round trip must succeed; got {result:?}"
    );

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let type_request = received
        .iter()
        .find(|request| request.url.path().contains("workitemtypes"))
        .expect("the work-item-type request must have been recorded");
    assert!(
        !type_request.url.path().contains(' '),
        "the request path must not contain a literal, un-encoded space; got {:?}",
        type_request.url.path()
    );
    assert!(
        type_request
            .url
            .path()
            .to_lowercase()
            .contains("user%20story"),
        "expected the space in \"User Story\" to be percent-encoded as %20; got {:?}",
        type_request.url.path()
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: AzureDevOpsAdapter::new — construction-time checks
// ---------------------------------------------------------------------------

#[test]
fn test_new_rejects_a_non_azure_devops_profile_variant() {
    let profile = TrackerProfile::Jira {
        base_url: "https://issues.example.com".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    };

    let result = AzureDevOpsAdapter::new(&profile, ORG, PROJECT);

    assert!(matches!(
        result,
        Err(IssueTrackerError::InvalidConfiguration(_))
    ));
}

#[test]
fn test_new_rejects_a_non_https_base_url_profile() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "http://ado.example.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };

    let result = AzureDevOpsAdapter::new(&profile, ORG, PROJECT);

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "AzureDevOpsAdapter::new must actually call build_hardened_client, which rejects a \
         non-https:// base_url; got {result:?}"
    );
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// Totality: `map_state_category` must never panic for any input string
    /// — a lazy implementation that indexes into a fixed-size table or
    /// otherwise assumes a restricted input domain would fail this for some
    /// generated value.
    #[test]
    fn test_property_map_state_category_never_panics_for_arbitrary_input(category in ".*") {
        let _ = map_state_category(&category);
    }

    /// Any category string that is not exactly one of the five table
    /// entries (issue-tracker.md §4's Azure DevOps row) must map to `None`
    /// — guards against a mapping that is too permissive (e.g. a
    /// substring/prefix match, or a case-insensitive comparison that was not
    /// supposed to be there).
    #[test]
    fn test_property_unknown_category_strings_always_map_to_none(
        category in ".*".prop_filter(
            "excludes the five known §4 category strings",
            |c| !matches!(c.as_str(), "Proposed" | "InProgress" | "Resolved" | "Completed" | "Removed"),
        ),
    ) {
        prop_assert_eq!(map_state_category(&category), None);
    }
}
