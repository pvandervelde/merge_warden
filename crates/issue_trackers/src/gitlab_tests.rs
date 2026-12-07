//! Contract tests for the `gitlab` adapter (Task 9.3 of the issue-tracker
//! abstraction, ADR-007 / issue-tracker.md §4/§5/§6/§9.1).
//!
//! # Intent
//!
//! - Tier 1 (specification): [`map_issue_state`]'s happy-path mapping for
//!   both states named in issue-tracker.md §4's GitLab row (`"opened"` →
//!   `Open`, `"closed"` → `Closed`), each also exercised end to end through
//!   [`GitLabAdapter::resolve`] against a `wiremock::MockServer` standing in
//!   for GitLab's single REST call — not merely at the pure-function level
//!   — plus `kind()`.
//! - Tier 2 (adversarial/boundary): every `IssueTrackerError` variant this
//!   adapter can produce, each with at least two distinct triggering inputs
//!   where the contract calls for it (`NotFound`: a 404 on the configured
//!   project vs. an inaccessible/non-existent cross-project target;
//!   `AuthenticationFailed`: 401 and 403; `RequestFailed`: 5xx, an oversized
//!   response, a never-followed redirect, a DNS-rebinding-blocked target, a
//!   request that times out, and an unrecognised `state`); the
//!   **non-defensive** cross-project routing this adapter alone among the
//!   non-GitHub adapters implements — both the precedence rule (an explicit
//!   `cross_project` hint always wins over the configured `project_path`,
//!   mirroring [`crate::github::GitHubAdapter`]'s rule exactly) and proof
//!   that an inaccessible cross-project target genuinely reaches the network
//!   (a `.expect(1)` mock assertion, in deliberate contrast to
//!   `jira_tests.rs`'s/`azure_devops_tests.rs`'s `.expect(0)` for their
//!   purely-defensive backstop); the `PRIVATE-TOKEN` header's exact format
//!   (not `Authorization: Bearer`/`Basic`); the token read from
//!   `std::env::var` at call time and never embedded in any
//!   `IssueTrackerError` message; the `%2F`-encoding GitLab's `:id`
//!   parameter requires for a multi-segment project path, verified directly
//!   against the raw bytes of a received request's URL path (not merely
//!   assumed from a passing happy-path test); and the two thin
//!   construction-time checks (`GitLabAdapter::new` rejects a non-`GitLab`
//!   profile variant and a non-`https://` `base_url`, proving the real
//!   production constructor actually calls `build_hardened_client` rather
//!   than merely type-checking against it).
//! - Tier 3 (property): [`map_issue_state`] never panics for arbitrary
//!   input, and any string outside the exact two-entry state table always
//!   maps to `None` — not just the literals exercised by Tier 1/2.
//!
//! # Test-double strategy
//!
//! Identical rationale to `jira_tests.rs`'s/`azure_devops_tests.rs`'s own
//! "Test-double strategy" sections — repeated here rather than
//! cross-referenced since this file is read independently:
//!
//! - [`GitLabAdapter::with_client`] (test-only) injects a client built via
//!   [`build_client_with_hardening`] with `resolver: None` — every §6
//!   hardening property *except* post-DNS-resolution IP blocking (points 2,
//!   4, 5 apply; point 1's `https_only` is left off so the client can reach a
//!   plaintext `wiremock::MockServer` at all).
//! - [`GitLabAdapter::new`] (the real, only-production constructor) is used
//!   directly by the handful of tests whose whole point is proving the
//!   production wiring itself: the HTTPS-only / non-`GitLab`-profile
//!   rejection tests (no network needed), and the DNS-rebinding-blocked test
//!   (`localhost` resolves to a loopback address via the real system
//!   resolver, which [`crate::http::HardenedResolver`] blocks *before* any
//!   TCP connect is attempted).

use std::time::{Duration, Instant};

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
/// if it is not reached — a test whose whole point is "this must fail fast"
/// must not instead hang the suite. Mirrors `jira_tests.rs`'s/
/// `azure_devops_tests.rs`'s own identical helper (private to each test
/// module, so duplicated rather than shared).
async fn with_test_bound<F: std::future::Future>(fut: F, bound: Duration) -> F::Output {
    tokio::time::timeout(bound, fut)
        .await
        .expect("operation exceeded its test-level time bound — it hung instead of failing fast")
}

/// Builds the `reqwest::Client` every functional test in this file injects
/// via [`GitLabAdapter::with_client`]: every §6 hardening property this
/// crate's `build_client_with_hardening` can apply to a plaintext,
/// loopback-bound test double (redirect-disabled, 10s-timeout) — see the
/// module doc comment's "Test-double strategy" section for why `resolver` is
/// `None` and `https_only` is `false` here specifically.
fn default_test_client() -> reqwest::Client {
    build_client_with_hardening(None, false, Duration::from_secs(10))
        .expect("a permissive-but-still-redirect-disabled test client must build")
}

/// Builds a [`GitLabAdapter`] pointed at `server_uri`, using
/// [`default_test_client`].
fn adapter(server_uri: &str, project_path: &str, auth_token_env: &str) -> GitLabAdapter {
    GitLabAdapter::with_client(
        default_test_client(),
        server_uri,
        project_path,
        auth_token_env,
    )
}

/// A `WorkItemReference` with native key `key` and no cross-project hint —
/// the shape this adapter receives when the reference text carried no
/// explicit cross-project prefix (issue-tracker.md §5 point 1): `resolve`
/// must target the configured `project_path` in this case.
fn reference(key: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: None,
    }
}

/// A `WorkItemReference` carrying a `cross_project` hint naming `project` —
/// GitLab is one of the two tracker kinds (alongside GitHub) whose reference
/// syntax can genuinely produce this shape (issue-tracker.md §5 point 1), so
/// — unlike `jira_tests.rs`'s/`azure_devops_tests.rs`'s identically-named
/// helper — this is a *supported* input for this adapter, not merely a
/// defensive-backstop probe.
fn cross_project_reference(key: &str, project: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: Some(CrossProjectHint {
            project: project.to_string(),
        }),
    }
}

/// Minimal GitLab issue REST response body
/// (`GET {base_url}/api/v4/projects/{id}/issues/{issue_iid}`) with `state`
/// parameterised — the one field this adapter's tests actually vary.
fn issue_json(state: &str) -> serde_json::Value {
    json!({
        "iid": 42,
        "state": state,
        "title": "irrelevant to this adapter's own tests",
    })
}

/// Shared project-scoping identifier most tests use unless a test
/// specifically needs to vary it — matches the task brief's own
/// `"group/project"` example shape.
const PROJECT_PATH: &str = "group/project";

/// Replicates the `%2F`-encoding [`crate::http::build_url_with_path_segments`]
/// is required to apply when `project_path` is pushed as a single path
/// segment (confirmed empirically before this test file was written — see
/// `gitlab.rs`'s module doc comment) — used here only to build the expected
/// request path literal for mock registration/assertion, never as a
/// production code path of its own.
fn encode_project_path(project_path: &str) -> String {
    project_path.replace('/', "%2F")
}

/// The issue path segment for `project_path`/`key` — shared so a path
/// literal is not repeated at every call site. Already `%2F`-encodes
/// `project_path`'s internal `/` characters, matching the exact literal a
/// correct implementation must send.
fn issue_path(project_path: &str, key: &str) -> String {
    format!(
        "/api/v4/projects/{}/issues/{}",
        encode_project_path(project_path),
        key
    )
}

/// Mounts the single issue-lookup mock for the common happy-path shape:
/// `project_path`'s issue `key` resolves to `state`. Registering the mock at
/// the exact `%2F`-encoded literal (rather than a looser catch-all matcher)
/// means an implementation that fails to encode the project path correctly
/// produces *no* matching mock — `wiremock`'s unmatched-request default
/// (`404`) then surfaces as `Ok(WorkItemResolution::NotFound)`, which fails
/// every happy-path assertion in this file outright, and the `.expect(1)`
/// mock-count check below fails independently at `server.verify()` — so a
/// `%2F`-encoding regression cannot silently pass any test that uses this
/// helper, even without the dedicated encoding-inspection test further down.
async fn mount_happy_path(server: &MockServer, project_path: &str, key: &str, state: &str) {
    Mock::given(method("GET"))
        .and(path(issue_path(project_path, key)))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(state)))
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
/// `jira_tests.rs`'s/`azure_devops_tests.rs`'s/`github_tests.rs`'s own
/// pattern.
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
    format!("GITLAB_TEST_TOKEN_{suffix}")
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — map_issue_state, both directions
// ---------------------------------------------------------------------------

#[test]
fn test_map_issue_state_opened_maps_to_open() {
    assert_eq!(map_issue_state("opened"), Some(WorkItemState::Open));
}

#[test]
fn test_map_issue_state_closed_maps_to_closed() {
    assert_eq!(map_issue_state("closed"), Some(WorkItemState::Closed));
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — kind()
// ---------------------------------------------------------------------------

#[test]
fn test_kind_returns_gitlab_tracker_kind() {
    let provider = adapter(
        "http://unused.invalid",
        PROJECT_PATH,
        "GITLAB_TEST_TOKEN_UNUSED_KIND",
    );

    assert_eq!(provider.kind(), TrackerKind::GitLab);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — resolve() end-to-end, both states
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_opened_issue_returns_found_open() {
    let server = MockServer::start().await;
    mount_happy_path(&server, PROJECT_PATH, "42", "opened").await;
    let env_var = test_token_env_var("OPENED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_closed_issue_returns_found_closed() {
    let server = MockServer::start().await;
    mount_happy_path(&server, PROJECT_PATH, "42", "closed").await;
    let env_var = test_token_env_var("CLOSED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

    assert_found(result, WorkItemState::Closed);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: map_issue_state — adversarial / boundary
// ---------------------------------------------------------------------------

#[test]
fn test_map_issue_state_unknown_state_returns_none() {
    assert_eq!(map_issue_state("someFutureState"), None);
}

#[test]
fn test_map_issue_state_empty_string_returns_none() {
    assert_eq!(map_issue_state(""), None);
}

#[test]
fn test_map_issue_state_is_case_sensitive() {
    // GitLab's own state strings are exactly "opened"/"closed"
    // (issue-tracker.md §4) — a capitalised variant is not one of the two
    // table entries and must not coincidentally match.
    assert_eq!(map_issue_state("Opened"), None);
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — NotFound (two distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_non_existent_issue_on_configured_project_returns_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path(PROJECT_PATH, "999")))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("NOT_FOUND");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("999")).await;

    assert_not_found(result);
    server.verify().await;
}

/// GitLab-specific — in deliberate contrast to `jira_tests.rs`'s/
/// `azure_devops_tests.rs`'s identically-themed test, which asserts
/// `.expect(0)` (the adapter never even attempts the network call for a
/// `cross_project: Some(_)` reference, since Jira/Azure DevOps have no
/// cross-project concept at all). GitLab's adapter has genuine cross-project
/// support (issue-tracker.md §5 point 1): an inaccessible or non-existent
/// cross-project target must still reach the network — the resulting 404 is
/// then mapped to `NotFound` the same way a same-project 404 is. `.expect(1)`
/// here proves the lookup was actually attempted, not defensively skipped.
#[tokio::test]
async fn test_resolve_inaccessible_cross_project_target_returns_not_found_after_attempting_lookup()
{
    let server = MockServer::start().await;
    let cross_project = "no-access-group/no-access-project";
    Mock::given(method("GET"))
        .and(path(issue_path(cross_project, "7")))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("CROSS_PROJECT_INACCESSIBLE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider
        .resolve(&cross_project_reference("7", cross_project))
        .await;

    assert_not_found(result);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — cross-project routing precedence (mirrors
// github_tests.rs's test_resolve_cross_project_reference_wins_over_github_repository_override)
// ---------------------------------------------------------------------------

/// issue-tracker.md §5 point 2's routing rule, as this adapter implements
/// it: an explicit `cross_project` hint always wins over the adapter's own
/// configured `project_path` — mirrors
/// `crate::github::GitHubAdapter::resolve`'s precedence rule exactly (see
/// `github_tests.rs`'s `test_resolve_cross_project_reference_wins_over_github_repository_override`).
/// The configured-project mock below must receive zero requests once an
/// explicit cross-project reference is present.
#[tokio::test]
async fn test_resolve_cross_project_hint_wins_over_configured_project_path() {
    let server = MockServer::start().await;
    let hinted_project = "other-group/other-project";
    // The adapter's own configured project must never be hit once an
    // explicit cross-project reference is present.
    Mock::given(method("GET"))
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json("closed")))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(issue_path(hinted_project, "42")))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json("opened")))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("CROSS_PROJECT_WINS");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider
        .resolve(&cross_project_reference("42", hinted_project))
        .await;

    assert_found(result, WorkItemState::Open);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — RequestFailed (many distinct triggers)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_transient_5xx_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("TRANSIENT");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_unrecognised_issue_state_returns_request_failed() {
    let server = MockServer::start().await;
    // The response parses successfully, but its `state` is not one of the
    // two table entries this adapter knows how to map — a data-integrity
    // failure, not a mapping this adapter can resolve.
    mount_happy_path(&server, PROJECT_PATH, "42", "someFutureState").await;
    let env_var = test_token_env_var("UNRECOGNISED_STATE");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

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
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json("opened")))
        .expect(0)
        .mount(&target)
        .await;

    let origin = MockServer::start().await;
    let redirect_location = format!("{}/final", target.uri());
    Mock::given(method("GET"))
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", redirect_location.as_str()),
        )
        .expect(1)
        .mount(&origin)
        .await;

    let env_var = test_token_env_var("REDIRECT_NEVER_FOLLOWED");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&origin.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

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
    // `GitLabAdapter::new` (the real, only-production constructor) is used
    // directly here — proving `build_hardened_client`'s post-DNS-resolution
    // IP blocking (issue-tracker.md §6 point 3) is wired all the way through
    // this adapter's actual resolve() path, mirroring
    // `jira_tests.rs`'s/`azure_devops_tests.rs`'s equivalent test exactly.
    // "localhost" resolves to a loopback address via the real system
    // resolver, which HardenedResolver blocks *before* any TCP connect is
    // attempted — no live server is needed at that target.
    let env_var = test_token_env_var("LOOPBACK_BLOCK");
    std::env::set_var(&env_var, "token-value");
    let profile = TrackerProfile::GitLab {
        base_url: "https://localhost:9999".to_string(),
        auth_token_env: env_var,
    };
    let provider = GitLabAdapter::new(&profile, PROJECT_PATH)
        .expect("a valid https:// GitLab profile must construct successfully");

    let result = with_test_bound(provider.resolve(&reference("42")), Duration::from_secs(5)).await;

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
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(issue_json("opened")),
        )
        .mount(&server)
        .await;
    let env_var = test_token_env_var("TIMEOUT");
    std::env::set_var(&env_var, "token-value");
    let client = build_client_with_hardening(None, false, Duration::from_millis(100))
        .expect("a short-timeout test client must build");
    let provider = GitLabAdapter::with_client(client, server.uri(), PROJECT_PATH, &env_var);

    let started = Instant::now();
    let result = with_test_bound(provider.resolve(&reference("42")), Duration::from_secs(5)).await;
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
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(oversized_body))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("RESPONSE_CAP");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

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
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_401");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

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
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("AUTH_403");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::AuthenticationFailed(_))),
        "got {result:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: resolve() — token handling (never consulted until needed, never
// leaked, sent exactly as `PRIVATE-TOKEN: {token}` — NOT `Authorization:
// Bearer`/`Basic`)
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
    let env_var = "GITLAB_TEST_TOKEN_DELIBERATELY_NEVER_SET_FOR_MISSING_VAR_TEST";
    std::env::remove_var(env_var);
    let provider = adapter(&server.uri(), PROJECT_PATH, env_var);

    let result = provider.resolve(&reference("42")).await;

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "a missing auth_token_env variable is a configuration problem, not a transient one; got \
         {result:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_sends_private_token_header_with_exact_token_value() {
    // This is GitLab's documented, standard PAT header — distinct from both
    // the azure_devops adapter's Basic auth and the jira adapter's bound
    // Bearer-auth decision. A naive implementation that copies either of
    // those auth styles fails this test.
    let server = MockServer::start().await;
    mount_happy_path(&server, PROJECT_PATH, "42", "opened").await;
    let token = "fake-test-gitlab-pat-not-a-real-secret";
    let env_var = test_token_env_var("PRIVATE_TOKEN_HEADER");
    std::env::set_var(&env_var, token);
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;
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
        .find(|request| request.url.path() == issue_path(PROJECT_PATH, "42"))
        .expect("the issue request must have been recorded");

    let private_token_header = issue_request
        .headers
        .get("private-token")
        .expect("a PRIVATE-TOKEN header must be present")
        .to_str()
        .expect("the PRIVATE-TOKEN header value must be valid UTF-8");
    assert_eq!(
        private_token_header, token,
        "expected the raw token sent verbatim as the PRIVATE-TOKEN header value, with no \
         \"Bearer \"/\"Basic \" prefix"
    );
    assert!(
        issue_request.headers.get("authorization").is_none(),
        "the gitlab adapter must not also send an Authorization header"
    );
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_error_message_never_contains_the_raw_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(issue_path(PROJECT_PATH, "42")))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .expect(1)
        .mount(&server)
        .await;
    let token = "super-secret-gitlab-token-must-never-leak";
    let env_var = test_token_env_var("NO_LEAK");
    std::env::set_var(&env_var, token);
    let provider = adapter(&server.uri(), PROJECT_PATH, &env_var);

    let result = provider.resolve(&reference("42")).await;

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
// Tier 2: resolve() — %2F-encoding of the project path (explicit byte-level
// verification, beyond the implicit proof every happy-path test above
// already provides via mount_happy_path's exact-literal mock registration)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_percent_encodes_every_slash_in_a_multi_segment_project_path() {
    // Three segments (two internal slashes) — proves every slash is encoded,
    // not just a single occurrence a lazier implementation might special-
    // case.
    let server = MockServer::start().await;
    let project_path = "group/subgroup/project";
    // A broad catch-all matcher (rather than an exact `path()` literal) is
    // used for mounting here specifically so this test's own assertion is
    // the thing proving the encoding is correct — not an incidental
    // byproduct of the mock matching successfully, which is already covered
    // by `mount_happy_path`'s doc comment reasoning elsewhere in this file.
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v4/projects/.*/issues/42$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json("opened")))
        .expect(1)
        .mount(&server)
        .await;
    let env_var = test_token_env_var("PERCENT_ENCODING");
    std::env::set_var(&env_var, "token-value");
    let provider = adapter(&server.uri(), project_path, &env_var);

    let result = provider.resolve(&reference("42")).await;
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
        .find(|request| request.url.path().contains("/issues/42"))
        .expect("the issue request must have been recorded");

    let full_path = issue_request.url.path();
    let prefix = "/api/v4/projects/";
    let suffix = "/issues/42";
    assert!(
        full_path.starts_with(prefix) && full_path.ends_with(suffix),
        "unexpected request path shape: {full_path:?}"
    );
    let project_segment = &full_path[prefix.len()..full_path.len() - suffix.len()];
    assert_eq!(
        project_segment,
        encode_project_path(project_path),
        "the project path must appear as a single path segment with every internal '/' \
         percent-encoded as %2F — GitLab's :id parameter requires exactly this encoding; got \
         raw request path {full_path:?}"
    );
    assert!(
        !project_segment.contains('/'),
        "a literal, un-encoded '/' must never appear within the project-path segment itself; \
         got {project_segment:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: GitLabAdapter::new — construction-time checks
// ---------------------------------------------------------------------------

#[test]
fn test_new_rejects_a_non_gitlab_profile_variant() {
    let profile = TrackerProfile::Jira {
        base_url: "https://issues.example.com".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    };

    let result = GitLabAdapter::new(&profile, PROJECT_PATH);

    assert!(matches!(
        result,
        Err(IssueTrackerError::InvalidConfiguration(_))
    ));
}

#[test]
fn test_new_rejects_a_non_https_base_url_profile() {
    let profile = TrackerProfile::GitLab {
        base_url: "http://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };

    let result = GitLabAdapter::new(&profile, PROJECT_PATH);

    assert!(
        matches!(result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "GitLabAdapter::new must actually call build_hardened_client, which rejects a \
         non-https:// base_url; got {result:?}"
    );
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// Totality: `map_issue_state` must never panic for any input string — a
    /// lazy implementation that indexes into a fixed-size table or otherwise
    /// assumes a restricted input domain would fail this for some generated
    /// value.
    #[test]
    fn test_property_map_issue_state_never_panics_for_arbitrary_input(state in ".*") {
        let _ = map_issue_state(&state);
    }

    /// Any state string that is not exactly one of the two table entries
    /// (issue-tracker.md §4's GitLab row) must map to `None` — guards
    /// against a mapping that is too permissive (e.g. a substring/prefix
    /// match, or a case-insensitive comparison that was not supposed to be
    /// there).
    #[test]
    fn test_property_unknown_state_strings_always_map_to_none(
        state in ".*".prop_filter(
            "excludes the two known §4 state strings",
            |s| !matches!(s.as_str(), "opened" | "closed"),
        ),
    ) {
        prop_assert_eq!(map_issue_state(&state), None);
    }
}
