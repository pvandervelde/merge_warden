//! Tests for [`build_non_github_provider`] (Task 8.1 / 8.4, extended by Task
//! 9.6).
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
//!
//! # Task 9.6 additions
//!
//! A dedicated block of tests (just above the Tier 3 proptest block) targets
//! Task 9.6's real-adapter wiring specifically: each of the four non-GitHub
//! kinds must produce `Some(Ok(_))` with the correct `.kind()` for a
//! matching profile; an unknown profile name or a profile of the wrong kind
//! must produce `Some(Err(InvalidConfiguration(_)))` -- the latter expected
//! to be surfaced by the adapter's own `new()`, not reimplemented in the
//! factory; a non-`https://` `base_url` must likewise surface as
//! `InvalidConfiguration`, propagated from `build_hardened_client`; and the
//! GitHub/GitHubRepository `None` short-circuit must hold even with a
//! populated `profiles` map. These tests intentionally fail against the
//! Task 8 placeholder, which always returns `RequestFailed` regardless of
//! `profiles`.

use std::collections::HashMap;

use proptest::prelude::*;

use super::*;
use crate::config::{TrackerKind, TrackerProfile};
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

/// Inserts a single well-formed `profile` under `name` into a fresh profile
/// map -- the common shape every Task 9.6 test needs (`profiles` is a map,
/// not a single value, so every test must build one even when it only cares
/// about one entry).
fn profiles_with(name: &str, profile: TrackerProfile) -> HashMap<String, TrackerProfile> {
    let mut map = HashMap::new();
    map.insert(name.to_string(), profile);
    map
}

/// A well-formed `TrackerProfile::AzureDevOps` -- `https://` `base_url`, so
/// it passes `build_hardened_client`'s HTTPS-only check.
fn well_formed_azure_devops_profile() -> TrackerProfile {
    TrackerProfile::AzureDevOps {
        base_url: "https://dev.azure.com/my-collection".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    }
}

/// A well-formed `TrackerProfile::Jira` -- `https://` `base_url`.
fn well_formed_jira_profile() -> TrackerProfile {
    TrackerProfile::Jira {
        base_url: "https://mycompany.atlassian.net".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    }
}

/// A well-formed `TrackerProfile::GitLab` -- `https://` `base_url`.
fn well_formed_gitlab_profile() -> TrackerProfile {
    TrackerProfile::GitLab {
        base_url: "https://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    }
}

/// A well-formed `TrackerProfile::Linear` -- no `base_url` field exists on
/// this variant, so there is nothing to make "well-formed" beyond the token
/// env-var name.
fn well_formed_linear_profile() -> TrackerProfile {
    TrackerProfile::Linear {
        auth_token_env: "LINEAR_TOKEN".to_string(),
    }
}

/// Asserts `result` is `Some(Ok(_))` *and* that the constructed provider's
/// [`IssueTrackerProvider::kind`] matches `expected_kind` -- written without
/// ever `{:?}`-formatting the `Ok` payload, since `Box<dyn
/// IssueTrackerProvider>` does not (and should not) implement `Debug`. A
/// stub that always returns `Ok` regardless of which adapter the config
/// selected (e.g. always constructing an `AzureDevOpsAdapter`) would be
/// caught by the `.kind()` check even though it never produces an `Err`.
fn assert_ok_with_kind(
    result: Option<Result<Box<dyn IssueTrackerProvider>, IssueTrackerError>>,
    expected_kind: TrackerKind,
    context: &str,
) {
    match result {
        Some(Ok(provider)) => {
            assert_eq!(
                provider.kind(),
                expected_kind,
                "{context}: provider constructed but reports the wrong TrackerKind"
            );
        }
        Some(Err(err)) => panic!("{context}: expected Some(Ok(_)), got Some(Err({err}))"),
        None => panic!("{context}: expected Some(Ok(_)), got None"),
    }
}

/// Asserts `result` is `Some(Err(IssueTrackerError::InvalidConfiguration(_)))`.
fn assert_invalid_configuration(
    result: Option<Result<Box<dyn IssueTrackerProvider>, IssueTrackerError>>,
    context: &str,
) {
    match result {
        Some(Err(IssueTrackerError::InvalidConfiguration(_))) => {}
        Some(Ok(_)) => {
            panic!("{context}: expected Some(Err(InvalidConfiguration(_))), got Some(Ok(_))")
        }
        Some(Err(other)) => {
            panic!("{context}: expected InvalidConfiguration, got Err({other})")
        }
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
// Task 9.6: real adapter construction -- specification tests
//
// These supersede the Task 8 placeholder's `RequestFailed` contract for the
// scenarios below: once a real adapter is wired in, a matching profile must
// produce a working provider of the correct kind, and the failure modes
// documented for Task 9.6 must surface as `InvalidConfiguration`, not
// `RequestFailed`.
// ---------------------------------------------------------------------------

#[test]
fn test_build_non_github_provider_constructs_real_azure_devops_adapter_for_matching_profile() {
    let profiles = profiles_with("ado_internal", well_formed_azure_devops_profile());
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_ok_with_kind(result, TrackerKind::AzureDevOps, "azure_devops");
}

#[test]
fn test_build_non_github_provider_constructs_real_jira_adapter_for_matching_profile() {
    let profiles = profiles_with("jira_support", well_formed_jira_profile());
    let config = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_ok_with_kind(result, TrackerKind::Jira, "jira");
}

#[test]
fn test_build_non_github_provider_constructs_real_gitlab_adapter_for_matching_profile() {
    let profiles = profiles_with("gitlab_main", well_formed_gitlab_profile());
    let config = TrackerConfig::GitLab {
        profile: "gitlab_main".to_string(),
        project_path: "group/project".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_ok_with_kind(result, TrackerKind::GitLab, "gitlab");
}

#[test]
fn test_build_non_github_provider_constructs_real_linear_adapter_for_matching_profile() {
    let profiles = profiles_with("linear_main", well_formed_linear_profile());
    let config = TrackerConfig::Linear {
        profile: "linear_main".to_string(),
        team_key: "ENG".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_ok_with_kind(result, TrackerKind::Linear, "linear");
}

#[test]
fn test_build_non_github_provider_still_returns_none_for_github_with_populated_profiles() {
    // Re-confirms the GitHub short-circuit is unaffected by Task 9.6's
    // profile-resolution logic, even when the profiles map is non-empty --
    // a stub that started inspecting `profiles` unconditionally before
    // checking `config`'s variant could regress this.
    let profiles = profiles_with("ado_internal", well_formed_azure_devops_profile());

    let result = build_non_github_provider(&TrackerConfig::GitHub, &profiles);

    assert!(result.is_none());
}

#[test]
fn test_build_non_github_provider_still_returns_none_for_github_repository_with_populated_profiles()
{
    let profiles = profiles_with("jira_support", well_formed_jira_profile());
    let config = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert!(result.is_none());
}

// ---------------------------------------------------------------------------
// Task 9.6: real adapter construction -- adversarial / error-path tests
// ---------------------------------------------------------------------------

#[test]
fn test_build_non_github_provider_rejects_unknown_profile_name_for_azure_devops() {
    let config = TrackerConfig::AzureDevOps {
        profile: "does-not-exist".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert_invalid_configuration(result, "azure_devops unknown profile");
}

#[test]
fn test_build_non_github_provider_rejects_unknown_profile_name_for_jira() {
    let config = TrackerConfig::Jira {
        profile: "does-not-exist".to_string(),
        project_key: "PROJ".to_string(),
    };

    let result = build_non_github_provider(&config, &no_profiles());

    assert_invalid_configuration(result, "jira unknown profile");
}

#[test]
fn test_build_non_github_provider_rejects_jira_config_pointing_at_azure_devops_kind_profile() {
    // The profile name resolves to a real entry, but that entry's kind
    // (`TrackerProfile::AzureDevOps`) does not match the config's selected
    // kind (`TrackerConfig::Jira`). This must be rejected -- the rejection
    // is expected to come from `JiraAdapter::new`'s own kind check, not a
    // reimplementation of that check inside the factory.
    let profiles = profiles_with("shared_profile", well_formed_azure_devops_profile());
    let config = TrackerConfig::Jira {
        profile: "shared_profile".to_string(),
        project_key: "PROJ".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_invalid_configuration(result, "jira config with azure_devops-kind profile");
}

#[test]
fn test_build_non_github_provider_rejects_linear_config_pointing_at_gitlab_kind_profile() {
    let profiles = profiles_with("shared_profile", well_formed_gitlab_profile());
    let config = TrackerConfig::Linear {
        profile: "shared_profile".to_string(),
        team_key: "ENG".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_invalid_configuration(result, "linear config with gitlab-kind profile");
}

#[test]
fn test_build_non_github_provider_rejects_non_https_base_url_for_azure_devops() {
    // Propagated from `AzureDevOpsAdapter::new` -> `build_hardened_client`
    // -> `TrackerProfile::validate`'s HTTPS-only check -- not reimplemented
    // in the factory.
    let profiles = profiles_with(
        "ado_internal",
        TrackerProfile::AzureDevOps {
            base_url: "http://dev.azure.com/my-collection".to_string(),
            auth_token_env: "ADO_PAT".to_string(),
        },
    );
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_invalid_configuration(result, "azure_devops non-https base_url");
}

#[test]
fn test_build_non_github_provider_rejects_non_https_base_url_for_jira() {
    let profiles = profiles_with(
        "jira_support",
        TrackerProfile::Jira {
            base_url: "http://mycompany.atlassian.net".to_string(),
            auth_token_env: "JIRA_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_invalid_configuration(result, "jira non-https base_url");
}

#[test]
fn test_build_non_github_provider_rejects_non_https_base_url_for_gitlab() {
    let profiles = profiles_with(
        "gitlab_main",
        TrackerProfile::GitLab {
            base_url: "http://gitlab.example.com".to_string(),
            auth_token_env: "GITLAB_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::GitLab {
        profile: "gitlab_main".to_string(),
        project_path: "group/project".to_string(),
    };

    let result = build_non_github_provider(&config, &profiles);

    assert_invalid_configuration(result, "gitlab non-https base_url");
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
