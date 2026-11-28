//! Tests for [`build_non_github_provider`] (Task 8.1 / 8.4).
//!
//! # Intent
//!
//! - Tier 1 (specification): the GitHub/GitHubRepository `None` short-circuit,
//!   and the Task-9-placeholder `Some(Err(_))` shape for each of the four
//!   non-GitHub kinds.
//! - Tier 2 (adversarial/boundary): an empty/unrelated `profiles` map must
//!   not panic; every non-GitHub kind must independently reach the
//!   placeholder arm (a stub that only handles one kind and panics or loops
//!   forever on the others would be caught); the function must never
//!   produce `Some(Ok(_))` today (a premature/hardcoded "success" stub would
//!   be caught); and a `GitHubRepository` variant with distinct `owner`/
//!   `repo` values must still hit the `None` path (a stub that only
//!   recognises bare `TrackerConfig::GitHub` would be caught).
//! - Tier 3 (property): for arbitrary profile-map/identifier combinations,
//!   the function never panics and always classifies GitHub-shaped configs
//!   as `None` and non-GitHub-shaped configs as `Some(Err(_))`.
//!
//! Every test drives the function through its public signature only.

use std::collections::HashMap;

use proptest::prelude::*;

use super::*;
use crate::config::TrackerProfile;
use crate::IssueTrackerError;

/// Shared empty profile map for tests that don't care about profile
/// resolution — Task 8's placeholder arms never need to resolve a profile
/// for real.
fn no_profiles() -> HashMap<String, TrackerProfile> {
    HashMap::new()
}

/// Asserts `result` is `Some(Err(IssueTrackerError::RequestFailed(_)))` --
/// written without ever `{:?}`-formatting the `Ok` payload, since
/// `Box<dyn IssueTrackerProvider>` does not (and should not) implement
/// `Debug`. `context` is included in every failure message for readability.
fn assert_placeholder_request_failed(
    result: Option<Result<Box<dyn IssueTrackerProvider>, IssueTrackerError>>,
    context: &str,
) {
    match result {
        Some(Err(IssueTrackerError::RequestFailed(_))) => {}
        Some(Ok(_)) => panic!("{context}: expected Some(Err(RequestFailed(_))), got Some(Ok(_))"),
        Some(Err(other)) => panic!("{context}: expected RequestFailed, got Err({other})"),
        None => panic!("{context}: expected Some(_), got None"),
    }
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests
// ---------------------------------------------------------------------------

#[test]
fn test_build_non_github_provider_returns_none_for_tracker_config_github() {
    let result = build_non_github_provider(&TrackerConfig::GitHub, &no_profiles());

    assert!(result.is_none());
}

#[test]
fn test_build_non_github_provider_returns_none_for_tracker_config_github_repository() {
    let config = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert!(result.is_none());
}

#[test]
fn test_build_non_github_provider_returns_placeholder_err_for_azure_devops() {
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert_placeholder_request_failed(result, "azure_devops");
}

#[test]
fn test_build_non_github_provider_returns_placeholder_err_for_jira() {
    let config = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert_placeholder_request_failed(result, "jira");
}

#[test]
fn test_build_non_github_provider_returns_placeholder_err_for_gitlab() {
    let config = TrackerConfig::GitLab {
        profile: "gitlab_main".to_string(),
        project_path: "group/project".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert_placeholder_request_failed(result, "gitlab");
}

#[test]
fn test_build_non_github_provider_returns_placeholder_err_for_linear() {
    let config = TrackerConfig::Linear {
        profile: "linear_main".to_string(),
        team_key: "ENG".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert_placeholder_request_failed(result, "linear");
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests
// ---------------------------------------------------------------------------

#[test]
fn test_build_non_github_provider_does_not_panic_with_empty_profiles_map() {
    let config = TrackerConfig::Jira {
        profile: "does-not-exist".to_string(),
        project_key: "PROJ".to_string(),
    };

    // Must not panic even though the named profile is absent -- Task 8's
    // placeholder arms must be defensive even before Task 9 adds real
    // profile-lookup logic.
    let _ = build_non_github_provider(&config, &no_profiles());
}

#[test]
fn test_build_non_github_provider_does_not_panic_with_unrelated_profiles_present() {
    let mut profiles = HashMap::new();
    profiles.insert(
        "unrelated".to_string(),
        TrackerProfile::Linear {
            auth_token_env: "LINEAR_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    let _ = build_non_github_provider(&config, &profiles);
}

#[test]
fn test_build_non_github_provider_github_repository_with_different_owner_repo_still_none() {
    let config_a = TrackerConfig::GitHubRepository {
        owner: "owner-one".to_string(),
        repo: "repo-one".to_string(),
    };
    let config_b = TrackerConfig::GitHubRepository {
        owner: "owner-two".to_string(),
        repo: "repo-two".to_string(),
    };

    assert!(build_non_github_provider(&config_a, &no_profiles()).is_none());
    assert!(build_non_github_provider(&config_b, &no_profiles()).is_none());
}

#[test]
fn test_build_non_github_provider_never_returns_some_ok_today() {
    let configs = [
        TrackerConfig::AzureDevOps {
            profile: "p".to_string(),
            organization: "o".to_string(),
            project: "p".to_string(),
        },
        TrackerConfig::Jira {
            profile: "p".to_string(),
            project_key: "K".to_string(),
        },
        TrackerConfig::GitLab {
            profile: "p".to_string(),
            project_path: "g/p".to_string(),
        },
        TrackerConfig::Linear {
            profile: "p".to_string(),
            team_key: "T".to_string(),
        },
    ];

    for config in &configs {
        let result = build_non_github_provider(config, &no_profiles());
        assert!(
            !matches!(result, Some(Ok(_))),
            "expected no Some(Ok(_)) for {config:?} until Task 9 lands, got a success"
        );
        assert!(
            result.is_some(),
            "expected Some(_) (non-GitHub kind) for {config:?}, got None"
        );
    }
}

#[test]
fn test_build_non_github_provider_each_kind_independently_reaches_placeholder_arm() {
    // A stub that special-cases only one non-GitHub kind (e.g. matching only
    // `AzureDevOps` and falling through to `None` or panicking for the rest)
    // would fail at least one of these four assertions.
    assert!(matches!(
        build_non_github_provider(
            &TrackerConfig::AzureDevOps {
                profile: "p".to_string(),
                organization: "o".to_string(),
                project: "p".to_string(),
            },
            &no_profiles(),
        ),
        Some(Err(IssueTrackerError::RequestFailed(_)))
    ));
    assert!(matches!(
        build_non_github_provider(
            &TrackerConfig::Jira {
                profile: "p".to_string(),
                project_key: "K".to_string(),
            },
            &no_profiles(),
        ),
        Some(Err(IssueTrackerError::RequestFailed(_)))
    ));
    assert!(matches!(
        build_non_github_provider(
            &TrackerConfig::GitLab {
                profile: "p".to_string(),
                project_path: "g/p".to_string(),
            },
            &no_profiles(),
        ),
        Some(Err(IssueTrackerError::RequestFailed(_)))
    ));
    assert!(matches!(
        build_non_github_provider(
            &TrackerConfig::Linear {
                profile: "p".to_string(),
                team_key: "T".to_string(),
            },
            &no_profiles(),
        ),
        Some(Err(IssueTrackerError::RequestFailed(_)))
    ));
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// For any profile name / scoping identifier text (including empty and
    /// pathological strings), a GitHub-shaped config always classifies as
    /// `None` and never panics.
    #[test]
    fn prop_github_repository_config_always_none_never_panics(
        owner in ".*",
        repo in ".*",
    ) {
        let config = TrackerConfig::GitHubRepository { owner, repo };
        let result = build_non_github_provider(&config, &no_profiles());
        prop_assert!(result.is_none());
    }

    /// For any profile name / scoping identifier text (including empty and
    /// pathological strings), every non-GitHub-shaped config always
    /// classifies as `Some(Err(_))` today and never panics -- a factory that
    /// crashes on unusual (but still well-typed) configuration input would
    /// fail this property even though no single hand-picked example caught
    /// it.
    #[test]
    fn prop_non_github_configs_always_some_err_never_panic(
        profile in ".*",
        identifier_a in ".*",
        identifier_b in ".*",
    ) {
        let configs = [
            TrackerConfig::AzureDevOps {
                profile: profile.clone(),
                organization: identifier_a.clone(),
                project: identifier_b.clone(),
            },
            TrackerConfig::Jira {
                profile: profile.clone(),
                project_key: identifier_a.clone(),
            },
            TrackerConfig::GitLab {
                profile: profile.clone(),
                project_path: identifier_a.clone(),
            },
            TrackerConfig::Linear {
                profile,
                team_key: identifier_a,
            },
        ];

        for config in &configs {
            let result = build_non_github_provider(config, &no_profiles());
            prop_assert!(matches!(result, Some(Err(_))));
        }
    }
}
