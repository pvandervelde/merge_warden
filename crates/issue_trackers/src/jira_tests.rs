//! Contract tests for the `jira` adapter (Task 9.2 of the issue-tracker
//! abstraction, ADR-007 / issue-tracker.md §4/§5/§6/§9.1).
//!
//! # Intent
//!
//! - Tier 1 (specification): [`map_status_category`]'s happy-path mapping for
//!   every category named in issue-tracker.md §4's Jira row, both directions
//!   (`"new"`/`"indeterminate"` → `Open`, `"done"` → `Closed`), each also
//!   exercised end to end through [`JiraAdapter::resolve`] against a
//!   `wiremock::MockServer` standing in for Jira's single REST call — not
//!   merely at the pure-function level — plus `kind()`.
//! - Tier 2 (adversarial/boundary): every `IssueTrackerError` variant this
//!   adapter can produce, each with at least two distinct triggering inputs
//!   where the contract calls for it (`NotFound`: 404 vs. the defensive
//!   cross-project case; `AuthenticationFailed`: 401 and 403;
//!   `RequestFailed`: 5xx, an oversized response, a never-followed redirect,
//!   a DNS-rebinding-blocked target, a request that times out, and an
//!   unrecognised `statusCategory.key`); the defensive `cross_project:
//!   Some(_)` backstop (never a panic, never a silent query — proven by a
//!   `.expect(0)` mock assertion, not merely by the return value); the
//!   binding Bearer-auth decision (exact `Authorization: Bearer {token}`
//!   header format, not Basic auth); the token read from `std::env::var` at
//!   call time and never embedded in any `IssueTrackerError` message;
//!   `project_key`'s documented lack of a role in the request path/URL; and
//!   the two thin construction-time checks (`JiraAdapter::new` rejects a
//!   non-`Jira` profile variant and a non-`https://` `base_url`, proving the
//!   real production constructor actually calls `build_hardened_client`
//!   rather than merely type-checking against it).
//! - Tier 3 (property): [`map_status_category`] never panics for arbitrary
//!   input, and any string outside the exact three-entry category table
//!   always maps to `None` — not just the literals exercised by Tier 1/2.
//!
//! # Test-double strategy
//!
//! Identical rationale to `azure_devops_tests.rs`'s own "Test-double
//! strategy" section — repeated here rather than cross-referenced since this
//! file is read independently:
//!
//! - [`JiraAdapter::with_client`] (test-only) injects a client built via
//!   [`build_client_with_hardening`] with `resolver: None` — every §6
//!   hardening property *except* post-DNS-resolution IP blocking (points 2,
//!   4, 5 apply; point 1's `https_only` is left off so the client can reach a
//!   plaintext `wiremock::MockServer` at all).
//! - [`JiraAdapter::new`] (the real, only-production constructor) is used
//!   directly by the handful of tests whose whole point is proving the
//!   production wiring itself: the HTTPS-only / non-`Jira`-profile rejection
//!   tests (no network needed), and the DNS-rebinding-blocked test
//!   (`localhost` resolves to a loopback address via the real system
//!   resolver, which [`crate::http::HardenedResolver`] blocks *before* any
//!   TCP connect is attempted).

use std::time::{Duration, Instant};

use proptest::prelude::*;
use serde_json::json;
use wiremock::{
    matchers::{method, path, query_param},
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
/// must not instead hang the suite. Mirrors `azure_devops_tests.rs`'s own
/// identical helper (private to each test module, so duplicated rather than
/// shared).
async fn with_test_bound<F: std::future::Future>(fut: F, bound: Duration) -> F::Output {
    tokio::time::timeout(bound, fut)
        .await
        .expect("operation exceeded its test-level time bound — it hung instead of failing fast")
}

/// Builds the `reqwest::Client` every functional test in this file injects
/// via [`JiraAdapter::with_client`]: every §6 hardening property this crate's
/// `build_client_with_hardening` can apply to a plaintext, loopback-bound
/// test double (redirect-disabled, 10s-timeout) — see the module doc
/// comment's "Test-double strategy" section for why `resolver` is `None` and
/// `https_only` is `false` here specifically.
fn default_test_client() -> reqwest::Client {
    build_client_with_hardening(None, false, Duration::from_secs(10))
        .expect("a permissive-but-still-redirect-disabled test client must build")
}

/// Builds a [`JiraAdapter`] pointed at `server_uri`, using
/// [`default_test_client`].
fn adapter(server_uri: &str, project_key: &str, auth_token_env: &str) -> JiraAdapter {
    JiraAdapter::with_client(
        default_test_client(),
        server_uri,
        project_key,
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

/// A `WorkItemReference` carrying a `cross_project` hint — Jira can never
/// produce this in correct operation (issue-tracker.md §5 point 1), but this
/// adapter must still handle it defensively (§5 point 4) rather than
/// panicking or silently falling back to its own configured `project_key`.
fn cross_project_reference(key: &str, project: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: Some(CrossProjectHint {
            project: project.to_string(),
        }),
    }
}

/// Minimal Jira issue REST response body
/// (`GET {base_url}/rest/api/3/issue/{key}?fields=status`) with
/// `fields.status.statusCategory.key` parameterised — the one field this
/// adapter's tests actually vary.
fn issue_json(status_category_key: &str) -> serde_json::Value {
    json!({
        "fields": {
            "status": {
                "name": "Some Native Status Name",
                "statusCategory": {
                    "key": status_category_key,
                    "name": "Some Category Display Name",
                    "id": 4
                }
            }
        }
    })
}

/// Shared project-scoping identifier most tests use unless a test
/// specifically needs to vary it.
const PROJECT_KEY: &str = "PROJ";

/// The issue path segment for `key` — shared so a path literal is not
/// repeated at every call site.
fn issue_path(key: &str) -> String {
    format!("/rest/api/3/issue/{key}")
}

/// Mounts the single issue-lookup mock for the common happy-path shape:
/// issue `key` resolves to `status_category_key`. Asserts the request
/// carries the documented `?fields=status` query parameter — a lazy
/// implementation that omits it, or that does not call the documented
/// endpoint at all, fails to satisfy this mock and the whole test fails, not
/// just the final assertion.
async fn mount_happy_path(server: &MockServer, key: &str, status_category_key: &str) {
    Mock::given(method("GET"))
        .and(path(issue_path(key)))
        .and(query_param("fields", "status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(status_category_key)))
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
/// `azure_devops_tests.rs`'s/`github_tests.rs`'s own pattern.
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
    format!("JIRA_TEST_TOKEN_{suffix}")
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — map_status_category, both directions
// ---------------------------------------------------------------------------

#[test]
fn test_map_status_category_new_maps_to_open() {
    assert_eq!(map_status_category("new"), Some(WorkItemState::Open));
}

#[test]
fn test_map_status_category_indeterminate_maps_to_open() {
    assert_eq!(
        map_status_category("indeterminate"),
        Some(WorkItemState::Open)
    );
}

#[test]
fn test_map_status_category_done_maps_to_closed() {
    assert_eq!(map_status_category("done"), Some(WorkItemState::Closed));
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — kind()
// ---------------------------------------------------------------------------

#[test]
fn test_kind_returns_jira_tracker_kind() {
    let provider = adapter(
        "http://unused.invalid",
        PROJECT_KEY,
        "JIRA_TEST_TOKEN_UNUSED_KIND",
    );

    assert_eq!(provider.kind(), TrackerKind::Jira);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — resolve() end-to-end, every table category
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_open_work_item_in_new_category_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "PROJ-123", "new").await;
    let env_var = test_token_env_var("OPEN_NEW");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_open_work_item_in_indeterminate_category_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "PROJ-123", "indeterminate").await;
    let env_var = test_token_env_var("OPEN_INDETERMINATE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_closed_work_item_in_done_category_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(&server, "PROJ-123", "done").await;
    let env_var = test_token_env_var("CLOSED_DONE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: map_status_category — adversarial / boundary
// ---------------------------------------------------------------------------

#[test]
fn test_map_status_category_unknown_category_returns_none() {
    assert_eq!(map_status_category("someFutureCategory"), None);
}

#[test]
fn test_map_status_category_empty_string_returns_none() {
    assert_eq!(map_status_category(""), None);
}

#[test]
fn test_map_status_category_is_case_sensitive() {
    // Jira's own category-key strings are exactly "new", "indeterminate",
    // "done" (issue-tracker.md §4) — an uppercase variant is not one of the
    // three table entries and must not coincidentally match.
    assert_eq!(map_status_category("New"), None);
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — NotFound (two distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_non_existent_issue_returns_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-999")))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("NOT_FOUND");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-999")).await;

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
    let env_var = test_token_env_var("CROSS_PROJECT_DEFENSIVE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider
        .resolve(&cross_project_reference("PROJ-123", "some-other-project"))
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
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-123")))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("TRANSIENT");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_unrecognised_status_category_key_returns_request_failed() {
    let server = MockServer::start().await;
    // The response parses successfully, but its statusCategory.key is not
    // one of the three table entries this adapter knows how to map — a
    // data-integrity failure, not a mapping this adapter can resolve.
    mount_happy_path(&server, "PROJ-123", "someFutureCategory").await;
    let env_var = test_token_env_var("UNRECOGNISED_CATEGORY");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_never_follows_a_redirect() {
    let target = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/final"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json("new")))
        .expect(0)
        .mount(&target)
        .await;

    let origin = MockServer::start().await;
    let redirect_location = format!("{}/final", target.uri());
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-123")))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", redirect_location.as_str()),
        )
        .expect(1)
        .mount(&origin)
        .await;

    let env_var = test_token_env_var("REDIRECT_NEVER_FOLLOWED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&origin.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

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
    // `JiraAdapter::new` (the real, only-production constructor) is used
    // directly here — proving `build_hardened_client`'s post-DNS-resolution
    // IP blocking (issue-tracker.md §6 point 3) is wired all the way through
    // this adapter's actual resolve() path, mirroring
    // `azure_devops_tests.rs`'s equivalent test exactly. "localhost" resolves
    // to a loopback address via the real system resolver, which
    // HardenedResolver blocks *before* any TCP connect is attempted — no
    // live server is needed at that target.
    let env_var = test_token_env_var("LOOPBACK_BLOCK");
    std::env::set_var(&env_var, "token-value");
    let profile = TrackerProfile::Jira {
        base_url: "https://localhost:9999".to_string(),
        auth_token_env: env_var,
    };
    let provider = JiraAdapter::new(&profile, PROJECT_KEY)
        .expect("a valid https:// Jira profile must construct successfully");

    let result = with_test_bound(
        provider.resolve(&reference("PROJ-123")),
        Duration::from_secs(5),
    )
    .await;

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
        .and(path(issue_path("PROJ-123")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(issue_json("new")),
        )
        .mount(&server)
        .await;
    let env_var = test_token_env_var("TIMEOUT");
    std::env::set_var(&env_var, "token-value");
    let client = build_client_with_hardening(None, false, Duration::from_millis(100))
        .expect("a short-timeout test client must build");
    let provider = JiraAdapter::with_client(client, server.uri(), PROJECT_KEY, &env_var);

    let started = Instant::now();
    let result = with_test_bound(
        provider.resolve(&reference("PROJ-123")),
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
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-123")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(oversized_body))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("RESPONSE_CAP");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — AuthenticationFailed (two distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_401_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-123")))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_401");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_403_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-123")))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_403");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — token handling (never consulted until needed, never
// leaked, sent exactly as `Authorization: Bearer {token}` — the binding
// auth-scope decision, NOT Jira Cloud's documented Basic auth)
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
    let env_var = "JIRA_TEST_TOKEN_DELIBERATELY_NEVER_SET_FOR_MISSING_VAR_TEST";
    std::env::remove_var(env_var);
    let provider = adapter(&server.uri(), PROJECT_KEY, env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "a missing auth_token_env variable is a configuration problem, not a transient one; got \
         {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_sends_bearer_authorization_header_with_exact_token_value() {
    // This is the test the task brief explicitly calls for: proof of the
    // binding decision to implement `Authorization: Bearer {token}`
    // uniformly (Jira Server/Data Center semantics), NOT Jira Cloud's
    // documented `Basic base64(email:api_token)` scheme — see this module's
    // doc comment for the full rationale and the known limitation this
    // represents for genuine Jira Cloud tenants.
    let server = MockServer::start().await;
    mount_happy_path(&server, "PROJ-123", "new").await;
    let token = "fake-test-jira-token-not-a-real-secret";
    let env_var = test_token_env_var("BEARER_AUTH_HEADER");
    std::env::set_var(&env_var, token);
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;
    assert!(
        result.is_ok(),
        "sanity check: the round trip must succeed; got {result:?}"
    );

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let issue_request = received
        .iter()
        .find(|request| request.url.path() == issue_path("PROJ-123"))
        .expect("the issue request must have been recorded");

    let expected_header = format!("Bearer {token}");
    let actual_header = issue_request
        .headers
        .get("authorization")
        .expect("an Authorization header must be present")
        .to_str()
        .expect("the Authorization header value must be valid UTF-8");
    assert_eq!(
        actual_header, expected_header,
        "expected HTTP Bearer auth with the token sent verbatim as the credential — NOT Jira \
         Cloud's documented Basic auth scheme"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_error_message_never_contains_the_raw_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path("PROJ-123")))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .expect(1)
        .mount(&server)
        .await;
    let token = "super-secret-jira-token-must-never-leak";
    let env_var = test_token_env_var("NO_LEAK");
    std::env::set_var(&env_var, token);
    let provider = adapter(&server.uri(), PROJECT_KEY, &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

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
// Tier 2: resolve() — project_key has no role in the request path/URL
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_url_path_is_independent_of_configured_project_key() {
    // Deliberately configured with a project_key that does NOT match the
    // issue key's own project prefix ("PROJ"). If resolve() ever
    // concatenated project_key into the request path (e.g.
    // `{base_url}/rest/api/3/{project_key}/issue/{key}` or similar), the
    // mock below — registered only at the documented
    // `/rest/api/3/issue/PROJ-123` path — would receive no matching request
    // and this call would fail; see this module's doc comment for why
    // project_key is accepted but never consulted here.
    let server = MockServer::start().await;
    mount_happy_path(&server, "PROJ-123", "new").await;
    let env_var = test_token_env_var("PROJECT_KEY_INDEPENDENCE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), "SOMETHING-ELSE-ENTIRELY", &env_var);

    let result = provider.resolve(&reference("PROJ-123")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: JiraAdapter::new — construction-time checks
// ---------------------------------------------------------------------------

#[test]
fn test_new_rejects_a_non_jira_profile_variant() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://ado.example.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };

    let result = JiraAdapter::new(&profile, PROJECT_KEY);

    assert!(matches!(
        result,
        Err(IssueTrackerError::InvalidConfiguration(_))
    ));
}

#[test]
fn test_new_rejects_a_non_https_base_url_profile() {
    let profile = TrackerProfile::Jira {
        base_url: "http://issues.example.com".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    };

    let result = JiraAdapter::new(&profile, PROJECT_KEY);

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "JiraAdapter::new must actually call build_hardened_client, which rejects a non-https:// \
         base_url; got {result:?}"
    );
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// Totality: `map_status_category` must never panic for any input
    /// string — a lazy implementation that indexes into a fixed-size table
    /// or otherwise assumes a restricted input domain would fail this for
    /// some generated value.
    #[test]
    fn test_property_map_status_category_never_panics_for_arbitrary_input(category in ".*") {
        let _ = map_status_category(&category);
    }

    /// Any category-key string that is not exactly one of the three table
    /// entries (issue-tracker.md §4's Jira row) must map to `None` — guards
    /// against a mapping that is too permissive (e.g. a substring/prefix
    /// match, or a case-insensitive comparison that was not supposed to be
    /// there).
    #[test]
    fn test_property_unknown_category_strings_always_map_to_none(
        category in ".*".prop_filter(
            "excludes the three known §4 category-key strings",
            |c| !matches!(c.as_str(), "new" | "indeterminate" | "done"),
        ),
    ) {
        prop_assert_eq!(map_status_category(&category), None);
    }
}
