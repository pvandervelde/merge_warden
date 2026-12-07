//! Contract tests for the tracker configuration types and the
//! project-scoping charset validator introduced in Task 4.0 of the
//! issue-tracker abstraction (ADR-007 / §3 of
//! `docs/spec/interfaces/issue-tracker.md`).
//!
//! # Intent
//!
//! - Tier 1 (specification): every field name, variant name, and TOML shape
//!   matches §3.1/§3.2/§3.6 of the interface spec exactly, including the
//!   two literal sample snippets from §3.6 (so a later adapter task cannot
//!   silently drift from the documented operator/repository config shapes).
//! - Tier 2 (adversarial/boundary): equality is field- and variant-sensitive
//!   (not a constant-true/false stub); the HTTPS-only check
//!   (`TrackerProfile::validate`) is exercised for every self-hostable
//!   tracker kind and for scheme-confusable inputs; and
//!   `validate_scoping_identifier` is exercised, per field
//!   (`organization`/`project`/`project_key`/`project_path`/`team_key`),
//!   against every forbidden character class named in §3.5
//!   (`@`, `:`, `://`, bare `//`, whitespace, empty string), plus
//!   `project_path`'s additional segment-structure rules (no leading/
//!   trailing `/`, no `//`, at least two segments).
//! - Tier 3 (property): the "never panics, classifies consistently" and
//!   "any string containing a forbidden character is always rejected"
//!   invariants hold across generated inputs, not just the handful of
//!   literals exercised by Tier 1/2.
//!
//! No test reaches into private state — everything exercises the public API
//! (`super::*`, plus `crate::IssueTrackerError`) exactly as `core` and
//! future adapters will.

use super::*;
use crate::http::is_blocked_address;
use crate::IssueTrackerError;
use proptest::prelude::*;

// ---------------------------------------------------------------------------
// Shared test helpers
// ---------------------------------------------------------------------------

/// Generic single-field wrapper used only to give a bare enum (like
/// [`TrackerKind`], which serializes to a plain string) a TOML-legal
/// top-level table shape for round-trip tests. `TrackerProfile` and
/// `TrackerConfig` don't need this — their internally-tagged variants
/// already serialize to a table.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Wrapper<T> {
    /// The wrapped value under test.
    value: T,
}

/// Asserts that `validate_scoping_identifier` accepts `value` for `charset`
/// — shared by every "accepts a valid identifier" test below so the
/// pass/fail criterion (an `Ok(())`) is defined in exactly one place.
fn assert_scoping_identifier_accepted(field_name: &str, value: &str, charset: ScopingCharset) {
    let result = validate_scoping_identifier(field_name, value, charset);
    assert!(
        result.is_ok(),
        "expected {field_name:?}={value:?} to be accepted for {charset:?}, got {result:?}"
    );
}

/// Asserts that `validate_scoping_identifier` rejects `value` for `charset`
/// with exactly `IssueTrackerError::InvalidConfiguration` — shared by every
/// adversarial rejection test below. Also pins the error *variant*: a
/// mis-wired implementation that swaps in `RequestFailed` or
/// `AuthenticationFailed` for a config-shape problem must fail this.
fn assert_scoping_identifier_rejected(field_name: &str, value: &str, charset: ScopingCharset) {
    let result = validate_scoping_identifier(field_name, value, charset);
    match result {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!(
            "expected {field_name:?}={value:?} to be rejected with InvalidConfiguration for \
             {charset:?}, got {other:?}"
        ),
    }
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — TrackerKind
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_kind_variants_are_pairwise_distinct() {
    let variants = [
        TrackerKind::GitHub,
        TrackerKind::AzureDevOps,
        TrackerKind::Jira,
        TrackerKind::GitLab,
        TrackerKind::Linear,
    ];

    for (i, a) in variants.iter().enumerate() {
        for (j, b) in variants.iter().enumerate() {
            if i != j {
                assert_ne!(a, b, "variants at indices {i} and {j} compared equal");
            }
        }
    }
}

#[test]
fn test_tracker_kind_non_github_variant_is_copy() {
    let kind = TrackerKind::AzureDevOps;
    let copied = kind; // fails to compile on the next line if not `Copy`
    assert_eq!(kind, copied);
}

#[test]
fn test_tracker_kind_github_serializes_as_snake_case_literal() {
    let serialized = toml::to_string(&Wrapper {
        value: TrackerKind::GitHub,
    })
    .expect("TrackerKind::GitHub should serialize");
    assert_eq!(serialized.trim(), r#"value = "github""#);
}

#[test]
fn test_tracker_kind_azure_devops_serializes_as_snake_case_literal() {
    let serialized = toml::to_string(&Wrapper {
        value: TrackerKind::AzureDevOps,
    })
    .expect("TrackerKind::AzureDevOps should serialize");
    assert_eq!(serialized.trim(), r#"value = "azure_devops""#);
}

#[test]
fn test_tracker_kind_jira_serializes_as_snake_case_literal() {
    let serialized = toml::to_string(&Wrapper {
        value: TrackerKind::Jira,
    })
    .expect("TrackerKind::Jira should serialize");
    assert_eq!(serialized.trim(), r#"value = "jira""#);
}

#[test]
fn test_tracker_kind_gitlab_serializes_as_snake_case_literal() {
    let serialized = toml::to_string(&Wrapper {
        value: TrackerKind::GitLab,
    })
    .expect("TrackerKind::GitLab should serialize");
    assert_eq!(serialized.trim(), r#"value = "gitlab""#);
}

#[test]
fn test_tracker_kind_linear_serializes_as_snake_case_literal() {
    let serialized = toml::to_string(&Wrapper {
        value: TrackerKind::Linear,
    })
    .expect("TrackerKind::Linear should serialize");
    assert_eq!(serialized.trim(), r#"value = "linear""#);
}

/// Shared by every `test_tracker_kind_*_round_trips_through_toml` test:
/// serializes `kind` wrapped in a single-field table, deserializes it back,
/// and asserts the round trip is lossless.
fn assert_tracker_kind_round_trips(kind: TrackerKind) {
    let serialized = toml::to_string(&Wrapper { value: kind }).expect("should serialize");
    let deserialized: Wrapper<TrackerKind> =
        toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized.value, kind);
}

#[test]
fn test_tracker_kind_github_round_trips_through_toml() {
    assert_tracker_kind_round_trips(TrackerKind::GitHub);
}

#[test]
fn test_tracker_kind_azure_devops_round_trips_through_toml() {
    assert_tracker_kind_round_trips(TrackerKind::AzureDevOps);
}

#[test]
fn test_tracker_kind_jira_round_trips_through_toml() {
    assert_tracker_kind_round_trips(TrackerKind::Jira);
}

#[test]
fn test_tracker_kind_gitlab_round_trips_through_toml() {
    assert_tracker_kind_round_trips(TrackerKind::GitLab);
}

#[test]
fn test_tracker_kind_linear_round_trips_through_toml() {
    assert_tracker_kind_round_trips(TrackerKind::Linear);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — TrackerProfile construction / kind()
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_profile_azure_devops_stores_base_url_and_auth_token_env_verbatim() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://my-ado-server.internal.example.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };

    match profile {
        TrackerProfile::AzureDevOps {
            base_url,
            auth_token_env,
        } => {
            assert_eq!(base_url, "https://my-ado-server.internal.example.com");
            assert_eq!(auth_token_env, "ADO_PAT");
        }
        other => panic!("expected AzureDevOps, got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_jira_stores_base_url_and_auth_token_env_verbatim() {
    let profile = TrackerProfile::Jira {
        base_url: "https://my-team.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };

    match profile {
        TrackerProfile::Jira {
            base_url,
            auth_token_env,
        } => {
            assert_eq!(base_url, "https://my-team.atlassian.net");
            assert_eq!(auth_token_env, "JIRA_API_TOKEN");
        }
        other => panic!("expected Jira, got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_gitlab_stores_base_url_and_auth_token_env_verbatim() {
    let profile = TrackerProfile::GitLab {
        base_url: "https://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };

    match profile {
        TrackerProfile::GitLab {
            base_url,
            auth_token_env,
        } => {
            assert_eq!(base_url, "https://gitlab.example.com");
            assert_eq!(auth_token_env, "GITLAB_TOKEN");
        }
        other => panic!("expected GitLab, got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_linear_stores_auth_token_env_verbatim() {
    let profile = TrackerProfile::Linear {
        auth_token_env: "LINEAR_API_KEY".to_string(),
    };

    match profile {
        TrackerProfile::Linear { auth_token_env } => {
            assert_eq!(auth_token_env, "LINEAR_API_KEY");
        }
        other => panic!("expected Linear, got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_azure_devops_kind_is_azure_devops() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://dev.azure.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };
    assert_eq!(profile.kind(), TrackerKind::AzureDevOps);
}

#[test]
fn test_tracker_profile_jira_kind_is_jira() {
    let profile = TrackerProfile::Jira {
        base_url: "https://my-team.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    assert_eq!(profile.kind(), TrackerKind::Jira);
}

#[test]
fn test_tracker_profile_gitlab_kind_is_gitlab() {
    let profile = TrackerProfile::GitLab {
        base_url: "https://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };
    assert_eq!(profile.kind(), TrackerKind::GitLab);
}

#[test]
fn test_tracker_profile_linear_kind_is_linear() {
    let profile = TrackerProfile::Linear {
        auth_token_env: "LINEAR_API_KEY".to_string(),
    };
    assert_eq!(profile.kind(), TrackerKind::Linear);
}

// ── TrackerConfig::kind() ─────────────────────────────────────────────────
//
// Direct, per-variant coverage of `TrackerConfig::kind()` (Task 6.0),
// mirroring the `TrackerProfile::kind()` tests above. This method has no
// viable `cargo-mutants` mutant of its own (the only generated mutant --
// replacing the whole function body with `Default::default()` -- fails to
// compile because `TrackerKind` does not derive `Default`), so these tests
// are the only thing standing between the match arms below and a silent
// mis-mapping (e.g. `Jira` resolving to `TrackerKind::GitLab`). Without
// them, a swapped arm would only be caught indirectly -- and only for some
// variant pairs -- by `merge_warden_core::config::validate_tracker_configuration`'s
// tests in a different crate.
#[test]
fn test_tracker_config_github_kind_is_github() {
    assert_eq!(TrackerConfig::GitHub.kind(), TrackerKind::GitHub);
}

#[test]
fn test_tracker_config_github_repository_kind_is_github() {
    let config = TrackerConfig::GitHubRepository {
        owner: "octo-org".to_string(),
        repo: "octo-repo".to_string(),
    };
    assert_eq!(config.kind(), TrackerKind::GitHub);
}

#[test]
fn test_tracker_config_azure_devops_kind_is_azure_devops() {
    let config = TrackerConfig::AzureDevOps {
        profile: "ado-prod".to_string(),
        organization: "my-org".to_string(),
        project: "my-project".to_string(),
    };
    assert_eq!(config.kind(), TrackerKind::AzureDevOps);
}

#[test]
fn test_tracker_config_jira_kind_is_jira() {
    let config = TrackerConfig::Jira {
        profile: "jira-prod".to_string(),
        project_key: "PROJ".to_string(),
    };
    assert_eq!(config.kind(), TrackerKind::Jira);
}

#[test]
fn test_tracker_config_gitlab_kind_is_gitlab() {
    let config = TrackerConfig::GitLab {
        profile: "gitlab-prod".to_string(),
        project_path: "group/project".to_string(),
    };
    assert_eq!(config.kind(), TrackerKind::GitLab);
}

#[test]
fn test_tracker_config_linear_kind_is_linear() {
    let config = TrackerConfig::Linear {
        profile: "linear-prod".to_string(),
        team_key: "ENG".to_string(),
    };
    assert_eq!(config.kind(), TrackerKind::Linear);
}

#[test]
fn test_tracker_config_kind_variants_are_pairwise_distinct_except_github_aliases() {
    // `GitHub` and `GitHubRepository` are the one intentional alias pair
    // (both resolve to `TrackerKind::GitHub`); every other pair of variants
    // must resolve to a different kind, or `validate_profile_kind` could
    // accept a profile defined for the wrong tracker.
    let azure = TrackerConfig::AzureDevOps {
        profile: "p".to_string(),
        organization: "o".to_string(),
        project: "p".to_string(),
    };
    let jira = TrackerConfig::Jira {
        profile: "p".to_string(),
        project_key: "K".to_string(),
    };
    let gitlab = TrackerConfig::GitLab {
        profile: "p".to_string(),
        project_path: "g/p".to_string(),
    };
    let linear = TrackerConfig::Linear {
        profile: "p".to_string(),
        team_key: "K".to_string(),
    };

    let kinds = [azure.kind(), jira.kind(), gitlab.kind(), linear.kind()];
    for (i, a) in kinds.iter().enumerate() {
        for (j, b) in kinds.iter().enumerate() {
            if i != j {
                assert_ne!(
                    a, b,
                    "variants at index {i} and {j} resolved to the same kind {a:?}"
                );
            }
        }
    }
}

#[test]
fn test_tracker_profile_azure_devops_serializes_kind_tag_as_azure_devops_not_azure_dev_ops() {
    // Pins the literal wire value against naive `snake_case` word-splitting
    // of `AzureDevOps` (which would otherwise produce `"azure_dev_ops"`).
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://dev.azure.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };
    let serialized = toml::to_string(&profile).expect("should serialize");
    assert!(
        serialized.starts_with("kind = \"azure_devops\""),
        "expected kind tag to be \"azure_devops\", got: {serialized:?}"
    );
}

#[test]
fn test_tracker_profile_gitlab_serializes_kind_tag_as_gitlab_not_git_lab() {
    // Pins the literal wire value against naive `snake_case` word-splitting
    // of `GitLab` (which would otherwise produce `"git_lab"`).
    let profile = TrackerProfile::GitLab {
        base_url: "https://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };
    let serialized = toml::to_string(&profile).expect("should serialize");
    assert!(
        serialized.starts_with("kind = \"gitlab\""),
        "expected kind tag to be \"gitlab\", got: {serialized:?}"
    );
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — TrackerProfile TOML round trip / samples
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_profile_azure_devops_round_trips_through_toml() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://my-ado-server.internal.example.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };

    let serialized = toml::to_string(&profile).expect("should serialize");
    let deserialized: TrackerProfile = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, profile);
}

#[test]
fn test_tracker_profile_jira_round_trips_through_toml() {
    let profile = TrackerProfile::Jira {
        base_url: "https://my-team.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };

    let serialized = toml::to_string(&profile).expect("should serialize");
    let deserialized: TrackerProfile = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, profile);
}

#[test]
fn test_tracker_profile_gitlab_round_trips_through_toml() {
    let profile = TrackerProfile::GitLab {
        base_url: "https://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };

    let serialized = toml::to_string(&profile).expect("should serialize");
    let deserialized: TrackerProfile = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, profile);
}

#[test]
fn test_tracker_profile_linear_round_trips_through_toml() {
    let profile = TrackerProfile::Linear {
        auth_token_env: "LINEAR_API_KEY".to_string(),
    };

    let serialized = toml::to_string(&profile).expect("should serialize");
    let deserialized: TrackerProfile = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, profile);
}

#[test]
fn test_tracker_profile_deserializes_jira_sample_from_spec_section_3_6() {
    let toml_input = r#"
kind = "jira"
base_url = "https://my-team.atlassian.net"
auth_token_env = "JIRA_API_TOKEN"
"#;

    let profile: TrackerProfile = toml::from_str(toml_input).expect("should deserialize sample");
    assert_eq!(
        profile,
        TrackerProfile::Jira {
            base_url: "https://my-team.atlassian.net".to_string(),
            auth_token_env: "JIRA_API_TOKEN".to_string(),
        }
    );
}

#[test]
fn test_tracker_profile_deserializes_azure_devops_sample_from_spec_section_3_6() {
    let toml_input = r#"
kind = "azure_devops"
base_url = "https://my-ado-server.internal.example.com"
auth_token_env = "ADO_PAT"
"#;

    let profile: TrackerProfile = toml::from_str(toml_input).expect("should deserialize sample");
    assert_eq!(
        profile,
        TrackerProfile::AzureDevOps {
            base_url: "https://my-ado-server.internal.example.com".to_string(),
            auth_token_env: "ADO_PAT".to_string(),
        }
    );
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — TrackerConfig construction / default
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_config_default_is_github() {
    assert_eq!(TrackerConfig::default(), TrackerConfig::GitHub);
}

#[test]
fn test_tracker_config_github_repository_stores_owner_and_repo_verbatim() {
    let config = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };

    match config {
        TrackerConfig::GitHubRepository { owner, repo } => {
            assert_eq!(owner, "octocat");
            assert_eq!(repo, "hello-world");
        }
        other => panic!("expected GitHubRepository, got {other:?}"),
    }
}

#[test]
fn test_tracker_config_azure_devops_stores_profile_organization_project_verbatim() {
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    match config {
        TrackerConfig::AzureDevOps {
            profile,
            organization,
            project,
        } => {
            assert_eq!(profile, "ado_internal");
            assert_eq!(organization, "my-collection");
            assert_eq!(project, "MyProject");
        }
        other => panic!("expected AzureDevOps, got {other:?}"),
    }
}

#[test]
fn test_tracker_config_jira_stores_profile_and_project_key_verbatim() {
    let config = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };

    match config {
        TrackerConfig::Jira {
            profile,
            project_key,
        } => {
            assert_eq!(profile, "jira_support");
            assert_eq!(project_key, "PROJ");
        }
        other => panic!("expected Jira, got {other:?}"),
    }
}

#[test]
fn test_tracker_config_gitlab_stores_profile_and_project_path_verbatim() {
    let config = TrackerConfig::GitLab {
        profile: "gitlab_internal".to_string(),
        project_path: "group/project".to_string(),
    };

    match config {
        TrackerConfig::GitLab {
            profile,
            project_path,
        } => {
            assert_eq!(profile, "gitlab_internal");
            assert_eq!(project_path, "group/project");
        }
        other => panic!("expected GitLab, got {other:?}"),
    }
}

#[test]
fn test_tracker_config_linear_stores_profile_and_team_key_verbatim() {
    let config = TrackerConfig::Linear {
        profile: "linear_internal".to_string(),
        team_key: "ENG".to_string(),
    };

    match config {
        TrackerConfig::Linear { profile, team_key } => {
            assert_eq!(profile, "linear_internal");
            assert_eq!(team_key, "ENG");
        }
        other => panic!("expected Linear, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — TrackerConfig TOML round trip / sample
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_config_github_round_trips_through_toml() {
    let config = TrackerConfig::GitHub;
    let serialized = toml::to_string(&config).expect("should serialize");
    let deserialized: TrackerConfig = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, config);
}

#[test]
fn test_tracker_config_github_repository_round_trips_through_toml() {
    let config = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    let deserialized: TrackerConfig = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, config);
}

#[test]
fn test_tracker_config_github_serializes_kind_tag_as_github_not_git_hub() {
    // A round trip alone cannot catch a consistently-wrong rename (the same
    // wrong string would serialize and deserialize symmetrically); this
    // pins the literal wire value against naive `snake_case` word-splitting
    // of `GitHub` (which would otherwise produce `"git_hub"`).
    let serialized = toml::to_string(&TrackerConfig::GitHub).expect("should serialize");
    assert_eq!(serialized.trim(), r#"kind = "github""#);
}

#[test]
fn test_tracker_config_github_repository_serializes_kind_tag_as_github_repository() {
    let config = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    assert!(
        serialized.starts_with("kind = \"github_repository\""),
        "expected kind tag to be \"github_repository\", got: {serialized:?}"
    );
}

#[test]
fn test_tracker_config_azure_devops_round_trips_through_toml() {
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    let deserialized: TrackerConfig = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, config);
}

#[test]
fn test_tracker_config_azure_devops_serializes_kind_tag_as_azure_devops() {
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    assert!(
        serialized.starts_with("kind = \"azure_devops\""),
        "expected kind tag to be \"azure_devops\", got: {serialized:?}"
    );
}

#[test]
fn test_tracker_config_jira_round_trips_through_toml() {
    let config = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    let deserialized: TrackerConfig = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, config);
}

#[test]
fn test_tracker_config_gitlab_round_trips_through_toml() {
    let config = TrackerConfig::GitLab {
        profile: "gitlab_internal".to_string(),
        project_path: "group/project".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    let deserialized: TrackerConfig = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, config);
}

#[test]
fn test_tracker_config_gitlab_serializes_kind_tag_as_gitlab() {
    let config = TrackerConfig::GitLab {
        profile: "gitlab_internal".to_string(),
        project_path: "group/project".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    assert!(
        serialized.starts_with("kind = \"gitlab\""),
        "expected kind tag to be \"gitlab\", got: {serialized:?}"
    );
}

#[test]
fn test_tracker_config_linear_round_trips_through_toml() {
    let config = TrackerConfig::Linear {
        profile: "linear_internal".to_string(),
        team_key: "ENG".to_string(),
    };
    let serialized = toml::to_string(&config).expect("should serialize");
    let deserialized: TrackerConfig = toml::from_str(&serialized).expect("should deserialize");
    assert_eq!(deserialized, config);
}

#[test]
fn test_tracker_config_deserializes_azure_devops_sample_from_spec_section_3_6() {
    let toml_input = r#"
kind = "azure_devops"
profile = "ado_internal"
organization = "my-collection"
project = "MyProject"
"#;

    let config: TrackerConfig = toml::from_str(toml_input).expect("should deserialize sample");
    assert_eq!(
        config,
        TrackerConfig::AzureDevOps {
            profile: "ado_internal".to_string(),
            organization: "my-collection".to_string(),
            project: "MyProject".to_string(),
        }
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — equality is field- and variant-sensitive
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_config_github_repository_equality_requires_same_owner() {
    let a = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };
    let b = TrackerConfig::GitHubRepository {
        owner: "other-owner".to_string(),
        repo: "hello-world".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_github_repository_equality_requires_same_repo() {
    let a = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "hello-world".to_string(),
    };
    let b = TrackerConfig::GitHubRepository {
        owner: "octocat".to_string(),
        repo: "other-repo".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_azure_devops_equality_requires_same_profile() {
    let a = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };
    let b = TrackerConfig::AzureDevOps {
        profile: "other_profile".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_azure_devops_equality_requires_same_organization() {
    let a = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };
    let b = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "other-collection".to_string(),
        project: "MyProject".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_azure_devops_equality_requires_same_project() {
    let a = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };
    let b = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "OtherProject".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_jira_equality_requires_same_project_key() {
    let a = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };
    let b = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "OTHER".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_gitlab_equality_requires_same_project_path() {
    let a = TrackerConfig::GitLab {
        profile: "gitlab_internal".to_string(),
        project_path: "group/project".to_string(),
    };
    let b = TrackerConfig::GitLab {
        profile: "gitlab_internal".to_string(),
        project_path: "group/other-project".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_linear_equality_requires_same_team_key() {
    let a = TrackerConfig::Linear {
        profile: "linear_internal".to_string(),
        team_key: "ENG".to_string(),
    };
    let b = TrackerConfig::Linear {
        profile: "linear_internal".to_string(),
        team_key: "OPS".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_config_different_kinds_with_same_profile_name_are_never_equal() {
    // A naive implementation that only compares shared field values (e.g. by
    // flattening to a tuple) rather than deriving `PartialEq` over the full
    // tagged enum could conflate these two distinct kinds.
    let jira = TrackerConfig::Jira {
        profile: "shared_profile_name".to_string(),
        project_key: "PROJ".to_string(),
    };
    let linear = TrackerConfig::Linear {
        profile: "shared_profile_name".to_string(),
        team_key: "PROJ".to_string(),
    };
    assert_ne!(jira, linear);
}

#[test]
fn test_tracker_profile_equality_requires_same_base_url() {
    let a = TrackerProfile::Jira {
        base_url: "https://a.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    let b = TrackerProfile::Jira {
        base_url: "https://b.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_profile_equality_requires_same_auth_token_env() {
    let a = TrackerProfile::Jira {
        base_url: "https://a.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    let b = TrackerProfile::Jira {
        base_url: "https://a.atlassian.net".to_string(),
        auth_token_env: "OTHER_TOKEN".to_string(),
    };
    assert_ne!(a, b);
}

#[test]
fn test_tracker_profile_different_kinds_with_same_auth_token_env_are_never_equal() {
    let gitlab = TrackerProfile::GitLab {
        base_url: "https://gitlab.example.com".to_string(),
        auth_token_env: "SHARED_TOKEN_NAME".to_string(),
    };
    let linear = TrackerProfile::Linear {
        auth_token_env: "SHARED_TOKEN_NAME".to_string(),
    };
    assert_ne!(gitlab, linear);
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — TrackerProfile::validate (HTTPS-only check, §6.1)
// ---------------------------------------------------------------------------
//
// Decision: this task implements the HTTPS-only check *in this crate*, as
// `TrackerProfile::validate`, because the acceptance criteria for 4.4 ask for
// "some validation path" to reject a non-`https://` `base_url`, and that
// check is intrinsic to `TrackerProfile` regardless of which caller invokes
// it. Looping this method eagerly over every
// `ApplicationDefaults.tracker_profiles` entry at server startup remains
// Task 6.7's job (that type lives in `crates/core`).

#[test]
fn test_tracker_profile_azure_devops_with_https_base_url_is_valid() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://dev.azure.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };
    assert!(profile.validate().is_ok());
}

#[test]
fn test_tracker_profile_azure_devops_with_http_base_url_is_rejected() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "http://dev.azure.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };
    assert!(profile.validate().is_err());
}

#[test]
fn test_tracker_profile_jira_with_http_base_url_is_rejected() {
    let profile = TrackerProfile::Jira {
        base_url: "http://my-team.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    assert!(profile.validate().is_err());
}

#[test]
fn test_tracker_profile_gitlab_with_http_base_url_is_rejected() {
    let profile = TrackerProfile::GitLab {
        base_url: "http://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };
    assert!(profile.validate().is_err());
}

#[test]
fn test_tracker_profile_linear_is_always_valid_regardless_of_auth_token_env() {
    // Linear has no `base_url` field at all (enforced at the type level), so
    // there is nothing for the HTTPS check to reject.
    let profile = TrackerProfile::Linear {
        auth_token_env: "anything at all, even garbage".to_string(),
    };
    assert!(profile.validate().is_ok());
}

#[test]
fn test_tracker_profile_rejects_base_url_with_no_scheme() {
    let profile = TrackerProfile::Jira {
        base_url: "my-team.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    assert!(profile.validate().is_err());
}

#[test]
fn test_tracker_profile_rejects_base_url_using_ftp_scheme() {
    let profile = TrackerProfile::GitLab {
        base_url: "ftp://gitlab.example.com".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };
    assert!(profile.validate().is_err());
}

#[test]
fn test_tracker_profile_validate_error_is_invalid_configuration_variant() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "http://dev.azure.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };
    match profile.validate() {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// IP-literal `base_url` must not bypass DNS-rebinding-safe IP blocking
// ---------------------------------------------------------------------------
//
// `TrackerProfile::validate`'s `https://` string check says nothing about
// *what* follows the scheme. `crate::http::HardenedResolver` only runs when
// `reqwest` actually needs to resolve a *hostname* — an IP-literal `base_url`
// (e.g. `https://169.254.169.254/`) is never resolved at all, since the
// literal address IS the connection target, so the resolver's
// `is_blocked_address` filter never gets a chance to run. `validate()` must
// independently reject a `base_url` whose host is already a blocked IP
// literal, closing this gap at config-validation time rather than relying
// solely on the resolver (defense-in-depth is layered the other direction
// too: `build_hardened_client` re-checks this at client-construction time).
// Found via automated PR review of #384.

#[test]
fn test_tracker_profile_validate_rejects_loopback_ipv4_literal_base_url() {
    let profile = TrackerProfile::Jira {
        base_url: "https://127.0.0.1".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    match profile.validate() {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_validate_rejects_cloud_metadata_ipv4_literal_base_url() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "https://169.254.169.254".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };
    match profile.validate() {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_validate_rejects_private_ipv4_literal_base_url_with_port() {
    let profile = TrackerProfile::GitLab {
        base_url: "https://10.0.0.5:8443".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };
    match profile.validate() {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_validate_rejects_loopback_ipv6_literal_base_url() {
    let profile = TrackerProfile::Jira {
        base_url: "https://[::1]".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    match profile.validate() {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

#[test]
fn test_tracker_profile_validate_accepts_public_ipv4_literal_base_url() {
    // Confirms the fix doesn't overcorrect: an IP literal is only rejected
    // when it is itself blocked, not merely for being a literal rather than
    // a hostname (an operator may legitimately point a profile at a public
    // IP address, e.g. for an on-prem server with no DNS entry).
    let profile = TrackerProfile::GitLab {
        base_url: "https://8.8.8.8".to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    };
    assert!(profile.validate().is_ok());
}

#[test]
fn test_tracker_profile_validate_accepts_ordinary_hostname_base_url() {
    // Confirms the fix doesn't accidentally try to parse/reject a normal
    // hostname as if it were an IP literal.
    let profile = TrackerProfile::Jira {
        base_url: "https://my-team.atlassian.net".to_string(),
        auth_token_env: "JIRA_API_TOKEN".to_string(),
    };
    assert!(profile.validate().is_ok());
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — validate_scoping_identifier: organization
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_organization_accepts_valid_value() {
    assert_scoping_identifier_accepted(
        "organization",
        "my-collection.v2_1",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_at_sign() {
    assert_scoping_identifier_rejected(
        "organization",
        "@",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_at_sign_embedded_in_otherwise_valid_value()
{
    assert_scoping_identifier_rejected(
        "organization",
        "my-collection@evil.example.com",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_colon() {
    assert_scoping_identifier_rejected(
        "organization",
        ":",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_scheme_delimiter() {
    assert_scoping_identifier_rejected(
        "organization",
        "https://evil.example.com",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_bare_double_slash() {
    assert_scoping_identifier_rejected(
        "organization",
        "//evil.example.com",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_whitespace() {
    assert_scoping_identifier_rejected(
        "organization",
        "my collection",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_organization_rejects_empty_string() {
    assert_scoping_identifier_rejected(
        "organization",
        "",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — validate_scoping_identifier: project (Azure DevOps)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_project_accepts_valid_value() {
    assert_scoping_identifier_accepted(
        "project",
        "MyProject",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_project_rejects_at_sign() {
    assert_scoping_identifier_rejected(
        "project",
        "MyProject@evil",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_project_rejects_colon() {
    assert_scoping_identifier_rejected(
        "project",
        "MyProject:8080",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_project_rejects_scheme_delimiter() {
    assert_scoping_identifier_rejected(
        "project",
        "http://evil.example.com",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_project_rejects_bare_double_slash() {
    assert_scoping_identifier_rejected(
        "project",
        "MyProject//evil",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_project_rejects_whitespace() {
    assert_scoping_identifier_rejected(
        "project",
        "\tMyProject",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

#[test]
fn test_validate_scoping_identifier_project_rejects_empty_string() {
    assert_scoping_identifier_rejected(
        "project",
        "",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — validate_scoping_identifier: project_key (Jira)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_project_key_accepts_valid_value() {
    assert_scoping_identifier_accepted(
        "project_key",
        "PROJ_1",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_at_sign() {
    assert_scoping_identifier_rejected(
        "project_key",
        "PROJ@evil",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_colon() {
    assert_scoping_identifier_rejected(
        "project_key",
        "PROJ:8080",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_scheme_delimiter() {
    assert_scoping_identifier_rejected(
        "project_key",
        "https://evil.example.com",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_bare_double_slash() {
    assert_scoping_identifier_rejected(
        "project_key",
        "PROJ//evil",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_whitespace() {
    assert_scoping_identifier_rejected(
        "project_key",
        "PROJ 1",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_empty_string() {
    assert_scoping_identifier_rejected(
        "project_key",
        "",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_project_key_rejects_dot() {
    // `project_key`'s permitted charset excludes `.` (unlike the Azure
    // DevOps `organization`/`project` charset) — a validator that reused the
    // wrong charset table for Jira would let this through.
    assert_scoping_identifier_rejected(
        "project_key",
        "PROJ.1",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — validate_scoping_identifier: team_key (Linear)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_team_key_accepts_valid_value() {
    assert_scoping_identifier_accepted(
        "team_key",
        "ENG_team-1",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_at_sign() {
    assert_scoping_identifier_rejected(
        "team_key",
        "ENG@evil",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_at_sign_embedded_in_otherwise_valid_value() {
    assert_scoping_identifier_rejected(
        "team_key",
        "ENG-team@evil.example.com",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_colon() {
    assert_scoping_identifier_rejected(
        "team_key",
        "ENG:8080",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_scheme_delimiter() {
    assert_scoping_identifier_rejected(
        "team_key",
        "https://evil.example.com",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_bare_double_slash() {
    assert_scoping_identifier_rejected(
        "team_key",
        "ENG//evil",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_whitespace() {
    assert_scoping_identifier_rejected(
        "team_key",
        "ENG team",
        ScopingCharset::AlphanumericDashUnderscore,
    );
}

#[test]
fn test_validate_scoping_identifier_team_key_rejects_empty_string() {
    assert_scoping_identifier_rejected("team_key", "", ScopingCharset::AlphanumericDashUnderscore);
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — validate_scoping_identifier: project_path (GitLab)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_project_path_accepts_group_slash_project() {
    assert_scoping_identifier_accepted(
        "project_path",
        "group/project",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_accepts_group_slash_subgroup_slash_project() {
    assert_scoping_identifier_accepted(
        "project_path",
        "group/subgroup/project",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_accepts_dot_dash_underscore_within_segment() {
    assert_scoping_identifier_accepted(
        "project_path",
        "my-group.v2/my_project.name",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_at_sign() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group/project@evil",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_colon() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group/project:8080",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_scheme_delimiter() {
    assert_scoping_identifier_rejected(
        "project_path",
        "https://evil.example.com/group/project",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_bare_double_slash_within_path() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group//project",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_whitespace() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group/my project",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_empty_string() {
    assert_scoping_identifier_rejected("project_path", "", ScopingCharset::PathSegments);
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_leading_slash() {
    assert_scoping_identifier_rejected(
        "project_path",
        "/group/project",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_trailing_slash() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group/project/",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_single_segment_without_group() {
    // A bare project name with no namespace/group segment does not match
    // GitLab's required `group[/subgroup]/project` shape.
    assert_scoping_identifier_rejected("project_path", "project", ScopingCharset::PathSegments);
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — validate_scoping_identifier: project_path dot-segment
// traversal (security gap: `.`/`..` are permitted *characters* in the
// PathSegments charset, but a whole `.` or `..` *segment* changes the
// effective GitLab API request target once the adapter concatenates
// `project_path` into a URL — §3.5's own stated rationale for this
// validator existing at all. `reject_invalid_path_segment_structure`
// currently only checks segment count and emptiness, so these must fail
// against the unfixed implementation.)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_project_path_rejects_double_dot_traversal_segments() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group/../../secret",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_single_dot_segment() {
    assert_scoping_identifier_rejected("project_path", "a/./b", ScopingCharset::PathSegments);
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_leading_double_dot_segment() {
    assert_scoping_identifier_rejected(
        "project_path",
        "../etc/passwd",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_rejects_trailing_double_dot_segment() {
    assert_scoping_identifier_rejected(
        "project_path",
        "group/subgroup/..",
        ScopingCharset::PathSegments,
    );
}

#[test]
fn test_validate_scoping_identifier_project_path_accepts_literal_dot_within_segment_name() {
    // The charset table explicitly permits `.` as a *character* — only a
    // whole `.`/`..` *segment* is the traversal hazard. A fix that
    // overcorrects by rejecting any segment containing `.` anywhere would
    // break legitimate dotted group/project names and must fail this test.
    assert_scoping_identifier_accepted(
        "project_path",
        "my.group/my.project",
        ScopingCharset::PathSegments,
    );
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial — error variant / diagnosability
// ---------------------------------------------------------------------------

#[test]
fn test_validate_scoping_identifier_rejection_is_invalid_configuration_variant() {
    match validate_scoping_identifier(
        "organization",
        "@",
        ScopingCharset::AlphanumericDashUnderscoreDot,
    ) {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

#[test]
fn test_validate_scoping_identifier_error_message_names_field() {
    let error = validate_scoping_identifier(
        "project_key",
        "bad key",
        ScopingCharset::AlphanumericDashUnderscore,
    )
    .expect_err("whitespace must be rejected");

    let message = error.to_string();
    assert!(
        message.contains("project_key"),
        "expected error message to name the offending field, got {message:?}"
    );
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

/// Any arbitrary printable-ASCII string, run against any of the three
/// charset shapes, must return without panicking. A stub or a careless
/// indexing implementation (e.g. assuming ASCII-only `char` boundaries, or
/// slicing on a non-UTF-8-safe byte offset) could panic on crafted input;
/// this guards against that regardless of what the eventual GREEN
/// implementation looks like internally.
fn arbitrary_charset() -> impl Strategy<Value = ScopingCharset> {
    prop_oneof![
        Just(ScopingCharset::AlphanumericDashUnderscoreDot),
        Just(ScopingCharset::AlphanumericDashUnderscore),
        Just(ScopingCharset::PathSegments),
    ]
}

proptest! {
    #[test]
    fn test_validate_scoping_identifier_never_panics_on_arbitrary_ascii_input(
        value in "[\\x00-\\x7f]{0,64}",
        charset in arbitrary_charset(),
    ) {
        let _ = validate_scoping_identifier("field", &value, charset);
    }

    /// Calling the validator twice with the same input and charset must
    /// produce the same Ok/Err classification both times — guards against
    /// any hidden non-determinism (e.g. reading ambient state).
    #[test]
    fn test_validate_scoping_identifier_is_deterministic_for_arbitrary_input(
        value in "[\\x00-\\x7f]{0,64}",
        charset in arbitrary_charset(),
    ) {
        let first = validate_scoping_identifier("field", &value, charset).is_ok();
        let second = validate_scoping_identifier("field", &value, charset).is_ok();
        prop_assert_eq!(first, second);
    }

    /// Any string containing `@` anywhere must be rejected, regardless of
    /// which charset shape is selected — `@` is outside every permitted
    /// charset table in §3.5.
    #[test]
    fn test_validate_scoping_identifier_rejects_any_string_containing_at_sign(
        prefix in "[A-Za-z0-9]{0,8}",
        suffix in "[A-Za-z0-9]{0,8}",
        charset in arbitrary_charset(),
    ) {
        let value = format!("{prefix}@{suffix}");
        let result = validate_scoping_identifier("field", &value, charset);
        prop_assert!(result.is_err());
    }

    /// Any string containing `:` anywhere must be rejected, regardless of
    /// which charset shape is selected.
    #[test]
    fn test_validate_scoping_identifier_rejects_any_string_containing_colon(
        prefix in "[A-Za-z0-9]{0,8}",
        suffix in "[A-Za-z0-9]{0,8}",
        charset in arbitrary_charset(),
    ) {
        let value = format!("{prefix}:{suffix}");
        let result = validate_scoping_identifier("field", &value, charset);
        prop_assert!(result.is_err());
    }

    /// Any string containing an ASCII space anywhere must be rejected,
    /// regardless of which charset shape is selected.
    #[test]
    fn test_validate_scoping_identifier_rejects_any_string_containing_whitespace(
        prefix in "[A-Za-z0-9]{0,8}",
        suffix in "[A-Za-z0-9]{0,8}",
        charset in arbitrary_charset(),
    ) {
        let value = format!("{prefix} {suffix}");
        let result = validate_scoping_identifier("field", &value, charset);
        prop_assert!(result.is_err());
    }

    /// Any non-empty string composed purely of characters permitted by the
    /// [`ScopingCharset::AlphanumericDashUnderscoreDot`] charset must be
    /// accepted — guards against an over-eager implementation that rejects
    /// valid input (e.g. a charset check with an off-by-one range).
    #[test]
    fn test_validate_scoping_identifier_accepts_any_nonempty_alphanumeric_dash_underscore_dot_value(
        value in "[A-Za-z0-9][A-Za-z0-9\\-_.]{0,31}",
    ) {
        let result = validate_scoping_identifier(
            "field",
            &value,
            ScopingCharset::AlphanumericDashUnderscoreDot,
        );
        prop_assert!(result.is_ok());
    }

    /// Same acceptance invariant as above, for
    /// [`ScopingCharset::AlphanumericDashUnderscore`].
    #[test]
    fn test_validate_scoping_identifier_accepts_any_nonempty_alphanumeric_dash_underscore_value(
        value in "[A-Za-z0-9][A-Za-z0-9\\-_]{0,31}",
    ) {
        let result = validate_scoping_identifier(
            "field",
            &value,
            ScopingCharset::AlphanumericDashUnderscore,
        );
        prop_assert!(result.is_ok());
    }

    /// Any two or more non-empty, charset-valid segments joined by `/` must
    /// be accepted for [`ScopingCharset::PathSegments`] — the generated path
    /// is built from pieces that are individually guaranteed charset-valid,
    /// so only the join structure is under test here.
    #[test]
    fn test_validate_scoping_identifier_project_path_accepts_any_segments_joined_by_slash(
        segments in proptest::collection::vec("[A-Za-z0-9][A-Za-z0-9\\-_.]{0,15}", 2..5),
    ) {
        let value = segments.join("/");
        let result = validate_scoping_identifier("project_path", &value, ScopingCharset::PathSegments);
        prop_assert!(result.is_ok());
    }

    /// Prepending or appending a `/` to an otherwise-valid `project_path`
    /// must always flip the result to `Err` — guards against a segment
    /// splitter that silently drops leading/trailing empty segments instead
    /// of treating them as invalid.
    #[test]
    fn test_validate_scoping_identifier_project_path_rejects_leading_or_trailing_slash_variant(
        segments in proptest::collection::vec("[A-Za-z0-9][A-Za-z0-9\\-_.]{0,15}", 2..5),
        leading in any::<bool>(),
    ) {
        let base = segments.join("/");
        let value = if leading { format!("/{base}") } else { format!("{base}/") };
        let result = validate_scoping_identifier("project_path", &value, ScopingCharset::PathSegments);
        prop_assert!(result.is_err());
    }

    /// Any `project_path` containing a literal `.` or `..` segment anywhere
    /// among its `/`-separated parts must always be rejected, regardless of
    /// how many other (individually charset-valid) segments surround it or
    /// where it is positioned — a `.`/`..` segment can redirect the
    /// effective GitLab API request target once the adapter concatenates
    /// `project_path` into a URL (§3.5). This must fail against an
    /// implementation that only checks segment count/emptiness and ignores
    /// segment *content*.
    #[test]
    fn test_validate_scoping_identifier_project_path_rejects_any_value_containing_a_dot_segment(
        other_segments in proptest::collection::vec("[A-Za-z0-9][A-Za-z0-9\\-_.]{0,15}", 1..4),
        dot_segment in prop_oneof![Just(".".to_string()), Just("..".to_string())],
        insert_at in 0usize..4,
    ) {
        let mut segments = other_segments;
        let index = insert_at.min(segments.len());
        segments.insert(index, dot_segment);
        let value = segments.join("/");
        let result = validate_scoping_identifier("project_path", &value, ScopingCharset::PathSegments);
        prop_assert!(result.is_err());
    }

    /// Any `base_url` that does not start with `https://` must be rejected
    /// by [`TrackerProfile::validate`] for a self-hostable tracker kind —
    /// not just the small set of literal examples exercised above.
    #[test]
    fn test_tracker_profile_validate_rejects_any_non_https_base_url(
        base_url in "[A-Za-z0-9./:-]{0,32}",
    ) {
        prop_assume!(!base_url.starts_with("https://"));
        let profile = TrackerProfile::AzureDevOps {
            base_url,
            auth_token_env: "ADO_PAT".to_string(),
        };
        prop_assert!(profile.validate().is_err());
    }

    /// Any `base_url` that does start with `https://` must be accepted by
    /// [`TrackerProfile::validate`] for a self-hostable tracker kind --
    /// *unless* the generated `rest` happens to produce either (a) a string
    /// that is not a well-formed URL at all (e.g. the empty-host case
    /// `"https://"`, which `url::Url::parse` itself rejects with
    /// `EmptyHost`), or (b) an IP-literal host inside a blocked range
    /// (loopback/private/link-local/etc.), which the IP-literal-blocking fix
    /// added below correctly rejects. The charset here (`[A-Za-z0-9./-]`)
    /// can in principle generate an IP-shaped string like `"127.0.0.1"` from
    /// digits and dots alone, or an empty string, so both must be excluded
    /// rather than asserted to pass -- a stale property predating that fix,
    /// same pattern as other "generator can legitimately produce the
    /// now-correctly-rejected shape" corrections already made elsewhere in
    /// this crate's test suite.
    #[test]
    fn test_tracker_profile_validate_accepts_any_https_base_url(
        rest in "[A-Za-z0-9./-]{0,32}",
    ) {
        let base_url = format!("https://{rest}");
        let parsed = reqwest::Url::parse(&base_url).ok();
        let host = parsed.as_ref().and_then(|u| u.host().map(|h| h.to_owned()));
        prop_assume!(host.is_some());
        let is_blocked_ip_literal = host.is_some_and(|host| match host {
            url::Host::Ipv4(ip) => is_blocked_address(std::net::IpAddr::V4(ip)),
            url::Host::Ipv6(ip) => is_blocked_address(std::net::IpAddr::V6(ip)),
            url::Host::Domain(_) => false,
        });
        prop_assume!(!is_blocked_ip_literal);
        let profile = TrackerProfile::Jira {
            base_url,
            auth_token_env: "JIRA_API_TOKEN".to_string(),
        };
        prop_assert!(profile.validate().is_ok());
    }
}
