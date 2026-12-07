//! Contract tests for the `github` adapter (Task 7.0 of the issue-tracker
//! abstraction, ADR-007 / issue-tracker.md §1/§4/§5/§9.1).
//!
//! # Intent
//!
//! - Tier 1 (specification): `kind()`, the state-mapping table (§4's GitHub
//!   row — `"open"`/`"closed"`, both directions), `GitHubRepository`
//!   routing (§5 point 5, "no profile"), `parse_cross_project_reference`'s
//!   basic recognition of the `owner/repo#N` shape, and the 7.6 selection
//!   path's "does it select at all" question.
//! - Tier 2 (adversarial/boundary): every `ApiError`-producing HTTP status
//!   this adapter must distinguish (404 → `NotFound`, 401/403 →
//!   `AuthenticationFailed`, 500/422 → `RequestFailed`, each with at least
//!   two distinct status-code inputs where the mapping collapses several
//!   SDK variants onto one `IssueTrackerError` variant); cross-project
//!   routing and its precedence over a configured `GitHubRepository`
//!   override (§5 point 5's last sentence); an inaccessible cross-project
//!   target resolving to `Ok(NotFound)` rather than `Err`; defensive
//!   handling of a malformed `cross_project` hint and of a non-numeric/empty
//!   GitHub key (both documented as this adapter's own design decisions —
//!   the interface spec does not dictate a specific outcome for either);
//!   numeric-key boundaries (`"1"`, `u64::MAX`); the 7.6 selection path's
//!   deeper "does it select the *correct* repository" question (closing the
//!   gap a `Some(wrong_adapter)` stub could otherwise slip through); and an
//!   empirical, non-mocked proof that `reqwest`'s own default redirect
//!   policy strips the `Authorization` header on a cross-origin redirect
//!   but preserves it on a same-origin one (the mitigation this adapter
//!   actually relies on in place of the `redirect::Policy::none()` the
//!   other adapters get via `crate::http` — see the "Known SDK limitation"
//!   section of `github.rs`'s module doc comment).
//! - Tier 3 (property): `parse_cross_project_reference` round-trips for any
//!   string built from its exact permitted charset, never produces `Some`
//!   without the `#N` suffix, never panics on arbitrary input, and never
//!   produces `Some` when a disallowed character is injected into the
//!   owner segment.
//!
//! Every test below drives the adapter through its public
//! [`IssueTrackerProvider`] API (or the free functions `github.rs` exports)
//! against a real `wiremock::MockServer` — never by reaching into
//! `GitHubAdapter`'s private fields. Every test that depends on the HTTP
//! layer actually being exercised (as opposed to merely producing a
//! coincidentally-matching `Result`) registers its `Mock`s with an explicit
//! `.expect(n)` call-count assertion and calls `server.verify().await` at
//! the end — this is the mechanism that keeps a hardcoded
//! `Ok(WorkItemResolution::NotFound)` stub (which the RED skeleton in
//! `github.rs` literally is) from coincidentally satisfying a
//! "non-existent issue → `NotFound`"-shaped assertion without ever having
//! called `self.client`.

use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use github_bot_sdk::{
    auth::{
        AuthenticationProvider, GitHubAppId, Installation, InstallationId, InstallationPermissions,
        InstallationToken, JsonWebToken,
    },
    client::{ClientConfig, GitHubClient},
    error::AuthError,
};
use proptest::prelude::*;
use serde_json::json;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::WorkItemState;

// ---------------------------------------------------------------------------
// Shared test infrastructure
// ---------------------------------------------------------------------------

/// Minimal `AuthenticationProvider` test double — mirrors
/// `crates/developer_platforms/src/github_tests.rs`'s `MockAuth` exactly
/// (same shape, same canned values), reimplemented locally rather than
/// imported across the crate boundary per this task's own constraint.
#[derive(Clone)]
struct MockAuth {
    /// The installation token every call to `installation_token`/
    /// `refresh_installation_token` returns.
    token: String,
}

impl MockAuth {
    /// Builds a `MockAuth` that always hands out `token`.
    fn new(token: &str) -> Self {
        Self {
            token: token.to_string(),
        }
    }
}

#[async_trait::async_trait]
impl AuthenticationProvider for MockAuth {
    async fn app_token(&self) -> Result<JsonWebToken, AuthError> {
        let app_id = GitHubAppId::new(1);
        let expires_at = Utc::now() + ChronoDuration::minutes(10);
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
        let expires_at = Utc::now() + ChronoDuration::hours(1);
        Ok(InstallationToken::new(
            self.token.clone(),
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

/// Builds an `InstallationClient` pointed at a `wiremock::MockServer`,
/// following the exact pattern
/// `crates/developer_platforms/src/github_tests.rs::make_provider` already
/// uses (`with_max_retries(0)` so a non-2xx mock response surfaces
/// immediately, with no retry delay slowing the test suite down).
async fn installation_client(server_uri: &str) -> InstallationClient {
    let auth = MockAuth::new("ghs_test_token");
    let github_client = GitHubClient::builder(auth)
        .config(
            ClientConfig::default()
                .with_github_api_url(server_uri.to_string())
                .with_max_retries(0),
        )
        .build()
        .expect("failed to build GitHubClient");

    github_client
        .installation_by_id(InstallationId::new(12345))
        .await
        .expect("failed to create InstallationClient")
}

/// Builds a [`GitHubAdapter`] pointed at `server_uri`, targeting
/// `(owner, repo)` by default.
async fn adapter(server_uri: &str, owner: &str, repo: &str) -> GitHubAdapter {
    GitHubAdapter::new(installation_client(server_uri).await, owner, repo)
}

/// A `WorkItemReference` with native key `key` and no cross-project hint.
fn reference(key: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: None,
    }
}

/// A `WorkItemReference` with native key `key` and an explicit
/// `cross_project` hint naming `project` (`"owner/repo"` shape).
fn cross_project_reference(key: &str, project: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: Some(CrossProjectHint {
            project: project.to_string(),
        }),
    }
}

/// Minimal GitHub REST API issue JSON body satisfying every field
/// `github_bot_sdk::client::issue::Issue` requires to deserialize
/// successfully, with `state` and `number` parameterised — the fields this
/// adapter's tests actually vary.
fn issue_json(number: u64, state: &str) -> serde_json::Value {
    json!({
        "id": 1,
        "node_id": "I_1",
        "number": number,
        "title": "Test Issue",
        "body": null,
        "state": state,
        "user": { "id": 1, "login": "user", "node_id": "U_1", "type": "User" },
        "assignees": [],
        "labels": [],
        "milestone": null,
        "comments": 0,
        "created_at": "2024-01-01T00:00:00Z",
        "updated_at": "2024-01-01T00:00:00Z",
        "closed_at": null,
        "html_url": "https://github.com/owner/repo/issues/1"
    })
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_kind_returns_github_tracker_kind() {
    let server = MockServer::start().await;
    let provider = adapter(&server.uri(), "owner", "repo").await;

    assert_eq!(provider.kind(), TrackerKind::GitHub);
}

#[tokio::test]
async fn test_resolve_existing_open_issue_returns_found_open() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(42, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("42")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => panic!("expected Ok(Found{{state: Open}}), got {other:?}"),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_existing_closed_issue_returns_found_closed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(42, "closed")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("42")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Closed,
        }) => {}
        other => panic!("expected Ok(Found{{state: Closed}}), got {other:?}"),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_nonexistent_issue_returns_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/999"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "message": "Not Found" })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("999")).await;

    match result {
        Ok(WorkItemResolution::NotFound) => {}
        other => panic!("expected Ok(NotFound), got {other:?}"),
    }
    server.verify().await;
}

/// Task 7.2: a `GitHubAdapter` constructed with a `(owner, repo)` pair other
/// than the PR's own repository — exactly what `select_github_adapter`
/// produces for `TrackerConfig::GitHubRepository` — must target that pair,
/// using the same installation credential, with no profile involved.
#[tokio::test]
async fn test_adapter_constructed_with_override_repository_targets_that_repository() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/other-org/other-repo/issues/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(7, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let client = installation_client(&server.uri()).await;
    let provider = GitHubAdapter::new(client, "other-org", "other-repo");
    let result = provider.resolve(&reference("7")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => panic!("expected Ok(Found{{state: Open}}), got {other:?}"),
    }
    server.verify().await;
}

#[test]
fn test_parse_cross_project_reference_recognizes_owner_repo_hash_number_shape() {
    let result = parse_cross_project_reference("acme/widgets#42");

    assert_eq!(
        result,
        Some(CrossProjectHint {
            project: "acme/widgets".to_string()
        })
    );
}

#[tokio::test]
async fn test_select_github_adapter_selects_adapter_for_github_config() {
    let server = MockServer::start().await;
    let client = installation_client(&server.uri()).await;

    let selected = select_github_adapter(&TrackerConfig::GitHub, client, "pr-owner", "pr-repo");

    assert!(
        selected.is_some(),
        "TrackerConfig::GitHub must select a GitHubAdapter"
    );
}

#[tokio::test]
async fn test_select_github_adapter_selects_adapter_for_github_repository_config() {
    let server = MockServer::start().await;
    let client = installation_client(&server.uri()).await;
    let config = TrackerConfig::GitHubRepository {
        owner: "other-org".to_string(),
        repo: "other-repo".to_string(),
    };

    let selected = select_github_adapter(&config, client, "pr-owner", "pr-repo");

    assert!(
        selected.is_some(),
        "TrackerConfig::GitHubRepository must select a GitHubAdapter"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests — request-path stub-killing
// ---------------------------------------------------------------------------

/// Varies `owner`, `repo`, and the issue number simultaneously (including
/// `.`/`-` punctuation in both repository segments) — a hardcoded request
/// path (e.g. always `/repos/owner/repo/issues/42`) fails this even though
/// it might coincidentally pass the simpler single-case tests above.
#[tokio::test]
async fn test_resolve_interpolates_owner_repo_and_issue_number_into_request_path() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/my.org-name/my_repo.name-2/issues/123"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(123, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "my.org-name", "my_repo.name-2").await;
    let result = provider.resolve(&reference("123")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => panic!("expected Ok(Found{{state: Open}}), got {other:?}"),
    }
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests — ApiError → IssueTrackerError mapping
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_transient_server_error_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/42"))
        .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("42")).await;

    match result {
        Err(IssueTrackerError::RequestFailed(_)) => {}
        other => panic!("expected Err(RequestFailed), got {other:?}"),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_unauthenticated_credential_returns_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/42"))
        .respond_with(ResponseTemplate::new(401).set_body_string("Bad credentials"))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("42")).await;

    match result {
        Err(IssueTrackerError::AuthenticationFailed(_)) => {}
        other => panic!("expected Err(AuthenticationFailed) for a 401, got {other:?}"),
    }
    server.verify().await;
}

/// Second, distinct HTTP-status input mapping onto the same
/// `IssueTrackerError::AuthenticationFailed` variant as the 401 case above
/// (`ApiError::AuthorizationFailed`, per this adapter's own mapping of
/// "credential rejected" vs. "credential insufficiently scoped" onto one
/// tracker-agnostic error) — satisfies "every error variant exercised by at
/// least two distinct inputs."
#[tokio::test]
async fn test_resolve_forbidden_credential_also_maps_to_authentication_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/42"))
        .respond_with(ResponseTemplate::new(403).set_body_string("Forbidden"))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("42")).await;

    match result {
        Err(IssueTrackerError::AuthenticationFailed(_)) => {}
        other => panic!("expected Err(AuthenticationFailed) for a 403 too, got {other:?}"),
    }
    server.verify().await;
}

/// Second, distinct HTTP-status input mapping onto
/// `IssueTrackerError::RequestFailed` (`ApiError::InvalidRequest`, distinct
/// from the 500/`ApiError::HttpError` case above).
#[tokio::test]
async fn test_resolve_invalid_request_status_returns_request_failed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/42"))
        .respond_with(
            ResponseTemplate::new(422).set_body_json(json!({ "message": "Validation Failed" })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("42")).await;

    match result {
        Err(IssueTrackerError::RequestFailed(_)) => {}
        other => panic!("expected Err(RequestFailed) for a 422 too, got {other:?}"),
    }
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests — cross-project routing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_resolve_cross_project_reference_routes_to_hinted_repository_not_configured_repo() {
    let server = MockServer::start().await;
    // The adapter's own configured repository must never be hit once an
    // explicit cross-project reference is present.
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "closed")))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/widgets/issues/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider
        .resolve(&cross_project_reference("1", "acme/widgets"))
        .await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => {
            panic!("expected Ok(Found{{state: Open}}) from the cross-project target, got {other:?}")
        }
    }
    server.verify().await;
}

/// issue-tracker.md §5 point 5's precedence rule: an explicit
/// `cross_project` hint always wins over a configured
/// `TrackerConfig::GitHubRepository` override — constructs the adapter
/// exactly as `select_github_adapter` would for that config, then resolves
/// a reference naming a *third* repository via `cross_project`.
#[tokio::test]
async fn test_resolve_cross_project_reference_wins_over_github_repository_override() {
    let server = MockServer::start().await;
    // The configured override must never be hit once an explicit
    // cross-project reference is present.
    Mock::given(method("GET"))
        .and(path("/repos/override-org/override-repo/issues/9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(9, "closed")))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/third-org/third-repo/issues/9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(9, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let client = installation_client(&server.uri()).await;
    let provider = GitHubAdapter::new(client, "override-org", "override-repo");
    let result = provider
        .resolve(&cross_project_reference("9", "third-org/third-repo"))
        .await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => panic!(
            "explicit cross_project must win over the configured GitHubRepository override, \
             got {other:?}"
        ),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_inaccessible_cross_project_reference_returns_not_found_not_err() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/no-access-org/no-access-repo/issues/5"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "message": "Not Found" })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider
        .resolve(&cross_project_reference(
            "5",
            "no-access-org/no-access-repo",
        ))
        .await;

    match result {
        Ok(WorkItemResolution::NotFound) => {}
        other => panic!(
            "an inaccessible cross-project target must be Ok(NotFound), never Err; got {other:?}"
        ),
    }
    server.verify().await;
}

/// Not literally mandated by issue-tracker.md (the spec's §5 point 4
/// defensive-handling bullet is written for Jira/Azure DevOps/Linear, which
/// can never express cross-project at all) — this is this adapter's own
/// design decision: a `cross_project` hint whose `project` field is not a
/// well-formed `"owner/repo"` pair is treated the same defensive way,
/// rather than panicking or silently falling back to the adapter's own
/// configured repository. Flagged here as a design decision, not a literal
/// spec assertion.
#[tokio::test]
async fn test_resolve_malformed_cross_project_hint_without_slash_returns_not_found_defensively() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(0)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let malformed = WorkItemReference {
        key: "1".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "not-a-valid-owner-repo-shape".to_string(),
        }),
    };
    let result = provider.resolve(&malformed).await;

    match result {
        Ok(WorkItemResolution::NotFound) => {}
        other => panic!(
            "a malformed cross_project hint must be handled defensively as Ok(NotFound), never \
             panic, and never silently fall back to the adapter's own configured repository; \
             got {other:?}"
        ),
    }
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests — issue-key parsing
// ---------------------------------------------------------------------------

/// Not literally mandated by issue-tracker.md either — this adapter's own
/// design decision for a GitHub-native key that cannot be parsed as the
/// `u64` the SDK's `issues().get()` requires: fail fast with
/// `Err(RequestFailed)` without spending a network round trip, rather than
/// panicking on the `.parse()` or silently treating it as `NotFound`.
#[tokio::test]
async fn test_resolve_non_numeric_key_returns_request_failed_without_network_call() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(0)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("not-a-number")).await;

    match result {
        Err(IssueTrackerError::RequestFailed(_)) => {}
        other => panic!(
            "a non-numeric GitHub issue key must fail fast as Err(RequestFailed) without a \
             network round trip; got {other:?}"
        ),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_minimum_valid_issue_number_key_boundary() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("1")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => panic!("expected Ok(Found{{state: Open}}) for boundary key \"1\", got {other:?}"),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_maximum_u64_issue_number_key_boundary_does_not_panic() {
    let server = MockServer::start().await;
    let max_key = u64::MAX.to_string();
    Mock::given(method("GET"))
        .and(path(format!("/repos/owner/repo/issues/{max_key}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(u64::MAX, "closed")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference(&max_key)).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Closed,
        }) => {}
        other => panic!("expected Ok(Found{{state: Closed}}) for u64::MAX key, got {other:?}"),
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_empty_key_does_not_panic() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(0)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let result = provider.resolve(&reference("")).await;

    match result {
        Err(IssueTrackerError::RequestFailed(_)) => {}
        other => {
            panic!("an empty key must fail fast as Err(RequestFailed), not panic; got {other:?}")
        }
    }
    server.verify().await;
}

#[tokio::test]
async fn test_resolve_distinguishes_results_across_repeated_calls_on_same_adapter() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(2, "closed")))
        .expect(1)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let first = provider.resolve(&reference("1")).await;
    let second = provider.resolve(&reference("2")).await;

    match (first, second) {
        (
            Ok(WorkItemResolution::Found {
                state: WorkItemState::Open,
            }),
            Ok(WorkItemResolution::Found {
                state: WorkItemState::Closed,
            }),
        ) => {}
        other => panic!("expected distinct Open/Closed results for distinct issues, got {other:?}"),
    }
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests — 7.6 selection path
// ---------------------------------------------------------------------------

/// Closes the gap a `Some(wrong_adapter)` stub could otherwise slip
/// through: not only must `TrackerConfig::GitHub` select *an* adapter
/// (Tier 1), that adapter must actually target the PR's own repository.
#[tokio::test]
async fn test_select_github_adapter_for_github_config_actually_targets_pr_repository() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/pr-owner/pr-repo/issues/3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(3, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let client = installation_client(&server.uri()).await;
    let provider = select_github_adapter(&TrackerConfig::GitHub, client, "pr-owner", "pr-repo")
        .expect("TrackerConfig::GitHub must select a GitHubAdapter");
    let result = provider.resolve(&reference("3")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => {
            panic!("expected the selected adapter to target the PR's own repository, got {other:?}")
        }
    }
    server.verify().await;
}

#[tokio::test]
async fn test_select_github_adapter_for_github_repository_config_actually_targets_override() {
    let server = MockServer::start().await;
    // The PR's own repository must never be hit once a `GitHubRepository`
    // override is configured.
    Mock::given(method("GET"))
        .and(path("/repos/pr-owner/pr-repo/issues/4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(4, "closed")))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/override-org/override-repo/issues/4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(4, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let client = installation_client(&server.uri()).await;
    let config = TrackerConfig::GitHubRepository {
        owner: "override-org".to_string(),
        repo: "override-repo".to_string(),
    };
    let provider = select_github_adapter(&config, client, "pr-owner", "pr-repo")
        .expect("TrackerConfig::GitHubRepository must select a GitHubAdapter");
    let result = provider.resolve(&reference("4")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => {
            panic!("expected the selected adapter to target the configured override, got {other:?}")
        }
    }
    server.verify().await;
}

#[tokio::test]
async fn test_select_github_adapter_returns_none_for_non_github_tracker_kind() {
    let server = MockServer::start().await;
    let client = installation_client(&server.uri()).await;
    let config = TrackerConfig::AzureDevOps {
        profile: "prod-ado".to_string(),
        organization: "acme".to_string(),
        project: "widgets".to_string(),
    };

    let selected = select_github_adapter(&config, client, "pr-owner", "pr-repo");

    assert!(
        selected.is_none(),
        "a non-GitHub TrackerConfig must never select a GitHubAdapter"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial tests — parse_cross_project_reference
// ---------------------------------------------------------------------------

#[test]
fn test_parse_cross_project_reference_rejects_missing_issue_number() {
    assert_eq!(parse_cross_project_reference("acme/widgets#"), None);
    assert_eq!(parse_cross_project_reference("acme/widgets"), None);
}

#[test]
fn test_parse_cross_project_reference_rejects_missing_hash_separator() {
    assert_eq!(parse_cross_project_reference("acme/widgets42"), None);
}

/// Matches `core::checks::extract_closing_issue_reference`'s own
/// `owner/repo#N` capture-group charset (`[a-zA-Z0-9_.-]+`) exactly, so the
/// two heuristics do not silently diverge ahead of Task 11.1 extracting a
/// shared helper.
#[test]
fn test_parse_cross_project_reference_matches_checks_rs_charset_dot_and_dash() {
    let result = parse_cross_project_reference("my.org-name/my_repo.name-2#7");

    assert_eq!(
        result,
        Some(CrossProjectHint {
            project: "my.org-name/my_repo.name-2".to_string()
        })
    );
}

#[test]
fn test_parse_cross_project_reference_rejects_disallowed_character_in_owner() {
    assert_eq!(parse_cross_project_reference("ac me/widgets#42"), None);
}

/// Full-match semantics: a reference embedded in surrounding prose is not
/// this function's job (Task 10's extraction pipeline is responsible for
/// isolating the candidate token first) — confirms the function does not
/// silently substring-match within a larger string.
#[test]
fn test_parse_cross_project_reference_rejects_leading_prose() {
    assert_eq!(
        parse_cross_project_reference("see acme/widgets#42 for details"),
        None
    );
}

#[test]
fn test_parse_cross_project_reference_rejects_empty_string() {
    assert_eq!(parse_cross_project_reference(""), None);
}

/// Kills a surviving mutant in `split_owner_repo` that replaced
/// `owner.is_empty() || rest.is_empty()` with `&&`: with that mutation, a
/// leading `/` (empty owner segment, non-empty repo segment) would wrongly
/// produce `Some(("", "widgets"))` instead of `None`, since the mutated
/// condition only rejects the pair when *both* segments are empty.
#[test]
fn test_parse_cross_project_reference_rejects_empty_owner_segment() {
    assert_eq!(parse_cross_project_reference("/widgets#42"), None);
}

/// Mirrors the test above for the other half of the `||`: a trailing `/`
/// (non-empty owner segment, empty repo segment) must also be rejected —
/// the mutant described above would wrongly produce `Some(("acme", ""))`
/// for this input too, since neither segment alone is empty under `&&`.
#[test]
fn test_parse_cross_project_reference_rejects_empty_repo_segment() {
    assert_eq!(parse_cross_project_reference("acme/#42"), None);
}

/// `split_owner_repo` is also reachable directly from `resolve()`'s
/// `cross_project` hint path (not only through `parse_cross_project_reference`,
/// which strips the `#N` suffix before delegating) — exercises the same
/// empty-owner-segment boundary through that second call site so the
/// `&&`-mutant described above cannot survive by only breaking the
/// `parse_cross_project_reference` path while leaving `resolve()`'s direct
/// use of `split_owner_repo` unexercised at this exact boundary.
#[tokio::test]
async fn test_resolve_cross_project_hint_with_empty_owner_segment_returns_not_found_defensively() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(0)
        .mount(&server)
        .await;

    let provider = adapter(&server.uri(), "owner", "repo").await;
    let malformed = cross_project_reference("1", "/widgets");
    let result = provider.resolve(&malformed).await;

    match result {
        Ok(WorkItemResolution::NotFound) => {}
        other => panic!(
            "a cross_project hint with an empty owner segment (leading '/') must be handled \
             defensively as Ok(NotFound), never Err and never a real request; got {other:?}"
        ),
    }
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Security Reviewer finding (Task 11.0 audit) — confused-deputy /
// in-host request-redirection via a `.`/`..` dot-segment used as a WHOLE
// `owner`/`repo` segment.
//
// Defence-in-depth gap: `split_owner_repo` (this module's own
// `resolve()`-path validator for an already-received `CrossProjectHint`)
// has no charset/dot-segment check either — it only rejects an empty
// segment or an extra embedded `/`. `CrossProjectHint.project` crosses the
// `core`/`issue_trackers` crate boundary as a plain, unvalidated `String`,
// so this function must not trust its caller (core's extraction pipeline)
// to have already rejected a dot-segment value — it is this adapter's own
// last line of defence before the value reaches
// `github_bot_sdk::client::issue::IssueOperations::get`, whose
// `format!("/repos/{}/{}/issues/{}", owner, repo, n)` followed by
// `InstallationClient::prepare_request`'s `format!("{}/{}", base, path)`
// and a fresh `reqwest::Url::parse` call lets RFC3986 dot-segment
// normalisation consume both the `repos` segment and the `../..`
// components, redirecting the bot's authenticated request to a different
// API endpoint entirely.
//
// Independently, `parse_cross_project_reference`'s own `in_charset` check
// only validates the character SET (every character of `.` and `..` is
// individually a permitted character: `.` is explicitly allowed for
// dotted repository names), never whether an entire segment consists
// solely of `.`/`..` — its own doc comment incorrectly frames the charset
// check as sufficient defense against a malformed `owner/repo` shape.
//
// Both tests below currently FAIL: `split_owner_repo("../..")` currently
// returns `Some(("..", ".."))` rather than `None`, and
// `parse_cross_project_reference("../..#5")` currently returns
// `Some(CrossProjectHint { project: "../.." })` rather than `None`.
// ---------------------------------------------------------------------------

/// Kills the confirmed exploit chain at the adapter layer, independently
/// of whatever core's extraction pipeline does or does not reject —
/// `split_owner_repo` must not trust its caller.
#[test]
fn test_split_owner_repo_rejects_double_dot_as_whole_owner_and_repo_segment() {
    assert_eq!(
        split_owner_repo("../.."),
        None,
        "split_owner_repo must reject '..' used as a WHOLE owner or repo \
         segment -- accepting it (as Some((\"..\", \"..\"))) lets a \
         CrossProjectHint.project value reach resolve()'s owner/repo pair \
         unchecked, which this function is supposed to be the \
         defence-in-depth layer against (the hint crosses the \
         core/issue_trackers crate boundary as a plain, unvalidated \
         String)"
    );
}

/// Mirrors the test above through `parse_cross_project_reference`'s own,
/// separate `in_charset` guard — a fix applied only to `split_owner_repo`
/// (or only to `core::checks::build_cross_project_hint`) would leave this
/// function's independent code path still vulnerable.
#[test]
fn test_parse_cross_project_reference_rejects_double_dot_as_whole_owner_and_repo_segment() {
    assert_eq!(
        parse_cross_project_reference("../..#5"),
        None,
        "parse_cross_project_reference's in_charset check only validates \
         the character SET, not whole-segment shape -- every character of \
         '..' is individually permitted (letters/digits/'_'/'.'/'-'), so \
         it currently accepts '..' as a whole owner/repo segment and \
         produces Some(CrossProjectHint{{ project: \"../..\" }}), which is \
         the same dot-segment-traversal confused-deputy vulnerability \
         confirmed at this layer, independently of core::checks"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial tests — trait-object / Send+Sync
// ---------------------------------------------------------------------------

/// Compile-time proof `GitHubAdapter` satisfies `IssueTrackerProvider`'s
/// `Send + Sync` supertrait bound. Only needs to type-check.
fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn test_github_adapter_satisfies_send_sync_bound() {
    assert_send_sync::<GitHubAdapter>();
}

#[tokio::test]
async fn test_github_adapter_usable_as_boxed_issue_tracker_provider_trait_object() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/owner/repo/issues/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(1, "open")))
        .expect(1)
        .mount(&server)
        .await;

    let provider: Box<dyn IssueTrackerProvider> =
        Box::new(adapter(&server.uri(), "owner", "repo").await);
    let result = provider.resolve(&reference("1")).await;

    match result {
        Ok(WorkItemResolution::Found {
            state: WorkItemState::Open,
        }) => {}
        other => panic!("expected a boxed trait object to dispatch correctly, got {other:?}"),
    }
    assert_eq!(provider.kind(), TrackerKind::GitHub);
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial tests — empirical redirect-header-stripping proof
// (issue-tracker.md §6 point 2's mitigation substitute for this adapter —
// see the "Known SDK limitation" section of github.rs's module doc comment)
// ---------------------------------------------------------------------------

/// Proves, against a bare `reqwest::Client` built the same way
/// `github_bot_sdk::client::GitHubClientBuilder::build()` builds its own
/// internal client (no explicit `.redirect(...)` call, so `reqwest`'s
/// default policy applies), that the `Authorization` header is stripped
/// when a redirect crosses host/port/scheme — here, two separate
/// `MockServer`s necessarily differ by port.
#[tokio::test]
async fn test_reqwest_default_redirect_policy_strips_authorization_header_on_cross_origin_redirect()
{
    let target = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/target"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&target)
        .await;

    let origin = MockServer::start().await;
    let redirect_location = format!("{}/target", target.uri());
    Mock::given(method("GET"))
        .and(path("/start"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", redirect_location.as_str()),
        )
        .expect(1)
        .mount(&origin)
        .await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("a default reqwest client must build");

    let response = client
        .get(format!("{}/start", origin.uri()))
        .header("Authorization", "Bearer super-secret-installation-token")
        .send()
        .await
        .expect("the request must succeed by following the redirect automatically");

    assert_eq!(response.status(), 200);
    origin.verify().await;
    target.verify().await;

    let received = target
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    assert_eq!(received.len(), 1);
    assert!(
        !received[0].headers.contains_key("authorization"),
        "reqwest's default redirect policy must strip Authorization on a cross-origin \
         (different-port) redirect"
    );
}

/// Contrasts the test above: a same-origin redirect (same host, port, and
/// scheme — exactly what a redirect within `api.github.com` itself would
/// be) preserves the `Authorization` header. This is the specific property
/// this adapter's own target host (always the fixed, compiled-in
/// `api.github.com`) relies on in place of `redirect::Policy::none()`.
#[tokio::test]
async fn test_reqwest_default_redirect_policy_preserves_authorization_header_on_same_origin_redirect(
) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/start"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "/other"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/other"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("a default reqwest client must build");

    let response = client
        .get(format!("{}/start", server.uri()))
        .header("Authorization", "Bearer super-secret-installation-token")
        .send()
        .await
        .expect("the request must succeed by following the same-origin redirect automatically");

    assert_eq!(response.status(), 200);
    server.verify().await;

    let received = server
        .received_requests()
        .await
        .expect("request recording is enabled by default on a fresh MockServer");
    let other_request = received
        .iter()
        .find(|request| request.url.path() == "/other")
        .expect("the redirect target /other must have been requested");
    assert!(
        other_request.headers.contains_key("authorization"),
        "reqwest's default redirect policy must preserve Authorization on a same-origin \
         redirect (same host, port, and scheme) — the mechanism this adapter actually relies \
         on for api.github.com, which never changes host/port/scheme"
    );
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// Any `owner/repo#N` string built from the exact permitted charset must
    /// round-trip through `parse_cross_project_reference` back to the
    /// `owner/repo` pair it was built from — guards against a
    /// hardcoded-`None` stub and against an implementation that truncates
    /// or mangles either segment.
    ///
    /// The generator excludes a bare `.`/`..` whole segment via
    /// `prop_filter`: this charset (`[a-zA-Z0-9_.-]`) predates the
    /// dot-segment-traversal fix (mirroring the precedent set in commit
    /// `c97147e`'s equivalent fix in `crates/core`) and can otherwise
    /// legitimately generate `owner == "."` / `owner == ".."` (or the
    /// `repo` equivalent), which `parse_cross_project_reference` now
    /// correctly rejects as `None` rather than round-tripping — see the
    /// "Security (Task 11.0 audit...)" doc comment on
    /// `parse_cross_project_reference` for the confused-deputy
    /// vulnerability this rejection guards against. A literal `.` WITHIN a
    /// longer segment (e.g. `"my.org"`) remains a valid, generated case.
    #[test]
    fn test_parse_cross_project_reference_round_trips_for_any_valid_owner_repo_number(
        owner in "[a-zA-Z0-9_.-]{1,20}".prop_filter(
            "owner segment must not be a bare dot-segment ('.' or '..')",
            |s| s != "." && s != ".."
        ),
        repo in "[a-zA-Z0-9_.-]{1,20}".prop_filter(
            "repo segment must not be a bare dot-segment ('.' or '..')",
            |s| s != "." && s != ".."
        ),
        number in 0u64..=u64::MAX,
    ) {
        let text = format!("{owner}/{repo}#{number}");
        let result = parse_cross_project_reference(&text);

        prop_assert_eq!(
            result,
            Some(CrossProjectHint { project: format!("{owner}/{repo}") })
        );
    }

    /// Any `owner/repo` string missing the `#N` suffix entirely must never
    /// produce `Some` — guards against an implementation that matches on
    /// the `owner/repo` prefix alone.
    #[test]
    fn test_parse_cross_project_reference_returns_none_without_hash_number_suffix(
        owner in "[a-zA-Z0-9_.-]{1,20}",
        repo in "[a-zA-Z0-9_.-]{1,20}",
    ) {
        let text = format!("{owner}/{repo}");
        prop_assert_eq!(parse_cross_project_reference(&text), None);
    }

    /// Totality: no generated input, however adversarial, may cause this
    /// pure function to panic.
    #[test]
    fn test_parse_cross_project_reference_never_panics_on_arbitrary_input(text in ".*") {
        let _ = parse_cross_project_reference(&text);
    }

    /// Injecting a disallowed character into the owner segment of an
    /// otherwise-valid `owner/repo#N` string must always break the match —
    /// guards against a charset check that is too permissive.
    #[test]
    fn test_parse_cross_project_reference_rejects_disallowed_character_in_owner_segment(
        owner in "[a-zA-Z0-9_.-]{1,10}",
        repo in "[a-zA-Z0-9_.-]{1,10}",
        number in 0u64..=9999u64,
        bad_char in proptest::sample::select(vec![' ', '@', ':', '/', '#']),
    ) {
        let poisoned_owner = format!("{owner}{bad_char}");
        let text = format!("{poisoned_owner}/{repo}#{number}");
        prop_assert_eq!(parse_cross_project_reference(&text), None);
    }
}
