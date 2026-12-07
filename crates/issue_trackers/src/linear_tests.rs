//! Contract tests for the `linear` adapter (Task 9.4 of the issue-tracker
//! abstraction, ADR-007 / issue-tracker.md §4/§5/§6/§9.1).
//!
//! # Intent
//!
//! - Tier 1 (specification): [`map_state_type`]'s happy-path mapping for
//!   every `state.type` value named in issue-tracker.md §4's Linear row
//!   (`"triage"`/`"backlog"`/`"unstarted"`/`"started"` → `Open`,
//!   `"completed"`/`"cancelled"` → `Closed`), each also exercised end to end
//!   through [`LinearAdapter::resolve`] against a `wiremock::MockServer`
//!   standing in for Linear's single GraphQL POST — not merely at the
//!   pure-function level — plus `kind()`.
//! - Tier 2 (adversarial/boundary): every `IssueTrackerError` variant this
//!   adapter can produce, each with at least two distinct triggering inputs
//!   where the contract calls for it:
//!   - `NotFound`: `data.issue: null` (the expected "not found" shape) vs.
//!     the defensive `cross_project: Some(_)` backstop.
//!   - `AuthenticationFailed`: a transport-layer 401 *and* 403, plus the
//!     200-with-an-authentication-shaped-`errors`-array case via *both* the
//!     message-substring heuristic and the `extensions.code` heuristic —
//!     this adapter is written to handle both plausible Linear
//!     authentication-failure signalling mechanisms (see `linear.rs`'s
//!     module doc comment's "GENUINE DESIGN SURFACE" section), so both are
//!     tested.
//!   - `RequestFailed`: a transient 5xx, a 200-with-a-generic-(non-auth-
//!     shaped)-`errors`-array (including a "not found"-*shaped* in-band
//!     error, which must NOT be coerced into `NotFound` by guesswork — see
//!     below), an unrecognised `state.type`, an oversized response, a
//!     never-followed redirect, a DNS-rebinding-blocked target, and a
//!     request that times out.
//!
//!   Also covered: the defensive `cross_project: Some(_)` backstop (never a
//!   panic, never a silent query — proven by a `.expect(0)` mock assertion,
//!   not merely by the return value); the binding no-`"Bearer "`-prefix
//!   `Authorization` header decision; the token read from `std::env::var` at
//!   call time and never embedded in any `IssueTrackerError` message; the
//!   exact GraphQL request body shape (`query` + `variables.id`, verified
//!   against the raw bytes of a received request body, not merely assumed
//!   from a passing happy-path test); `team_key`'s documented lack of a role
//!   in the request body; and the two thin construction-time checks
//!   (`LinearAdapter::new` rejects a non-`Linear` profile variant; there is
//!   no analogous non-`https://`-`base_url` check for this adapter — see
//!   "Deliberately absent" below). [`is_authentication_shaped_graphql_error`]
//!   and [`classify_graphql_errors`] (both private) are additionally
//!   exercised directly, not only indirectly through `resolve()`.
//! - Tier 3 (property): [`map_state_type`] never panics for arbitrary input
//!   and any string outside the exact six-entry table always maps to `None`;
//!   [`is_authentication_shaped_graphql_error`] never panics for arbitrary
//!   message/code strings and never misclassifies a message free of every
//!   recognised keyword.
//!
//! # Deliberately absent: "non-`https://` profile rejected"
//!
//! [`TrackerProfile::Linear`] has no `base_url` field — see `linear.rs`'s
//! module doc comment's final section ("SKIPPED per task brief"). There is
//! therefore no operator-supplied connection string for
//! `TrackerProfile::validate` to reject here, and no test for it in this
//! file — noted explicitly per the Task 9.4 brief, rather than silently
//! omitted. The fixed endpoint itself is `https://` by construction, and the
//! runtime hardening properties that matter for *this* adapter (redirect
//! policy, per-request timeout, response-size cap, and the DNS-rebinding-safe
//! resolver — `api.linear.app` is still a DNS name resolved fresh on every
//! call) are all still fully tested below.
//!
//! # Test-double strategy
//!
//! - [`LinearAdapter::with_client`] (test-only) injects a client built via
//!   [`build_client_with_hardening`] with `resolver: None` — every §6
//!   hardening property *except* post-DNS-resolution IP blocking (points 2,
//!   4, 5 apply; point 1's `https_only` is left off so the client can reach a
//!   plaintext `wiremock::MockServer` at all). Used by the large majority of
//!   this file's functional tests.
//! - [`LinearAdapter::with_hardened_client_and_endpoint`] (test-only) instead
//!   builds its client via the *real* [`build_hardened_client`] (so
//!   `https_only` and [`crate::http::HardenedResolver`] are genuinely
//!   installed, exactly as [`LinearAdapter::new`] would), while still
//!   allowing the endpoint to be pointed away from
//!   [`LINEAR_GRAPHQL_ENDPOINT`]. Used only by the DNS-rebinding-blocked
//!   test below — the equivalent, for this adapter, of
//!   `jira_tests.rs`'s/`gitlab_tests.rs`'s trick of pointing the real
//!   production constructor at `https://localhost:PORT` through their
//!   profile's `base_url` (a lever this adapter's profile does not have).

use std::time::{Duration, Instant};

use proptest::prelude::*;
use serde_json::json;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::http::{build_client_with_hardening, MAX_RESPONSE_BODY_BYTES};
use crate::CrossProjectHint;

// ---------------------------------------------------------------------------
// Shared test infrastructure
// ---------------------------------------------------------------------------

/// Runs `fut` under an external `bound`, panicking with a diagnostic message
/// if it is not reached — a test whose whole point is "this must fail fast"
/// must not instead hang the suite. Mirrors `jira_tests.rs`'s/
/// `gitlab_tests.rs`'s own identical helper (private to each test module, so
/// duplicated rather than shared).
async fn with_test_bound<F: std::future::Future>(fut: F, bound: Duration) -> F::Output {
    tokio::time::timeout(bound, fut)
        .await
        .expect("operation exceeded its test-level time bound — it hung instead of failing fast")
}

/// Builds the `reqwest::Client` every plaintext-`wiremock`-backed test in
/// this file injects via [`LinearAdapter::with_client`]: every §6 hardening
/// property this crate's `build_client_with_hardening` can apply to a
/// plaintext, loopback-bound test double (redirect-disabled, 10s-timeout) —
/// see the module doc comment's "Test-double strategy" section for why
/// `resolver` is `None` and `https_only` is `false` here specifically.
fn default_test_client() -> reqwest::Client {
    build_client_with_hardening(None, false, Duration::from_secs(10))
        .expect("a permissive-but-still-redirect-disabled test client must build")
}

/// Builds a [`LinearAdapter`] pointed at `endpoint`, using
/// [`default_test_client`].
fn adapter(endpoint: &str, team_key: &str, auth_token_env: &str) -> LinearAdapter {
    LinearAdapter::with_client(default_test_client(), endpoint, team_key, auth_token_env)
}

/// The single GraphQL endpoint path every mock in this file mounts against —
/// Linear has exactly one fixed endpoint, so (unlike the REST adapters) no
/// per-call-site path varies.
const GRAPHQL_PATH: &str = "/graphql";

/// Builds the full test endpoint URL for `server`.
fn endpoint_for(server: &MockServer) -> String {
    format!("{}{GRAPHQL_PATH}", server.uri())
}

/// A `WorkItemReference` with native key `key` and no cross-project hint —
/// the only shape this adapter should ever receive in correct operation.
fn reference(key: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: None,
    }
}

/// A `WorkItemReference` carrying a `cross_project` hint — Linear can never
/// produce this in correct operation (issue-tracker.md §5 point 1), but this
/// adapter must still handle it defensively (§5 point 4) rather than
/// panicking or silently querying the identifier alone.
fn cross_project_reference(key: &str, project: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: Some(CrossProjectHint {
            project: project.to_string(),
        }),
    }
}

/// Minimal successful Linear GraphQL response body, `state.type`
/// parameterised — the one field this adapter's happy-path tests actually
/// vary.
fn issue_found_json(state_type: &str) -> serde_json::Value {
    json!({
        "data": {
            "issue": {
                "identifier": "ENG-123",
                "state": { "type": state_type }
            }
        }
    })
}

/// The expected GraphQL "not found" response shape (issue-tracker.md §4/§9.1
/// Linear "GENUINE DESIGN SURFACE" point 3): `data.issue` is `null`, no
/// top-level `errors` array at all.
fn issue_not_found_json() -> serde_json::Value {
    json!({ "data": { "issue": null } })
}

/// A 200-status GraphQL response carrying a non-empty top-level `errors`
/// array, with `message` and an optional `extensions.code` parameterised —
/// the shape every "in-band GraphQL error" test in this file varies.
fn graphql_errors_json(message: &str, code: Option<&str>) -> serde_json::Value {
    let mut error = json!({ "message": message, "path": ["issue"] });
    if let Some(code) = code {
        error["extensions"] = json!({ "code": code });
    }
    json!({ "errors": [error] })
}

/// Shared team-scoping identifier most tests use unless a test specifically
/// needs to vary it.
const TEAM_KEY: &str = "ENG";

/// Mounts the single GraphQL-call mock for the common happy-path shape:
/// any POST to the fixed endpoint resolves to `state_type`. A lazy
/// implementation that never issues this POST at all, or issues it to the
/// wrong path, fails to satisfy this mock and the whole test fails, not just
/// the final assertion.
async fn mount_happy_path(server: &MockServer, state_type: &str) {
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_found_json(state_type)))
        .expect(1)
        .mount(server)
        .await;
}

/// Asserts `result` is `Ok(WorkItemResolution::Found { state: expected })`.
///
/// `IssueTrackerError` deliberately derives neither `PartialEq` nor `Clone`
/// in the production contract (`lib.rs`), so a bare `assert_eq!(result,
/// Ok(...))` does not type-check — every "must be `Found`" assertion in this
/// file goes through this helper instead, matching
/// `jira_tests.rs`'s/`gitlab_tests.rs`'s own pattern.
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
/// token, so concurrently-running tests (the default `cargo test` behaviour)
/// never observe each other's `std::env::set_var`/absence of it.
fn test_token_env_var(suffix: &str) -> String {
    format!("LINEAR_TEST_TOKEN_{suffix}")
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — map_state_type, both directions
// ---------------------------------------------------------------------------

#[test]
fn test_map_state_type_triage_maps_to_open() {
    assert_eq!(map_state_type("triage"), Some(WorkItemState::Open));
}

#[test]
fn test_map_state_type_backlog_maps_to_open() {
    assert_eq!(map_state_type("backlog"), Some(WorkItemState::Open));
}

#[test]
fn test_map_state_type_unstarted_maps_to_open() {
    assert_eq!(map_state_type("unstarted"), Some(WorkItemState::Open));
}

#[test]
fn test_map_state_type_started_maps_to_open() {
    assert_eq!(map_state_type("started"), Some(WorkItemState::Open));
}

#[test]
fn test_map_state_type_completed_maps_to_closed() {
    assert_eq!(map_state_type("completed"), Some(WorkItemState::Closed));
}

#[test]
fn test_map_state_type_cancelled_maps_to_closed() {
    assert_eq!(map_state_type("cancelled"), Some(WorkItemState::Closed));
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — kind()
// ---------------------------------------------------------------------------

#[test]
fn test_kind_returns_linear_tracker_kind() {
    let provider = adapter(
        "http://unused.invalid/graphql",
        TEAM_KEY,
        "LINEAR_TEST_TOKEN_UNUSED_KIND",
    );

    assert_eq!(provider.kind(), TrackerKind::Linear);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — resolve() end-to-end, every table state.type
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_triage_state_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "triage").await;
    let env_var = test_token_env_var("OPEN_TRIAGE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_backlog_state_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "backlog").await;
    let env_var = test_token_env_var("OPEN_BACKLOG");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_unstarted_state_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "unstarted").await;
    let env_var = test_token_env_var("OPEN_UNSTARTED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_started_state_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "started").await;
    let env_var = test_token_env_var("OPEN_STARTED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_completed_state_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "completed").await;
    let env_var = test_token_env_var("CLOSED_COMPLETED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_cancelled_state_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "cancelled").await;
    let env_var = test_token_env_var("CLOSED_CANCELLED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: map_state_type — adversarial / boundary
// ---------------------------------------------------------------------------

#[test]
fn test_map_state_type_unknown_type_returns_none() {
    assert_eq!(map_state_type("someFutureStateType"), None);
}

#[test]
fn test_map_state_type_empty_string_returns_none() {
    assert_eq!(map_state_type(""), None);
}

#[test]
fn test_map_state_type_is_case_sensitive() {
    // Linear's own state.type strings are exactly "triage"/"backlog"/
    // "unstarted"/"started"/"completed"/"cancelled" (issue-tracker.md §4) —
    // an uppercase variant is not one of the six table entries and must not
    // coincidentally match.
    assert_eq!(map_state_type("Started"), None);
}

// ---------------------------------------------------------------------------
// Tier 2: is_authentication_shaped_graphql_error / classify_graphql_errors
// (private helpers, exercised directly as well as indirectly via resolve())
// ---------------------------------------------------------------------------

fn error_entry(message: &str, code: Option<&str>) -> GraphQlErrorEntry {
    GraphQlErrorEntry {
        message: message.to_string(),
        extensions: code.map(|code| GraphQlErrorExtensions {
            code: Some(code.to_string()),
        }),
    }
}

#[test]
fn test_is_authentication_shaped_detects_authentication_substring_in_message() {
    let error = error_entry("Authentication failed for this request", None);
    assert!(is_authentication_shaped_graphql_error(&error));
}

#[test]
fn test_is_authentication_shaped_detects_unauthorized_substring_case_insensitively() {
    let error = error_entry("request was UNAUTHORIZED", None);
    assert!(is_authentication_shaped_graphql_error(&error));
}

#[test]
fn test_is_authentication_shaped_detects_extensions_code_authentication_error() {
    let error = error_entry("something went wrong", Some("AUTHENTICATION_ERROR"));
    assert!(is_authentication_shaped_graphql_error(&error));
}

#[test]
fn test_is_authentication_shaped_detects_extensions_code_unauthenticated_case_insensitively() {
    let error = error_entry("something went wrong", Some("unauthenticated"));
    assert!(is_authentication_shaped_graphql_error(&error));
}

#[test]
fn test_is_authentication_shaped_returns_false_for_a_generic_error() {
    let error = error_entry("Cannot query field \"bogus\" on type \"Issue\"", None);
    assert!(!is_authentication_shaped_graphql_error(&error));
}

#[test]
fn test_is_authentication_shaped_returns_false_for_a_not_found_shaped_message() {
    // A plausible "entity not found" in-band error must NOT be
    // misclassified as an authentication failure — see linear.rs's module
    // doc comment's "GENUINE DESIGN SURFACE" section, point 3.
    let error = error_entry("Entity not found", None);
    assert!(!is_authentication_shaped_graphql_error(&error));
}

#[test]
fn test_classify_graphql_errors_returns_authentication_failed_when_any_entry_is_auth_shaped() {
    let errors = vec![
        error_entry("a generic unrelated error", None),
        error_entry("Authentication required", None),
    ];

    assert!(matches!(
        classify_graphql_errors(&errors),
        IssueTrackerError::AuthenticationFailed(_)
    ));
}

#[test]
fn test_classify_graphql_errors_returns_request_failed_when_no_entry_is_auth_shaped() {
    let errors = vec![error_entry("a generic unrelated error", None)];

    assert!(matches!(
        classify_graphql_errors(&errors),
        IssueTrackerError::RequestFailed(_)
    ));
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — NotFound (two distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_non_existent_issue_returns_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_not_found_json()))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("NOT_FOUND");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-999")).await;

    assert_not_found(result);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_defensive_cross_project_hint_returns_not_found_without_panic() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("CROSS_PROJECT_DEFENSIVE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider
        .resolve(&cross_project_reference("ENG-123", "some-other-project"))
        .await;

    assert_not_found(result);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — RequestFailed (many distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_transient_5xx_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("TRANSIENT");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_200_with_generic_errors_array_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(graphql_errors_json("Internal server error", None)),
        )
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("GENERIC_GRAPHQL_ERROR");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_200_with_not_found_shaped_in_band_error_returns_request_failed_not_not_found()
{
    // A "not found"-*shaped* in-band GraphQL error (as opposed to the
    // expected `data.issue: null` shape) must be treated conservatively as
    // RequestFailed, never silently coerced into NotFound by guesswork — see
    // linear.rs's module doc comment's "GENUINE DESIGN SURFACE" section,
    // point 3.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(graphql_errors_json("Entity not found", None)),
        )
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("NOT_FOUND_SHAPED_ERROR");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "a 'not found'-shaped in-band error must not be guessed into NotFound; got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_unrecognised_state_type_returns_request_failed() {
    let server = MockServer::start().await;
    // The response parses successfully, but its state.type is not one of
    // the six table entries this adapter knows how to map — a
    // data-integrity failure, not a mapping this adapter can resolve.
    mount_happy_path(&server, "someFutureStateType").await;
    let env_var = test_token_env_var("UNRECOGNISED_STATE_TYPE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_never_follows_a_redirect() {
    let target = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/final"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_found_json("started")))
        .expect(0)
        .mount(&target)
        .await;

    let origin = MockServer::start().await;
    let redirect_location = format!("{}/final", target.uri());
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", redirect_location.as_str()),
        )
        .expect(1)
        .mount(&origin)
        .await;

    let env_var = test_token_env_var("REDIRECT_NEVER_FOLLOWED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&origin), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "a 302 response must never be followed and must surface as an error, not a silently \
         followed success; got {result:?}"
    );
    origin.verify().await;
    target.verify().await;
}

#[tokio::test]
async fn test_resolve_blocks_when_endpoint_host_resolves_to_a_loopback_address() {
    // Unlike every other non-GitHub adapter, LinearAdapter::new's production
    // endpoint is not configurable through `profile` at all (no `base_url`
    // field) — so `with_hardened_client_and_endpoint` is used here instead
    // of the real `LinearAdapter::new`, to build the client the exact same
    // way `new` would (via the real `build_hardened_client`) while still
    // pointing it at a loopback-resolving host. "localhost" resolves to a
    // loopback address via the real system resolver, which HardenedResolver
    // blocks *before* any TCP connect is attempted — no live server is
    // needed at that target.
    let env_var = test_token_env_var("LOOPBACK_BLOCK");
    std::env::set_var(&env_var, "token-value");
    let profile = TrackerProfile::Linear {
        auth_token_env: env_var,
    };
    let provider = LinearAdapter::with_hardened_client_and_endpoint(
        &profile,
        "https://localhost:9999/graphql",
        TEAM_KEY,
    )
    .expect("a valid TrackerProfile::Linear must construct successfully");

    let result = with_test_bound(
        provider.resolve(&reference("ENG-123")),
        Duration::from_secs(5),
    )
    .await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "an endpoint host resolving only to a loopback address must be blocked by the same \
         DNS-rebinding-safe HardenedResolver build_hardened_client installs for every other \
         non-GitHub adapter; got {result:?}"
    );
}

#[tokio::test]
async fn test_resolve_times_out_when_the_tracker_never_responds_in_time() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(issue_found_json("started")),
        )
        .mount(&server)
        .await;
    let env_var = test_token_env_var("TIMEOUT");
    std::env::set_var(&env_var, "token-value");
    let client = build_client_with_hardening(None, false, Duration::from_millis(100))
        .expect("a short-timeout test client must build");
    let provider = LinearAdapter::with_client(client, endpoint_for(&server), TEAM_KEY, &env_var);

    let started = Instant::now();
    let result = with_test_bound(
        provider.resolve(&reference("ENG-123")),
        Duration::from_secs(5),
    )
    .await;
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
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(oversized_body))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("RESPONSE_CAP");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — AuthenticationFailed (four distinct triggers across
// the two plausible Linear signalling mechanisms)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_401_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_401");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_403_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_403");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_200_with_authentication_shaped_message_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(graphql_errors_json("Authentication failed", None)),
        )
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_200_MESSAGE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "a 200-status response with an authentication-shaped in-band error must still be \
         classified as AuthenticationFailed; got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_200_with_authentication_shaped_extensions_code_returns_authentication_failed()
{
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(graphql_errors_json(
                "request rejected",
                Some("UNAUTHENTICATED"),
            )),
        )
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_200_EXTENSIONS_CODE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "a 200-status response whose in-band error carries an authentication-shaped \
         extensions.code must still be classified as AuthenticationFailed; got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — token handling (never consulted until needed, never
// leaked, sent exactly as `Authorization: {token}` — NO "Bearer " prefix,
// the binding auth-scope decision for this adapter)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_missing_auth_token_env_var_returns_invalid_configuration() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    // Deliberately never set — and unique enough that no other test in this
    // file (or run concurrently in this binary) could set it.
    let env_var = "LINEAR_TEST_TOKEN_DELIBERATELY_NEVER_SET_FOR_MISSING_VAR_TEST";
    std::env::remove_var(env_var);
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "a missing auth_token_env variable is a configuration problem, not a transient one; got \
         {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_sends_raw_token_authorization_header_with_no_bearer_prefix() {
    // This is the binding decision the task brief explicitly calls for:
    // `Authorization: {token}` verbatim, confirmed directly against Linear's
    // own documentation — NOT `Authorization: Bearer {token}` like every
    // other `Authorization`-header-using adapter in this crate (Jira).
    let server = MockServer::start().await;
    mount_happy_path(&server, "started").await;
    let token = "fake-test-linear-api-key-not-a-real-secret";
    let env_var = test_token_env_var("RAW_AUTH_HEADER");
    std::env::set_var(&env_var, token);
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;
    assert!(
        result.is_ok(),
        "sanity check: the round trip must succeed; got {result:?}"
    );

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let graphql_request = received
        .iter()
        .find(|request| request.url.path() == GRAPHQL_PATH)
        .expect("the GraphQL request must have been recorded");

    let actual_header = graphql_request
        .headers
        .get("authorization")
        .expect("an Authorization header must be present")
        .to_str()
        .expect("the Authorization header value must be valid UTF-8");
    assert_eq!(
        actual_header, token,
        "expected the raw token with NO 'Bearer ' prefix (Linear's documented scheme); got \
         {actual_header:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_error_message_never_contains_the_raw_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(GRAPHQL_PATH))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .expect(1)
        .mount(&server)
        .await;
    let token = "super-secret-linear-api-key-must-never-leak";
    let env_var = test_token_env_var("NO_LEAK");
    std::env::set_var(&env_var, token);
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;

    let message = match result {
        Err(error) => error.to_string(),
        other => panic!("expected an Err for this test's setup, got {other:?}"),
    };
    assert!(
        !message.contains(token),
        "the raw token value must never appear in an IssueTrackerError message; got {message:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — GraphQL request body shape, verified against the raw
// received request, not merely assumed from a passing happy-path test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_sends_graphql_body_with_id_variable_matching_reference_key() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "started").await;
    let env_var = test_token_env_var("BODY_SHAPE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), TEAM_KEY, &env_var);

    let result = provider.resolve(&reference("ENG-456")).await;
    assert!(
        result.is_ok(),
        "sanity check: the round trip must succeed; got {result:?}"
    );

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let graphql_request = received
        .iter()
        .find(|request| request.url.path() == GRAPHQL_PATH)
        .expect("the GraphQL request must have been recorded");

    let content_type = graphql_request
        .headers
        .get("content-type")
        .expect("a Content-Type header must be present")
        .to_str()
        .expect("the Content-Type header value must be valid UTF-8");
    assert!(
        content_type.contains("application/json"),
        "expected a JSON request body (reqwest's .json() helper sets this automatically); got \
         {content_type:?}"
    );

    let body: serde_json::Value =
        serde_json::from_slice(&graphql_request.body).expect("the request body must be valid JSON");
    assert_eq!(
        body["variables"]["id"],
        json!("ENG-456"),
        "expected the GraphQL `variables.id` to carry reference.key verbatim; got body {body:?}"
    );
    let query = body["query"]
        .as_str()
        .expect("the GraphQL `query` field must be a string");
    assert!(
        query.contains("issue") && query.contains("$id"),
        "expected the GraphQL query text to reference the `issue` field and the `$id` variable; \
         got {query:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — team_key has no role in the GraphQL request body
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_graphql_variables_are_independent_of_configured_team_key() {
    // Deliberately configured with a team_key that does NOT match the issue
    // key's own team prefix ("ENG"). If resolve() ever used team_key to
    // build the id variable (rather than reference.key verbatim), this
    // round trip would send a different `id` than "ENG-123" and the
    // body-shape assertion below would fail; see linear.rs's module doc
    // comment for why team_key is accepted but never consulted here.
    let server = MockServer::start().await;
    mount_happy_path(&server, "started").await;
    let env_var = test_token_env_var("TEAM_KEY_INDEPENDENCE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&endpoint_for(&server), "SOMETHING-ELSE-ENTIRELY", &env_var);

    let result = provider.resolve(&reference("ENG-123")).await;
    assert_found(result, WorkItemState::Open);

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let graphql_request = received
        .iter()
        .find(|request| request.url.path() == GRAPHQL_PATH)
        .expect("the GraphQL request must have been recorded");
    let body: serde_json::Value =
        serde_json::from_slice(&graphql_request.body).expect("the request body must be valid JSON");
    assert_eq!(body["variables"]["id"], json!("ENG-123"));
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: LinearAdapter::new — construction-time checks
// ---------------------------------------------------------------------------

#[test]
fn test_new_rejects_a_non_linear_profile_variant() {
    let profile = TrackerProfile::Jira {
        base_url: "https://issues.example.com".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    };

    let result = LinearAdapter::new(&profile, TEAM_KEY);

    assert!(matches!(
        result,
        Err(IssueTrackerError::InvalidConfiguration(_))
    ));
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// Totality: `map_state_type` must never panic for any input string — a
    /// lazy implementation that indexes into a fixed-size table or otherwise
    /// assumes a restricted input domain would fail this for some generated
    /// value.
    #[test]
    fn test_property_map_state_type_never_panics_for_arbitrary_input(state_type in ".*") {
        let _ = map_state_type(&state_type);
    }

    /// Any state.type string that is not exactly one of the six table
    /// entries (issue-tracker.md §4's Linear row) must map to `None` — guards
    /// against a mapping that is too permissive (e.g. a substring/prefix
    /// match, or a case-insensitive comparison that was not supposed to be
    /// there).
    #[test]
    fn test_property_unknown_state_type_strings_always_map_to_none(
        state_type in ".*".prop_filter(
            "excludes the six known §4 state.type strings",
            |s| !matches!(
                s.as_str(),
                "triage" | "backlog" | "unstarted" | "started" | "completed" | "cancelled"
            ),
        ),
    ) {
        prop_assert_eq!(map_state_type(&state_type), None);
    }

    /// Totality: the authentication-shaped heuristic must never panic for
    /// any generated message/code pair.
    #[test]
    fn test_property_is_authentication_shaped_never_panics_for_arbitrary_input(
        message in ".*",
        code in proptest::option::of(".*"),
    ) {
        let error = error_entry(&message, code.as_deref());
        let _ = is_authentication_shaped_graphql_error(&error);
    }

    /// A message/code pair containing neither recognised keyword, in any
    /// case, must never be classified as authentication-shaped — guards
    /// against an overly permissive heuristic (e.g. one that matches on an
    /// unrelated substring).
    #[test]
    fn test_property_messages_without_recognised_keywords_are_never_authentication_shaped(
        message in "[a-z ]{0,40}".prop_filter(
            "excludes the recognised authentication/unauthorized substrings",
            |s| {
                let lower = s.to_lowercase();
                !lower.contains("authentication") && !lower.contains("unauthorized")
            },
        ),
    ) {
        let error = error_entry(&message, None);
        prop_assert!(!is_authentication_shaped_graphql_error(&error));
    }
}
