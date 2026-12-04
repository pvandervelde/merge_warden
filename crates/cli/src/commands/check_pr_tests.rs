//! Tests for `check_pr.rs`'s `MergeWardenWebhookHandler`.
//!
//! # Verifier audit regression (Task 12.0 planning gap)
//!
//! A post-implementation audit of the pluggable-issue-tracker feature
//! (ADR-007 / FR-012 / FR-013) found that `MergeWarden::with_github_tracker_provider`
//! (Task 8.0's builder method, which injects a working GitHub
//! `IssueTrackerProvider`) is never called anywhere in this crate. This
//! means that in a real deployment, `verify_exists = true` with the default
//! (zero-config) GitHub tracker — the headline "no additional setup" use
//! case FR-012/FR-013 explicitly call out — always fails with
//! `IssueTrackerError::InvalidConfiguration("no GitHub tracker provider
//! configured")`, regardless of whether the referenced work item actually
//! exists and is open. See `crates/server/src/webhook_tests.rs` for the
//! equivalent regression tests covering the other two call sites.
//!
//! # Testing-strategy decision
//!
//! This file had ZERO test coverage before this change (`check_pr.rs` had no
//! `#[cfg(test)] mod tests;` declaration at all). Because `check_pr.rs`'s
//! `MergeWardenWebhookHandler` is a private struct with no public
//! constructor, tests must live in a child module of `check_pr` (added
//! above as `#[path = "check_pr_tests.rs"] mod tests;`), exactly mirroring
//! the existing `crates/server/src/webhook.rs` /
//! `crates/server/src/webhook_tests.rs` pattern.
//!
//! The only way to observe whether `.with_github_tracker_provider(...)` was
//! called at this site — a private implementation detail with no public
//! accessor on `MergeWarden` — is to drive the whole pipeline end to end and
//! observe its one GitHub-API-visible side effect: a wired
//! `GitHubAdapter::resolve()` call issues `GET
//! /repos/{owner}/{repo}/issues/{number}` against the *referenced work
//! item's* number, which is deliberately different from the PR's own
//! number so it can never be confused with any other call
//! `process_pull_request` makes (PR fetch, PR files, comments, labels,
//! check-runs, commit statuses).
//!
//! A full GitHub-App JWT/installation-token exchange is avoided entirely by
//! supplying a custom, in-process `AuthenticationProvider` (`WiremockAuth`)
//! that synthesizes a token without any network call — the same technique
//! already used by `crates/developer_platforms/src/github_tests.rs`'s
//! `MockAuth`. Every other GitHub REST call `process_pull_request` makes is
//! mocked permissively (empty lists / no-op 200s) so the pipeline can run to
//! completion without erroring out before it ever reaches the work-item
//! check.

use async_trait::async_trait;
use chrono::Duration as ChronoDuration;
use github_bot_sdk::client::{OwnerType, Repository, RepositoryOwner};
use github_bot_sdk::{
    auth::{
        AuthenticationProvider, GitHubAppId, Installation, InstallationId, InstallationPermissions,
        InstallationToken, JsonWebToken,
    },
    client::{ClientConfig, GitHubClient},
    error::AuthError,
    events::{EventEnvelope, EventPayload},
    webhook::WebhookHandler,
};
use serde_json::json;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::MergeWardenWebhookHandler;
use crate::config::AppConfig;

// ---------------------------------------------------------------------------
// Test helper: in-process authentication provider (no network calls)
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
        let expires_at = chrono::Utc::now() + ChronoDuration::minutes(10);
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
        let expires_at = chrono::Utc::now() + ChronoDuration::hours(1);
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

// ---------------------------------------------------------------------------
// Test helper: repository-config TOML fixture (verify_exists = true)
// ---------------------------------------------------------------------------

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
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

fn make_pull_request_envelope(repo_name: &str, pr_number: u64) -> EventEnvelope {
    let repo = make_repository(repo_name);
    let payload = json!({
        "action": "opened",
        "pull_request": { "number": pr_number },
        "repository": { "name": repo_name },
        "installation": { "id": 12345 },
    });
    EventEnvelope::new("pull_request".to_string(), repo, EventPayload::new(payload))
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

// ---------------------------------------------------------------------------
// Task 12.0 planning-gap regression: GitHub tracker provider wiring
// ---------------------------------------------------------------------------

/// RED (pre-fix): `check_pr.rs`'s `MergeWardenWebhookHandler::handle_event`
/// never calls `MergeWarden::with_github_tracker_provider`, so
/// `resolve_tracker_provider` always receives `None` for the default
/// (zero-config) GitHub tracker, and `GitHubAdapter::resolve()` — the only
/// code path that would ever issue `GET
/// /repos/owner/repo/issues/{work_item_number}` — is never reached. This
/// test currently fails (0 requests observed) and must pass (exactly 1)
/// once `execute()`'s `MergeWardenWebhookHandler` construction site wires a
/// real `merge_warden_issue_trackers::github::GitHubAdapter` the same way
/// `.with_issue_provider(...)` is already wired.
#[tokio::test]
async fn handle_event_wires_github_tracker_provider_for_default_github_tracker() {
    let server = MockServer::start().await;
    let pr_number: u64 = 100;
    let work_item_number: u64 = 777;
    mount_minimal_process_pull_request_mocks(&server, pr_number, work_item_number).await;

    let github_client = wiremock_github_client(&server.uri());
    let handler = MergeWardenWebhookHandler {
        github_client,
        config: AppConfig::default(),
    };
    let envelope = make_pull_request_envelope("repo", pr_number);

    let result = handler.handle_event(&envelope).await;
    assert!(
        result.is_ok(),
        "handle_event should complete without a hard error, got: {:?}",
        result
    );

    let issue_fetch_count = count_get_requests(
        &server,
        &format!("/repos/owner/repo/issues/{work_item_number}"),
    )
    .await;

    assert_eq!(
        issue_fetch_count, 1,
        "verify_exists = true with the default GitHub tracker must reach a wired \
         GitHubAdapter::resolve(), which fetches the referenced work item exactly \
         once via GET /repos/owner/repo/issues/{work_item_number}. crates/cli's \
         check_pr.rs never calls MergeWarden::with_github_tracker_provider, so \
         resolve_tracker_provider currently returns \
         Err(InvalidConfiguration(\"no GitHub tracker provider configured\")) \
         before any such request is ever made (observed {issue_fetch_count} \
         requests to that endpoint)."
    );
}
