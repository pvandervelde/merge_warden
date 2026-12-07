use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use chrono::Utc;
use github_bot_sdk::{
    auth::{
        AuthenticationProvider, GitHubAppId, Installation, InstallationId, InstallationPermissions,
        InstallationToken, JsonWebToken,
    },
    client::{ClientConfig, GitHubClient, OwnerType, Repository, RepositoryOwner},
    error::AuthError,
    events::{EventEnvelope, EventPayload},
    webhook::WebhookHandler,
};
use merge_warden_core::config::{ApplicationDefaults, RepositoryScope};
use serde_json::json;
use tower::ServiceExt as _;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::{AppState, MergeWardenWebhookHandler};
use crate::test_support::{github_client_for, test_app_state, TestAppStateOptions};

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

fn make_test_handler() -> MergeWardenWebhookHandler {
    let github_client = github_client_for("https://api.github.com");
    MergeWardenWebhookHandler::new(github_client, ApplicationDefaults::default())
}

fn make_status_envelope(context: &str) -> EventEnvelope {
    let repo = Repository {
        id: 1,
        name: "test-repo".to_string(),
        full_name: "owner/test-repo".to_string(),
        owner: RepositoryOwner {
            login: "owner".to_string(),
            id: 1,
            avatar_url: "https://example.com/avatar.png".to_string(),
            owner_type: OwnerType::User,
        },
        private: false,
        description: None,
        default_branch: "main".to_string(),
        html_url: "https://github.com/owner/test-repo".to_string(),
        clone_url: "https://github.com/owner/test-repo.git".to_string(),
        ssh_url: "git@github.com:owner/test-repo.git".to_string(),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    EventEnvelope::new(
        "status".to_string(),
        repo,
        EventPayload::new(json!({
            "context": context,
            "sha": "deadbeef",
            "state": "pending",
            "installation": { "id": 99 }
        })),
    )
}

// ---------------------------------------------------------------------------
// Test helpers — FR-009: Repository Scope Filtering
//
// See docs/spec/architecture/event-processing.md#repository-scope-filtering
// ---------------------------------------------------------------------------

/// Builds a handler whose `ApplicationDefaults.repository_scope` is set to
/// `scope`. All other policy defaults are left at their compiled-in values.
fn make_test_handler_with_scope(scope: Option<RepositoryScope>) -> MergeWardenWebhookHandler {
    let github_client = github_client_for("https://api.github.com");
    let policies = ApplicationDefaults {
        repository_scope: scope,
        ..ApplicationDefaults::default()
    };
    MergeWardenWebhookHandler::new(github_client, policies)
}

fn make_repository(name: &str) -> Repository {
    Repository {
        id: 1,
        name: name.to_string(),
        full_name: format!("owner/{name}"),
        owner: RepositoryOwner {
            login: "owner".to_string(),
            id: 1,
            avatar_url: "https://example.com/avatar.png".to_string(),
            owner_type: OwnerType::User,
        },
        private: false,
        description: None,
        default_branch: "main".to_string(),
        html_url: format!("https://github.com/owner/{name}"),
        clone_url: format!("https://github.com/owner/{name}.git"),
        ssh_url: format!("git@github.com:owner/{name}.git"),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    }
}

/// Builds a `pull_request` envelope with action `"opened"` for `repo_name`.
///
/// `installation_id` deliberately controls whether `installation.id` is
/// present in the raw payload. Omitting it (`None`) lets a test reach
/// `handle_pull_request`'s "missing installation ID" `ProcessingError` branch
/// — a purely offline, payload-parsing-only failure that occurs *before* any
/// GitHub API call. This is used as a fast, deterministic, network-free
/// discriminator: if the repository-scope gate incorrectly lets an
/// out-of-scope repository through, the test fails immediately with this
/// diagnostic error instead of hanging on a live network call to
/// `https://api.github.com`.
fn make_pull_request_envelope(
    repo_name: &str,
    pr_number: u32,
    installation_id: Option<u64>,
) -> EventEnvelope {
    let repo = make_repository(repo_name);
    let mut payload = json!({
        "action": "opened",
        "pull_request": { "number": pr_number },
        // Real GitHub webhook bodies always carry a top-level "repository"
        // object; the repository-scope gate reads its "name" field from
        // here (the raw JSON), not from the structured `repo` argument
        // above, per docs/spec/architecture/event-processing.md.
        "repository": { "name": repo_name },
    });
    if let Some(id) = installation_id {
        payload["installation"] = json!({ "id": id });
    }
    EventEnvelope::new("pull_request".to_string(), repo, EventPayload::new(payload))
}

/// Builds a `status` envelope for `repo_name` with the given `context`.
///
/// `installation_id` controls whether `installation.id` is present in the
/// raw payload, for the same offline-discriminator reasons documented on
/// [`make_pull_request_envelope`].
fn make_status_envelope_with_scope_fixtures(
    repo_name: &str,
    context: &str,
    installation_id: Option<u64>,
) -> EventEnvelope {
    let repo = make_repository(repo_name);
    let mut payload = json!({
        "context": context,
        "sha": "deadbeef",
        "state": "pending",
        // See the equivalent comment in `make_pull_request_envelope` — the
        // repository-scope gate reads "repository.name" from the raw JSON
        // payload, which real GitHub webhook bodies always include.
        "repository": { "name": repo_name },
    });
    if let Some(id) = installation_id {
        payload["installation"] = json!({ "id": id });
    }
    EventEnvelope::new("status".to_string(), repo, EventPayload::new(payload))
}

/// Builds an envelope whose *structured* `repository.name` field is a
/// well-formed, unrelated placeholder value, while the *raw* JSON payload's
/// `repository` object is set to `raw_repository` (used to simulate a
/// missing/malformed `repository.name` in the actual webhook payload).
///
/// Per docs/spec/architecture/event-processing.md ("Repository Scope
/// Filtering"), the scope-check gate must extract `repo_name` from
/// `envelope.payload.raw()["repository"]["name"]` — NOT from the structured
/// `envelope.repository.name` field the rest of this file uses for logging.
/// The placeholder structured name below is a normal, well-formed repo name
/// that would NOT be flagged as malformed on its own; this pins down that the
/// implementation reads the raw JSON, not the structured field (an
/// implementation that reads the structured field instead would incorrectly
/// treat these payloads as well-formed and in-scope).
fn make_envelope_with_raw_repository_name(
    event_type: &str,
    raw_repository: serde_json::Value,
    mut payload_fields: serde_json::Value,
) -> EventEnvelope {
    let repo = make_repository("structured-field-placeholder-should-be-ignored");
    payload_fields["repository"] = raw_repository;
    EventEnvelope::new(
        event_type.to_string(),
        repo,
        EventPayload::new(payload_fields),
    )
}

/// Asserts that `result` is an `Err` whose message contains `needle`. Used to
/// confirm that `handle_event` proceeded past the repository-scope gate into
/// real dispatch logic (proving the gate did NOT filter the event), without
/// needing to downcast the boxed `dyn Error`.
fn assert_err_contains(
    result: &Result<(), Box<dyn std::error::Error + Send + Sync>>,
    needle: &str,
) {
    match result {
        Err(e) => assert!(
            e.to_string().contains(needle),
            "expected error containing '{needle}', got: {e}"
        ),
        Ok(()) => panic!("expected an Err containing '{needle}', got Ok(())"),
    }
}

// ---------------------------------------------------------------------------
// Router wiring: /health and /metrics route registration
//
// See metrics.rs / health.rs for the handler-level behavioural contracts —
// these tests only assert what routes exist on the router, independent of
// what the handlers themselves return.
// ---------------------------------------------------------------------------

fn make_test_app_state(prometheus_enabled: bool) -> std::sync::Arc<AppState> {
    test_app_state(TestAppStateOptions {
        prometheus_enabled,
        ..Default::default()
    })
}

async fn get(router: axum::Router, path: &str) -> StatusCode {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = router.oneshot(request).await.unwrap();
    response.status()
}

#[tokio::test]
async fn build_router_registers_health_route() {
    let state = make_test_app_state(false);
    let router = super::build_router(state);

    let status = get(router, "/health").await;

    assert_ne!(
        status,
        StatusCode::NOT_FOUND,
        "GET /health must be routed in webhook mode"
    );
}

#[tokio::test]
async fn build_queue_router_registers_health_route() {
    let state = make_test_app_state(false);
    let router = super::build_queue_router(state);

    let status = get(router, "/health").await;

    assert_ne!(
        status,
        StatusCode::NOT_FOUND,
        "GET /health must be routed in queue mode"
    );
}

#[tokio::test]
async fn build_router_does_not_register_metrics_route_by_default() {
    let state = make_test_app_state(false);
    let router = super::build_router(state);

    let status = get(router, "/metrics").await;

    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "GET /metrics must 404 when MERGE_WARDEN_METRICS_ENDPOINT is unset/disabled"
    );
}

#[tokio::test]
async fn build_router_registers_metrics_route_when_prometheus_enabled() {
    let state = make_test_app_state(true);
    let router = super::build_router(state);

    let status = get(router, "/metrics").await;

    assert_ne!(
        status,
        StatusCode::NOT_FOUND,
        "GET /metrics must be routed when metrics_config.prometheus_enabled is true"
    );
}

#[tokio::test]
async fn build_queue_router_does_not_register_metrics_route_by_default() {
    let state = make_test_app_state(false);
    let router = super::build_queue_router(state);

    let status = get(router, "/metrics").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn build_queue_router_registers_metrics_route_when_prometheus_enabled() {
    let state = make_test_app_state(true);
    let router = super::build_queue_router(state);

    let status = get(router, "/metrics").await;

    assert_ne!(
        status,
        StatusCode::NOT_FOUND,
        "GET /metrics must be routed in queue mode when prometheus_enabled is true"
    );
}

#[tokio::test]
async fn build_router_never_registers_metrics_route_at_root_path_probe() {
    // Adversarial: proves the 404 in the "disabled" test above is really
    // about /metrics specifically, not a router-wide misconfiguration that
    // 404s everything (which would make the disabled-case test vacuous).
    let state = make_test_app_state(false);
    let router = super::build_router(state);

    let status = get(router, "/health").await;

    assert_ne!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// handle_status_event
// ---------------------------------------------------------------------------

/// A status event whose context is NOT `renovate/stability-days` must be
/// silently ignored — no API calls, no errors.
#[tokio::test]
async fn handle_status_event_ignores_non_renovate_context() {
    let handler = make_test_handler();
    let envelope = make_status_envelope("ci/build");

    let result = handler.handle_status_event(&envelope).await;

    assert!(
        result.is_ok(),
        "non-renovate status event should be ignored: {:?}",
        result
    );
}

// ---------------------------------------------------------------------------
// handle_event routing
// ---------------------------------------------------------------------------

/// A `status` event must be dispatched to `handle_status_event`.
/// Using a non-renovate context means no GitHub API calls are made, so the
/// handler returns Ok(()) without a live network connection.
#[tokio::test]
async fn handle_event_routes_status_events() {
    let handler = make_test_handler();
    let envelope = make_status_envelope("ci/build");

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "status event should be routed and return Ok(()): {:?}",
        result
    );
}

// ---------------------------------------------------------------------------
// FR-009: Repository Scope Filtering — handle_event gate
//
// See docs/spec/architecture/event-processing.md#repository-scope-filtering
// See docs/spec/requirements/functional-requirements.md#fr-009-repository-scope-filtering
//
// All fixtures below deliberately omit `installation.id` from the payload.
// This makes every test fully offline and fast-failing: if the scope gate
// incorrectly filters (or incorrectly lets through) an event, the test fails
// immediately with a `ProcessingError` diagnostic instead of hanging or
// erroring on a live network call to `https://api.github.com`.
// ---------------------------------------------------------------------------

// --- Tier 1: specification tests — basic gate behaviour ---

#[tokio::test]
async fn handle_event_filters_out_of_scope_repository_for_pull_request_event() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_pull_request_envelope("blocked-repo", 1, None);

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "out-of-scope repository must be acknowledged with Ok(()), got: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_processes_in_scope_repository_for_pull_request_event() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_pull_request_envelope("allowed-api", 1, None);

    let result = handler.handle_event(&envelope).await;

    // In-scope events must fall through to the existing dispatch logic. We
    // prove this without a network call: omitting installation.id makes
    // handle_pull_request fail with a specific ProcessingError before any
    // GitHub API call, which only happens if the scope gate let it through.
    assert_err_contains(&result, "Missing installation ID");
}

#[tokio::test]
async fn handle_event_filters_out_of_scope_repository_for_status_event() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_status_envelope_with_scope_fixtures(
        "blocked-repo",
        merge_warden_core::config::RENOVATE_STABILITY_CHECK_CONTEXT,
        None,
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "out-of-scope repository must be acknowledged with Ok(()), got: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_processes_in_scope_repository_for_status_event() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_status_envelope_with_scope_fixtures(
        "allowed-api",
        merge_warden_core::config::RENOVATE_STABILITY_CHECK_CONTEXT,
        None,
    );

    let result = handler.handle_event(&envelope).await;

    assert_err_contains(&result, "Missing installation ID");
}

#[tokio::test]
async fn handle_event_treats_missing_repository_name_as_malformed() {
    // No repository_scope configured at all (None) — fail-closed on an
    // unparseable repository name must still apply. This exercises the
    // raw-parse guard (missing "name" key), not `is_repository_in_scope`
    // returning false — no scope filtering decision is made here.
    let handler = make_test_handler_with_scope(None);
    let raw_repository = json!({ "id": 1, "full_name": "owner/unknown" }); // no "name" key
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "missing repository.name must be treated as out of scope (fail-closed): {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_treats_empty_string_repository_name_as_malformed() {
    let handler = make_test_handler_with_scope(None);
    let raw_repository = json!({ "id": 1, "name": "", "full_name": "owner/" });
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "empty-string repository.name must be treated as malformed (fail-closed): {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_treats_non_string_repository_name_as_malformed() {
    let handler = make_test_handler_with_scope(None);
    let raw_repository = json!({ "id": 1, "name": 12345, "full_name": "owner/12345" });
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "non-string repository.name must be treated as malformed (fail-closed): {:?}",
        result
    );
}

// --- Tier 2: adversarial / boundary tests ---

#[tokio::test]
async fn handle_event_exclude_pattern_overrides_include_end_to_end() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec!["blocked-repo".to_string()],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_pull_request_envelope("blocked-repo", 1, None);

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "exclude_patterns must override a matching include_patterns entry end-to-end: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_case_insensitive_scope_matching_end_to_end() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    // Different case than the configured pattern.
    let envelope = make_pull_request_envelope("Allowed-API", 1, None);

    let result = handler.handle_event(&envelope).await;

    assert_err_contains(&result, "Missing installation ID");
}

#[tokio::test]
async fn handle_event_empty_include_patterns_blocks_all_repositories_end_to_end() {
    let scope = Some(RepositoryScope {
        include_patterns: vec![],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_pull_request_envelope("any-repo-whatsoever", 1, None);

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "an explicitly empty include_patterns list must block every repository: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_out_of_scope_repository_never_reaches_missing_pr_number_check() {
    // Even a payload missing BOTH installation.id and pull_request.number must
    // still be acknowledged silently for an out-of-scope repo — proving the
    // scope gate is evaluated first, before any further payload parsing.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let repo = make_repository("blocked-repo");
    let envelope = EventEnvelope::new(
        "pull_request".to_string(),
        repo,
        EventPayload::new(json!({ "action": "opened" })), // no pull_request.number either
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "out-of-scope repository must short-circuit before pr_number extraction: {:?}",
        result
    );
}

// --- Regression: repository_scope absent (None) leaves existing behaviour unaffected ---

#[tokio::test]
async fn handle_event_pull_request_unaffected_by_absent_repository_scope() {
    let handler = make_test_handler_with_scope(None);
    let envelope = make_pull_request_envelope("any-repo-name", 1, None);

    let result = handler.handle_event(&envelope).await;

    // Same offline discriminator: reaching the "missing installation ID"
    // error proves dispatch proceeded normally, i.e. repository_scope = None
    // introduces no new filtering versus pre-FR-009 behaviour.
    assert_err_contains(&result, "Missing installation ID");
}

#[tokio::test]
async fn handle_event_status_unaffected_by_absent_repository_scope() {
    let handler = make_test_handler_with_scope(None);
    let envelope = make_status_envelope_with_scope_fixtures(
        "any-repo-name",
        merge_warden_core::config::RENOVATE_STABILITY_CHECK_CONTEXT,
        None,
    );

    let result = handler.handle_event(&envelope).await;

    assert_err_contains(&result, "Missing installation ID");
}

#[tokio::test]
async fn handle_event_status_non_renovate_context_unaffected_by_configured_scope() {
    // Regression: an in-scope repo with a non-renovate status context must
    // still be silently ignored by handle_status_event's own logic, exactly
    // as before FR-009 — the scope gate must not change this outcome.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_status_envelope_with_scope_fixtures("any-repo-name", "ci/build", None);

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "non-renovate status context must still be ignored when the repo is in scope: {:?}",
        result
    );
}

// --- Tier 3: integration — consistency between the pure function and the gate ---

/// Cross-checks that `handle_event`'s observable outcome (filtered vs.
/// processed) is consistent with `is_repository_in_scope` for a table of
/// repository names, across both `pull_request` and `status` events. This is
/// the end-to-end analogue of the pure-function unit tests in
/// `crates/core/src/config_tests.rs`, run through the actual gate.
#[tokio::test]
async fn handle_event_outcome_matches_is_repository_in_scope_for_pull_request_events() {
    let scope = RepositoryScope {
        include_patterns: vec!["allowed-*".to_string(), "checkout".to_string()],
        exclude_patterns: vec!["allowed-legacy".to_string()],
    };
    let handler = make_test_handler_with_scope(Some(scope.clone()));

    let cases = [
        "allowed-api",
        "allowed-legacy", // excluded despite matching include
        "checkout",
        "not-covered",
        "Allowed-API", // case-insensitive match
    ];

    for repo_name in cases {
        let expected_in_scope =
            merge_warden_core::config::is_repository_in_scope(&Some(scope.clone()), repo_name);
        let envelope = make_pull_request_envelope(repo_name, 1, None);
        let result = handler.handle_event(&envelope).await;

        if expected_in_scope {
            assert_err_contains(&result, "Missing installation ID");
        } else {
            assert!(
                result.is_ok(),
                "repo '{repo_name}' expected out of scope (Ok(())), got: {:?}",
                result
            );
        }
    }
}

// ---------------------------------------------------------------------------
// QA audit (post-implementation): adversarial input probing
//
// Manual fuzz-substitute probing (cargo-fuzz is not configured in this
// repo). See docs/spec/test-coverage.md for the full audit report.
// ---------------------------------------------------------------------------

// --- Mutation-testing kill tests (cargo-mutants): action/event-type gate ---
//
// `cargo mutants --package merge_warden_server --file crates/server/src/webhook.rs
// -F "handle_pull_request|handle_status_event|build_github_tracker_provider"`
// found a surviving mutant at webhook.rs:215 (`replace == with !=` on
// `envelope.event_type == "pull_request"`, the guard around the
// action-allow-list `match` in `handle_pull_request`). Neither existing test
// exercised an action outside the allow-list, nor a `pull_request_review`
// event (which must always be re-evaluated regardless of its own action
// value per the comment on `handle_pull_request`). The two tests below pin
// down both directions of that condition and killed the mutant.

#[tokio::test]
async fn handle_pull_request_skips_disallowed_action_without_reaching_installation_check() {
    let handler = make_test_handler();
    let repo = make_repository("some-repo");
    // "closed" is not in handle_pull_request's action allow-list — the
    // action filter must apply (event_type == "pull_request") and return
    // Ok(()) before ever looking at `installation.id`, which this payload
    // deliberately omits.
    let envelope = EventEnvelope::new(
        "pull_request".to_string(),
        repo,
        EventPayload::new(json!({
            "action": "closed",
            "pull_request": { "number": 1 },
        })),
    );

    let result = handler.handle_pull_request(&envelope).await;

    assert!(
        result.is_ok(),
        "an action outside the allow-list (e.g. 'closed') must be skipped \
         before any installation-ID lookup, not misrouted into processing: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_pull_request_always_processes_pull_request_review_regardless_of_action() {
    let handler = make_test_handler();
    let repo = make_repository("some-repo");
    // "submitted" is not in the pull_request action allow-list at all, but
    // the allow-list guard must only apply when event_type == "pull_request"
    // — a pull_request_review event is always re-evaluated regardless of its
    // own action. Omitting installation.id makes processing fail with a
    // specific, offline ProcessingError, which only happens if the action
    // filter was correctly bypassed for this event type.
    let envelope = EventEnvelope::new(
        "pull_request_review".to_string(),
        repo,
        EventPayload::new(json!({
            "action": "submitted",
            "pull_request": { "number": 1 },
        })),
    );

    let result = handler.handle_pull_request(&envelope).await;

    match &result {
        Err(e) => assert!(
            e.to_string().contains("Missing installation ID"),
            "expected error containing 'Missing installation ID', got: {e}"
        ),
        Ok(()) => panic!(
            "pull_request_review events must always be processed regardless of \
             action — the action allow-list must not apply to them, but this \
             event was incorrectly skipped"
        ),
    }
}

#[tokio::test]
async fn handle_event_treats_object_repository_name_as_malformed() {
    let handler = make_test_handler_with_scope(None);
    let raw_repository = json!({ "id": 1, "name": { "nested": "value" }, "full_name": "owner/x" });
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "object-valued repository.name must be treated as malformed (fail-closed), not panic: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_treats_array_repository_name_as_malformed() {
    let handler = make_test_handler_with_scope(None);
    let raw_repository = json!({ "id": 1, "name": ["a", "b"], "full_name": "owner/x" });
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "array-valued repository.name must be treated as malformed (fail-closed), not panic: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_treats_null_repository_name_as_malformed() {
    let handler = make_test_handler_with_scope(None);
    let raw_repository = json!({ "id": 1, "name": null, "full_name": "owner/x" });
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "null-valued repository.name must be treated as malformed (fail-closed), not panic: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_treats_entirely_null_repository_object_as_malformed() {
    // Simulates a payload where "repository" itself is `null` rather than an
    // object with a missing/malformed "name" field -- probes that indexing
    // `Value::Null["name"]` (serde_json returns a static Null rather than
    // panicking) is handled safely by the scope gate.
    let handler = make_test_handler_with_scope(None);
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        json!(null),
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "a null 'repository' object must not panic and must be treated as malformed: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_repository_name_containing_embedded_null_byte_does_not_panic() {
    // Embedded NUL bytes are valid inside a JSON string; the scope gate must
    // not panic on them, and the '.*' wildcard translation must treat the
    // NUL byte as an ordinary character for matching purposes.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-*".to_string()],
        exclude_patterns: vec![],
    });
    let handler = make_test_handler_with_scope(scope);
    let raw_repository = json!({ "id": 1, "name": "payments-\u{0000}api", "full_name": "owner/x" });
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        raw_repository,
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    // "payments-\0api" matches "payments-*" (the wildcard's '.*' matches the
    // NUL byte like any other character), so the event is in scope and
    // dispatch proceeds -- reaching the offline "Missing installation ID"
    // discriminator proves no panic occurred and scope matching succeeded.
    assert_err_contains(&result, "Missing installation ID");
}

// ---------------------------------------------------------------------------
// QA audit (post-implementation): mutation-analysis kill test
//
// See docs/spec/test-coverage.md for the full audit report. Confirmed
// empirically: changing the scope-gate's `is_repository_in_scope` call to
// read `envelope.repository.name` (the SDK-populated structured field)
// instead of the raw-JSON-derived `repo_name` leaves the entire pre-existing
// webhook-level scope-gate test suite (22 tests) green, because every other
// fixture in this file sets the structured and raw repository names to the
// same value.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn handle_event_scope_decision_uses_raw_repository_name_not_structured_field() {
    // The envelope's *structured* `Repository.name` is a well-formed but
    // UNRELATED placeholder ("structured-field-placeholder-should-be-ignored",
    // set by `make_envelope_with_raw_repository_name`), while the *raw* JSON
    // payload's "repository.name" is "blocked-repo". The configured scope
    // matches everything EXCEPT "blocked-repo".
    //
    // - Correct implementation (reads raw JSON): repo_name = "blocked-repo",
    //   which matches the exclude pattern -> filtered -> Ok(()).
    // - Structured-field mutant: repo_name = the placeholder string, which
    //   matches "*" and does NOT match the "blocked-repo" exclude pattern ->
    //   treated as in-scope -> dispatch proceeds -> distinguishable error
    //   (no installation.id in the payload) instead of a silent Ok(()).
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec!["blocked-repo".to_string()],
    });
    let handler = make_test_handler_with_scope(scope);
    let envelope = make_envelope_with_raw_repository_name(
        "pull_request",
        json!({ "id": 1, "name": "blocked-repo", "full_name": "owner/blocked-repo" }),
        json!({ "action": "opened", "pull_request": { "number": 1 } }),
    );

    let result = handler.handle_event(&envelope).await;

    assert!(
        result.is_ok(),
        "scope decision must be based on the raw JSON repository name, not the SDK-populated structured field: {:?}",
        result
    );
}

#[tokio::test]
async fn handle_event_outcome_matches_is_repository_in_scope_for_status_events() {
    let scope = RepositoryScope {
        include_patterns: vec!["allowed-*".to_string()],
        exclude_patterns: vec!["allowed-legacy".to_string()],
    };
    let handler = make_test_handler_with_scope(Some(scope.clone()));

    let cases = ["allowed-api", "allowed-legacy", "not-covered"];

    for repo_name in cases {
        let expected_in_scope =
            merge_warden_core::config::is_repository_in_scope(&Some(scope.clone()), repo_name);
        let envelope = make_status_envelope_with_scope_fixtures(
            repo_name,
            merge_warden_core::config::RENOVATE_STABILITY_CHECK_CONTEXT,
            None,
        );
        let result = handler.handle_event(&envelope).await;

        if expected_in_scope {
            assert_err_contains(&result, "Missing installation ID");
        } else {
            assert!(
                result.is_ok(),
                "repo '{repo_name}' expected out of scope (Ok(())), got: {:?}",
                result
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Task 12.0 planning-gap regression: GitHub tracker provider wiring
//
// A post-implementation audit of the pluggable-issue-tracker feature
// (ADR-007 / FR-012 / FR-013) found that `MergeWarden::with_github_tracker_provider`
// (Task 8.0's builder method, which injects a working GitHub
// `IssueTrackerProvider`) is never called anywhere in `crates/server`. This
// means that in a real deployment, `verify_exists = true` with the default
// (zero-config) GitHub tracker — the headline "no additional setup" use
// case FR-012/FR-013 explicitly call out — always fails with
// `IssueTrackerError::InvalidConfiguration("no GitHub tracker provider
// configured")`, regardless of whether the referenced work item actually
// exists and is open.
//
// # Testing-strategy decision
//
// The existing offline test-harness trick used throughout this file
// (omitting `installation.id` to reach a fast, network-free
// "Missing installation ID" discriminator) stops BEFORE the GitHub tracker
// provider is ever consulted, so it cannot distinguish wired from unwired.
// `MergeWarden`'s `github_tracker_provider` field is also private with no
// public accessor. The only way to observe whether
// `.with_github_tracker_provider(...)` was called at this site is to drive
// the whole pipeline end to end and observe its one GitHub-API-visible side
// effect: a wired `GitHubAdapter::resolve()` call issues `GET
// /repos/{owner}/{repo}/issues/{number}` against the *referenced work
// item's* number — deliberately different from the PR's own number so it
// can never be confused with any other call `process_pull_request` makes
// (PR fetch, PR files, comments, labels, check-runs, commit statuses).
//
// A full GitHub-App JWT/installation-token exchange is avoided entirely by
// supplying a custom, in-process `AuthenticationProvider` (`WiremockAuth`)
// that synthesizes a token without any network call — the same technique
// already used by `crates/developer_platforms/src/github_tests.rs`'s
// `MockAuth`. Every other GitHub REST call `process_pull_request` makes is
// mocked permissively (empty lists / no-op 200s) so the pipeline can run to
// completion without erroring out before it ever reaches the work-item
// check.
// ---------------------------------------------------------------------------

/// Minimal `AuthenticationProvider` that synthesizes installation tokens
/// without ever making a network call, so the GitHub App
/// JWT/installation-token exchange never needs to be mocked. Mirrors
/// `crates/developer_platforms/src/github_tests.rs`'s `MockAuth` (not
/// shared across crates — same precedent as other test doubles in this
/// codebase that are deliberately duplicated per test file).
struct WiremockAuth;

#[async_trait]
impl AuthenticationProvider for WiremockAuth {
    async fn app_token(&self) -> Result<JsonWebToken, AuthError> {
        let app_id = GitHubAppId::new(1);
        let expires_at = Utc::now() + chrono::Duration::minutes(10);
        Ok(JsonWebToken::new(
            "test.jwt.token".to_string(),
            app_id,
            expires_at,
        ))
    }

    async fn installation_token(
        &self,
        _installation_id: InstallationId,
    ) -> Result<InstallationToken, AuthError> {
        let id = InstallationId::new(12345);
        let expires_at = Utc::now() + chrono::Duration::hours(1);
        Ok(InstallationToken::new(
            "ghs_test_token".to_string(),
            id,
            expires_at,
            InstallationPermissions::default(),
            vec![],
        ))
    }

    async fn refresh_installation_token(
        &self,
        installation_id: InstallationId,
    ) -> Result<InstallationToken, AuthError> {
        self.installation_token(installation_id).await
    }

    async fn list_installations(&self) -> Result<Vec<Installation>, AuthError> {
        Ok(vec![])
    }

    async fn get_installation_repositories(
        &self,
        _installation_id: InstallationId,
    ) -> Result<Vec<github_bot_sdk::auth::Repository>, AuthError> {
        Ok(vec![])
    }
}

/// Builds a `GitHubClient` whose every REST call targets `server_uri`,
/// authenticated via `WiremockAuth` (no network calls for the token
/// exchange itself).
fn wiremock_github_client(server_uri: &str) -> GitHubClient {
    GitHubClient::builder(WiremockAuth)
        .config(
            ClientConfig::default()
                .with_github_api_url(server_uri.to_string())
                .with_max_retries(0),
        )
        .build()
        .expect("GitHubClient must build against a wiremock server")
}

/// Base64 of:
/// ```toml
/// schemaVersion = 1
///
/// [policies.pullRequests.workItem]
/// required = true
/// verify_exists = true
/// ```
///
/// Sets `enforce_work_item_references = true` and `verify_exists = true`
/// with the tracker left at its zero-config default (`TrackerConfig::GitHub`)
/// — exactly FR-012/FR-013's headline "no additional setup" scenario.
const REPO_CONFIG_VERIFY_EXISTS_TOML_B64: &str =
    "c2NoZW1hVmVyc2lvbiA9IDEKCltwb2xpY2llcy5wdWxsUmVxdWVzdHMud29ya0l0ZW1dCnJlcXVpcmVkID0gdHJ1ZQp2ZXJpZnlfZXhpc3RzID0gdHJ1ZQo=";

/// Mounts every GitHub REST endpoint `process_pull_request` could plausibly
/// call for a minimal, non-draft, non-oversized PR referencing
/// `#<work_item_number>` in its body, EXCEPT the referenced-issue fetch
/// itself (`GET /repos/owner/repo/issues/{work_item_number}`), which is also
/// mounted here but is the one endpoint this test suite's assertions key on.
async fn mount_minimal_process_pull_request_mocks(
    server: &MockServer,
    pr_number: u64,
    work_item_number: u64,
) {
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 1,
            "name": "repo",
            "full_name": "owner/repo",
            "default_branch": "main",
            "private": false,
            "html_url": "https://github.com/owner/repo"
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/contents/.github/merge-warden.toml"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "file",
            "encoding": "base64",
            "name": "merge-warden.toml",
            "path": ".github/merge-warden.toml",
            "content": REPO_CONFIG_VERIFY_EXISTS_TOML_B64,
        })))
        .mount(server)
        .await;

    let pr_json = json!({
        "id": 9000 + pr_number,
        "node_id": "PR_X",
        "number": pr_number,
        "title": "feat: exercise github tracker provider wiring",
        "body": format!("Fixes #{work_item_number}"),
        "state": "open",
        "user": { "login": "alice", "id": 42, "node_id": "U_42", "type": "User" },
        "head": {
            "ref": "feature",
            "sha": "abc123",
            "repo": { "id": 9, "name": "repo", "full_name": "owner/repo" }
        },
        "base": {
            "ref": "main",
            "sha": "def456",
            "repo": { "id": 9, "name": "repo", "full_name": "owner/repo" }
        },
        "draft": false,
        "merged": false,
        "mergeable": null,
        "merge_commit_sha": null,
        "assignees": [],
        "requested_reviewers": [],
        "labels": [],
        "milestone": null,
        "created_at": "2024-01-01T00:00:00Z",
        "updated_at": "2024-01-01T00:00:00Z",
        "closed_at": null,
        "merged_at": null,
        "html_url": "https://github.com/owner/repo/pull/1"
    });

    Mock::given(method("GET"))
        .and(path(format!("/repos/owner/repo/pulls/{pr_number}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(pr_json))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(format!("/repos/owner/repo/pulls/{pr_number}/files")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path("/repos/owner/repo/check-runs"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 1 })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/commits/abc123/statuses"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(format!(
            "/repos/owner/repo/issues/{pr_number}/comments"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path(format!(
            "/repos/owner/repo/issues/{pr_number}/comments"
        )))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": 1,
            "body": "",
            "user": { "id": 1, "login": "bot" }
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/labels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    // THE discriminator: only ever reachable via a wired
    // `GitHubAdapter::resolve()` call. Deliberately a different number from
    // `pr_number` so it can't be confused with any PR-shaped request.
    Mock::given(method("GET"))
        .and(path(format!("/repos/owner/repo/issues/{work_item_number}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 1,
            "node_id": "I_1",
            "number": work_item_number,
            "title": "Test Issue",
            "body": null,
            "state": "open",
            "user": { "id": 1, "login": "user", "node_id": "U_1", "type": "User" },
            "assignees": [],
            "labels": [],
            "milestone": null,
            "comments": 0,
            "created_at": "2024-01-01T00:00:00Z",
            "updated_at": "2024-01-01T00:00:00Z",
            "closed_at": null,
            "html_url": "https://github.com/owner/repo/issues/1"
        })))
        .mount(server)
        .await;
}

/// Counts GET requests `server` received at exactly `expected_path`.
async fn count_get_requests(server: &MockServer, expected_path: &str) -> usize {
    server
        .received_requests()
        .await
        .expect("wiremock server must record received requests")
        .iter()
        .filter(|r| r.method.as_str() == "GET" && r.url.path() == expected_path)
        .count()
}

/// RED (pre-fix): `webhook.rs`'s
/// `MergeWardenWebhookHandler::handle_pull_request` never calls
/// `MergeWarden::with_github_tracker_provider`, so `resolve_tracker_provider`
/// always receives `None` for the default (zero-config) GitHub tracker, and
/// `GitHubAdapter::resolve()` — the only code path that would ever issue
/// `GET /repos/owner/repo/issues/{work_item_number}` — is never reached.
/// This test currently fails (0 requests observed) and must pass (exactly 1)
/// once `handle_pull_request`'s `MergeWarden` construction wires a real
/// `merge_warden_issue_trackers::github::GitHubAdapter` the same way
/// `.with_issue_provider(...)` is already wired.
#[tokio::test]
async fn handle_pull_request_wires_github_tracker_provider_for_default_github_tracker() {
    let server = MockServer::start().await;
    let pr_number: u64 = 100;
    let work_item_number: u64 = 777;
    mount_minimal_process_pull_request_mocks(&server, pr_number, work_item_number).await;

    let github_client = wiremock_github_client(&server.uri());
    let handler = MergeWardenWebhookHandler::new(github_client, ApplicationDefaults::default());
    let envelope = make_pull_request_envelope("repo", pr_number as u32, Some(12345));

    let result = handler.handle_event(&envelope).await;
    assert!(
        result.is_ok(),
        "handle_event should complete without a hard error, got: {:?}",
        result
    );

    let issue_path = format!("/repos/owner/repo/issues/{work_item_number}");
    let issue_fetch_count = count_get_requests(&server, &issue_path).await;

    assert_eq!(
        issue_fetch_count, 1,
        "verify_exists = true with the default GitHub tracker must reach a wired \
         GitHubAdapter::resolve(), which fetches the referenced work item exactly \
         once via GET {issue_path}. crates/server's webhook.rs never calls \
         MergeWarden::with_github_tracker_provider, so resolve_tracker_provider \
         currently returns Err(InvalidConfiguration(\"no GitHub tracker provider \
         configured\")) before any such request is ever made (observed \
         {issue_fetch_count} requests to that endpoint)."
    );
}

/// RED (pre-fix): `webhook.rs`'s
/// `MergeWardenWebhookHandler::handle_status_event` (the renovate-stability
/// loop) constructs a fresh `MergeWarden` per discovered PR and ALSO never
/// calls `MergeWarden::with_github_tracker_provider`. Same discriminator as
/// [`handle_pull_request_wires_github_tracker_provider_for_default_github_tracker`],
/// driven through the `status`-event path instead.
#[tokio::test]
async fn handle_status_event_wires_github_tracker_provider_for_default_github_tracker() {
    let server = MockServer::start().await;
    let pr_number: u64 = 101;
    let work_item_number: u64 = 778;
    mount_minimal_process_pull_request_mocks(&server, pr_number, work_item_number).await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/commits/deadbeef/pulls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "number": pr_number }])))
        .mount(&server)
        .await;

    let github_client = wiremock_github_client(&server.uri());
    let handler = MergeWardenWebhookHandler::new(github_client, ApplicationDefaults::default());
    let envelope = make_status_envelope_with_scope_fixtures(
        "repo",
        merge_warden_core::config::RENOVATE_STABILITY_CHECK_CONTEXT,
        Some(12345),
    );

    let result = handler.handle_event(&envelope).await;
    assert!(
        result.is_ok(),
        "handle_event should complete without a hard error, got: {:?}",
        result
    );

    let issue_path = format!("/repos/owner/repo/issues/{work_item_number}");
    let issue_fetch_count = count_get_requests(&server, &issue_path).await;

    assert_eq!(
        issue_fetch_count, 1,
        "verify_exists = true with the default GitHub tracker must reach a wired \
         GitHubAdapter::resolve() from the renovate-stability status-event path too, \
         which fetches the referenced work item exactly once via GET {issue_path}. \
         crates/server's webhook.rs never calls \
         MergeWarden::with_github_tracker_provider in handle_status_event either, so \
         resolve_tracker_provider currently returns Err(InvalidConfiguration(\"no \
         GitHub tracker provider configured\")) before any such request is ever made \
         (observed {issue_fetch_count} requests to that endpoint)."
    );
}

// ---------------------------------------------------------------------------
// Task 12.4: outermost-entry-point coverage for a NON-default tracker
// ---------------------------------------------------------------------------

/// Base64 of:
/// ```toml
/// schemaVersion = 1
///
/// [policies.pullRequests.workItem]
/// required = true
/// verify_exists = true
/// pattern = '[A-Z]+-\d+'
///
/// [policies.pullRequests.workItem.tracker]
/// kind = "jira"
/// profile = "jira-main"
/// project_key = "PROJ"
/// ```
///
/// Selects a NON-default tracker (`kind = "jira"`, naming the
/// `"jira-main"` operator profile) with `verify_exists = true` — Task
/// 12.4's scenario. `pattern` is deliberately overridden away from the
/// GitHub-shaped built-in default: `validate_tracker_configuration` rejects
/// any non-GitHub tracker left at that default (issue-tracker.md §3.7's
/// tracker/pattern-alignment check). Written as a TOML *literal* string
/// (single quotes) so `\d` needs no doubled-backslash escaping — a TOML
/// *basic* string would otherwise reject `\d` outright as an unrecognised
/// escape sequence, silently falling back to compiled-in defaults via
/// `handle_pull_request`'s "Failed to resolve PR config" warning path
/// instead of ever reaching this test's intended Jira dispatch.
const REPO_CONFIG_NON_DEFAULT_TRACKER_TOML_B64: &str =
    "c2NoZW1hVmVyc2lvbiA9IDEKCltwb2xpY2llcy5wdWxsUmVxdWVzdHMud29ya0l0ZW1dCnJlcXVpcmVkID0gdHJ1ZQp2ZXJpZnlfZXhpc3RzID0gdHJ1ZQpwYXR0ZXJuID0gJ1tBLVpdKy1cZCsnCgpbcG9saWNpZXMucHVsbFJlcXVlc3RzLndvcmtJdGVtLnRyYWNrZXJdCmtpbmQgPSAiamlyYSIKcHJvZmlsZSA9ICJqaXJhLW1haW4iCnByb2plY3Rfa2V5ID0gIlBST0oiCg==";

/// Mounts every GitHub REST endpoint `process_pull_request` could plausibly
/// call for a minimal, non-draft, non-oversized PR whose body references
/// `work_item_key` (a Jira-shaped key, e.g. `"PROJ-123"` — never a bare
/// `#<number>`), configured with
/// [`REPO_CONFIG_NON_DEFAULT_TRACKER_TOML_B64`].
///
/// Deliberately never mounts `GET /repos/owner/repo/issues/*` — a
/// correctly-dispatching `resolve_tracker_provider` must never call it once
/// the repository has selected a non-GitHub tracker.
async fn mount_minimal_process_pull_request_mocks_non_default_tracker(
    server: &MockServer,
    pr_number: u64,
    work_item_key: &str,
) {
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 1,
            "name": "repo",
            "full_name": "owner/repo",
            "default_branch": "main",
            "private": false,
            "html_url": "https://github.com/owner/repo"
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/contents/.github/merge-warden.toml"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "file",
            "encoding": "base64",
            "name": "merge-warden.toml",
            "path": ".github/merge-warden.toml",
            "content": REPO_CONFIG_NON_DEFAULT_TRACKER_TOML_B64,
        })))
        .mount(server)
        .await;

    let pr_json = json!({
        "id": 9000 + pr_number,
        "node_id": "PR_X",
        "number": pr_number,
        "title": "feat: exercise non-default tracker wiring",
        "body": format!("Fixes {work_item_key}"),
        "state": "open",
        "user": { "login": "alice", "id": 42, "node_id": "U_42", "type": "User" },
        "head": {
            "ref": "feature",
            "sha": "abc123",
            "repo": { "id": 9, "name": "repo", "full_name": "owner/repo" }
        },
        "base": {
            "ref": "main",
            "sha": "def456",
            "repo": { "id": 9, "name": "repo", "full_name": "owner/repo" }
        },
        "draft": false,
        "merged": false,
        "mergeable": null,
        "merge_commit_sha": null,
        "assignees": [],
        "requested_reviewers": [],
        "labels": [],
        "milestone": null,
        "created_at": "2024-01-01T00:00:00Z",
        "updated_at": "2024-01-01T00:00:00Z",
        "closed_at": null,
        "merged_at": null,
        "html_url": "https://github.com/owner/repo/pull/1"
    });

    Mock::given(method("GET"))
        .and(path(format!("/repos/owner/repo/pulls/{pr_number}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(pr_json))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(format!("/repos/owner/repo/pulls/{pr_number}/files")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path("/repos/owner/repo/check-runs"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 1 })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/commits/abc123/statuses"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(format!(
            "/repos/owner/repo/issues/{pr_number}/comments"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path(format!(
            "/repos/owner/repo/issues/{pr_number}/comments"
        )))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": 1,
            "body": "",
            "user": { "id": 1, "login": "bot" }
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/labels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;
}

/// Task 12.4 (cross-spec sweep, outermost-entry-point coverage): proves a
/// NON-default tracker (Jira) — configured via the operator's
/// `ApplicationDefaults.tracker_profiles` plus a repository-level
/// `tracker.kind = "jira"` selection — is threaded correctly all the way
/// from `crates/server`'s REAL bootstrap
/// (`MergeWardenWebhookHandler::handle_pull_request`) through
/// `resolve_pull_request_config` →
/// `CurrentPullRequestValidationConfiguration.tracker`/`.tracker_profiles` →
/// `MergeWarden::check_work_item_reference` →
/// `crate::tracker_provider::resolve_tracker_provider` →
/// `merge_warden_issue_trackers::factory::build_non_github_provider` → the
/// REAL, production `JiraAdapter::new`/`resolve` — never a hand-rolled
/// `IssueTrackerProvider` test double, and never silently falling back to
/// the GitHub default tracker.
///
/// # Why this cannot observe a wiremock-recorded, successful Jira response
///
/// `JiraAdapter::new` (the only production constructor reachable outside
/// `#[cfg(test)]`) calls `merge_warden_issue_trackers::http::build_hardened_client`,
/// which both (a) rejects any `base_url` that does not start with
/// `"https://"` at construction time, and (b) additionally sets
/// `reqwest::ClientBuilder::https_only(true)` on the client itself
/// (ADR-007 §6 point 1, defense-in-depth, re-enforced at request time).
/// `wiremock` 0.6.x has no TLS/HTTPS listener support at all, so there is no
/// way to stand up a test double this adapter's hardened client would ever
/// complete a request against while pointed at an `https://` URL — the same
/// constraint `crates/issue_trackers`'s own
/// `test_build_hardened_client_rejects_a_plaintext_request_to_a_live_reachable_server`
/// documents and exploits from the other direction.
///
/// This test instead configures the Jira profile's `base_url` as
/// `https://localhost:<this wiremock server's own port>` — passing every
/// config-time validation (`https://` prefix, matching profile kind,
/// scoping charset, tracker/pattern alignment, and — since the IP-literal-
/// blocking fix added in response to automated PR review of #384 —
/// `TrackerProfile::validate`'s IP-literal check too, because `localhost` is
/// a hostname, not an IP literal) — so the REAL `JiraAdapter` is
/// constructed and its REAL `resolve()` is actually invoked, attempting a
/// genuine DNS resolution and (had resolution not been blocked) TLS
/// handshake against the (plaintext-only) `wiremock` listener. `localhost`
/// resolves (via `HardenedResolver`'s real `tokio::net::lookup_host` call)
/// to a loopback address, which `HardenedResolver` then blocks
/// post-resolution (§6 point 3) — so this request, too, can only ever fail,
/// just one step earlier than a TLS handshake. `JiraAdapter::resolve`
/// surfaces this as `IssueTrackerError::RequestFailed(reqwest's own error
/// text)`, correctly mapped to `WorkItemOutcome::TrackerUnreachable` and
/// rendered as a distinct, maintainer-facing PR comment whose embedded
/// detail text includes the real `reqwest::Error` — which in turn embeds the
/// target URL, so the comment itself proves a genuine attempt was made
/// against *this test's* Jira endpoint (not GitHub's).
///
/// This is the strongest assertion achievable without weakening ADR-007's
/// HTTPS-only production hardening (which a verification task must not do):
/// it proves every hop of the threading pipeline reaches real adapter
/// construction and a real attempted network call, and — the discriminator
/// that matters most for Task 12.4 — that GitHub's own
/// `GET /repos/owner/repo/issues/*` endpoint is never called, proving
/// dispatch left the GitHub path entirely rather than silently defaulting
/// back to it.
#[tokio::test]
async fn handle_pull_request_wires_non_default_tracker_through_real_bootstrap() {
    let server = MockServer::start().await;
    let pr_number: u64 = 102;
    let work_item_key = "PROJ-123";
    mount_minimal_process_pull_request_mocks_non_default_tracker(&server, pr_number, work_item_key)
        .await;

    // A fresh, guaranteed-unique environment variable name so concurrently
    // running tests never observe each other's token, mirroring
    // `crates/issue_trackers`'s own `jira_tests.rs::test_token_env_var`.
    let token_env_var = "MERGE_WARDEN_TEST_JIRA_TOKEN_WEBHOOK_NON_DEFAULT_TRACKER_E2E";
    std::env::set_var(token_env_var, "test-token-value");

    // `server.uri()` is `http://127.0.0.1:PORT`. Swapping only the scheme
    // (keeping the `127.0.0.1` literal) is deliberately NOT done here: since
    // the IP-literal-blocking fix (automated PR review of #384), a
    // `base_url` whose host is the loopback literal `127.0.0.1` is rejected
    // by `TrackerProfile::validate` at config-validation time, before
    // `JiraAdapter::new`/`build_hardened_client` ever attempts a network
    // call — which would make this test fail before reaching the real
    // network-attempt path it exists to exercise. Using the hostname
    // `localhost` instead (same port) is not an IP literal, so it passes
    // that config-time check; `HardenedResolver` then resolves it via a
    // genuine `tokio::net::lookup_host` call (ordinarily to `127.0.0.1`/
    // `::1`) and blocks the result post-resolution instead, preserving a
    // real DNS-resolution-and-network-attempt path (see this test's own doc
    // comment for the full rationale).
    let host_port_literal = server.address();
    let https_base_url = format!("https://localhost:{}", host_port_literal.port());

    let mut tracker_profiles = std::collections::HashMap::new();
    tracker_profiles.insert(
        "jira-main".to_string(),
        merge_warden_issue_trackers::TrackerProfile::Jira {
            base_url: https_base_url.clone(),
            auth_token_env: token_env_var.to_string(),
        },
    );
    let policies = ApplicationDefaults {
        tracker_profiles,
        ..ApplicationDefaults::default()
    };

    let github_client = wiremock_github_client(&server.uri());
    let handler = MergeWardenWebhookHandler::new(github_client, policies);
    let envelope = make_pull_request_envelope("repo", pr_number as u32, Some(12345));

    let result = handler.handle_event(&envelope).await;
    assert!(
        result.is_ok(),
        "handle_event should complete without a hard error even though the \
         downstream tracker call itself fails (an unreachable tracker is a \
         reported check failure, not a handler error); got: {:?}",
        result
    );

    let issue_requests = server
        .received_requests()
        .await
        .expect("wiremock server must record received requests")
        .iter()
        .filter(|r| {
            // The one and only path `GitHubAdapter::resolve()` ever issues
            // is a BARE `/repos/owner/repo/issues/{number}` work-item
            // fetch, with GET and nothing after the numeric suffix.
            // `/repos/owner/repo/issues/{pr_number}/comments` and
            // `/repos/owner/repo/issues/{pr_number}/labels` share the same
            // prefix but are unrelated, always-mounted PR-comment/label
            // endpoints that must not be miscounted here.
            let p = r.url.path();
            match p.strip_prefix("/repos/owner/repo/issues/") {
                Some(suffix) => r.method.as_str() == "GET" && suffix.parse::<u64>().is_ok(),
                None => false,
            }
        })
        .count();
    assert_eq!(
        issue_requests, 0,
        "a repository configured with a non-default (Jira) tracker must never reach \
         GitHub's own issues endpoint — observed {issue_requests} request(s) to \
         /repos/owner/repo/issues/*, which would mean resolve_tracker_provider fell \
         back to (or was never routed away from) the GitHub default tracker instead \
         of honouring the repository's configured tracker.kind = \"jira\""
    );

    let comment_requests = server
        .received_requests()
        .await
        .expect("wiremock server must record received requests")
        .into_iter()
        .filter(|r| {
            r.method.as_str() == "POST"
                && r.url.path() == format!("/repos/owner/repo/issues/{pr_number}/comments")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        comment_requests.len(),
        1,
        "the work-item-verification failure must be reported via exactly one posted \
         PR comment"
    );
    let comment_body = comment_requests[0]
        .body_json::<serde_json::Value>()
        .expect("posted comment body must be valid JSON");
    let comment_text = comment_body["body"]
        .as_str()
        .expect("posted comment JSON must carry a string \"body\" field")
        .to_string();

    assert!(
        comment_text.contains("could not be reached"),
        "a Jira connection that can never complete (HTTPS-only enforcement against a \
         plaintext double) must be reported as WorkItemOutcome::TrackerUnreachable's \
         dedicated comment text; got comment body: {comment_text:?}"
    );
    assert!(
        !comment_text.contains("is not a valid issue number"),
        "this exact phrase is GitHubAdapter::resolve()'s own distinct, non-network \
         fast-fail message for a non-numeric reference key — seeing it here would mean \
         the GitHub tracker was used instead of the configured Jira tracker; got \
         comment body: {comment_text:?}"
    );
    let host_port = https_base_url
        .strip_prefix("https://")
        .expect("https_base_url must start with https://");
    assert!(
        comment_text.contains(host_port),
        "the reported failure detail should embed the real target URL reqwest attempted \
         to reach ({host_port}), proving a genuine network attempt was made against \
         *this test's* configured Jira endpoint rather than a stubbed-out or GitHub \
         fallback path; got comment body: {comment_text:?}"
    );
}
