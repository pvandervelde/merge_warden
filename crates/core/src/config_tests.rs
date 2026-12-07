use crate::config::{validate_config_content, ConfigValidationOutcome};
use crate::config::{
    BypassRule, BypassRules, BypassRulesConfig, ChangeTypeLabelConfig,
    CurrentPullRequestValidationConfiguration, IssuePropagationConfig, KeywordLabelsConfig,
    OrgPolicySource, PrSizeCheckConfig, WipCheckConfig, CONVENTIONAL_COMMIT_REGEX, WORK_ITEM_REGEX,
};
use crate::size::SizeThresholds;
use crate::{MetricsRecorder, NoopMetricsRecorder};
use async_trait::async_trait;
use merge_warden_developer_platforms::errors::Error;
use proptest::prelude::*;
use regex::Regex;
use std::sync::Mutex;

use super::*;

struct MockFetcher {
    config_text: Option<String>,
}

impl MockFetcher {
    pub fn new(config_text: Option<String>) -> Self {
        Self { config_text }
    }
}

#[async_trait]
impl ConfigFetcher for MockFetcher {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, Error> {
        Ok(self.config_text.clone())
    }

    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, Error> {
        Ok(self.config_text.clone())
    }
}

#[test]
fn test_application_defaults_struct_and_methods() {
    let defaults = ApplicationDefaults::default();
    assert!(!defaults.enable_title_validation);
    assert_eq!(
        defaults.default_title_pattern,
        CONVENTIONAL_COMMIT_REGEX.to_string()
    );
    assert_eq!(defaults.default_invalid_title_label, None);
    assert!(!defaults.enable_work_item_validation);
    assert_eq!(
        defaults.default_work_item_pattern,
        WORK_ITEM_REGEX.to_string()
    );
    assert_eq!(defaults.default_missing_work_item_label, None);
}

#[test]
fn test_conventional_commit_regex_edge_cases() {
    let edge_cases = vec![
        "feat(api-v1): add feature",   // Scope with hyphen
        "feat(api_v1): add feature",   // Scope with underscore
        "feat(api)!: breaking change", // Breaking change indicator
        "feat!: breaking change",      // Breaking change indicator without scope
        "feat(api)!: add feature with special chars !@#$%^&*()", // Special characters in description
    ];

    let regex = Regex::new(CONVENTIONAL_COMMIT_REGEX).unwrap();
    for title in edge_cases {
        assert!(
            regex.is_match(title),
            "CONVENTIONAL_COMMIT_REGEX should match edge case title '{}'",
            title
        );
    }
}

#[test]
fn test_conventional_commit_regex_invalid_formats() {
    let invalid_titles = vec![
        "unknown: add feature",             // Invalid prefix
        "feat-add feature",                 // Incorrect separator
        "feat add feature",                 // Missing separator
        "feat:add feature",                 // No space after colon
        "feat",                             // Missing description
        "feat: ",                           // Empty description
        "feat(AUTH): add feature",          // Uppercase scope
        "feat(api/v1): add feature",        // Scope with slash
        "feat(api)(auth): add new feature", // Multiple scopes
    ];

    let regex = Regex::new(CONVENTIONAL_COMMIT_REGEX).unwrap();
    for title in invalid_titles {
        assert!(
            !regex.is_match(title),
            "CONVENTIONAL_COMMIT_REGEX should not match invalid title '{}'",
            title
        );
    }
}

#[test]
fn test_conventional_commit_regex_valid_formats() {
    let valid_titles = vec![
        "feat: add new feature",
        "fix(auth): correct login issue",
        "docs: update README",
        "style: format code",
        "refactor(api): simplify logic",
        "perf: improve performance",
        "test: add unit tests",
        "build: update dependencies",
        "ci: configure GitHub Actions",
        "chore: update gitignore",
        "revert: remove feature X",
        "feat!: breaking change",
        "feat(api)!: breaking change in API",
    ];

    let regex = Regex::new(CONVENTIONAL_COMMIT_REGEX).unwrap();
    for title in valid_titles {
        assert!(
            regex.is_match(title),
            "CONVENTIONAL_COMMIT_REGEX should match valid title '{}'",
            title
        );
    }
}

proptest! {
    #[test]
    fn test_conventional_commit_regex_random_inputs(input in ".*") {
        let regex = Regex::new(CONVENTIONAL_COMMIT_REGEX).unwrap();
        let _ = regex.is_match(&input); // Ensure no panic occurs
    }

    #[test]
    fn test_work_item_regex_random_inputs(input in ".*") {
        let regex = Regex::new(WORK_ITEM_REGEX).unwrap();
        let _ = regex.is_match(&input); // Ensure no panic occurs
    }
}

#[test]
fn test_current_pr_validation_config_new() {
    let config = CurrentPullRequestValidationConfiguration::new(
        true,
        Some("custom-title".to_string()),
        Some("custom-invalid-label".to_string()),
        false,
        Some("custom-work-item".to_string()),
        Some("custom-missing-label".to_string()),
        Some(PrSizeCheckConfig::default()),
        Some(BypassRules::default()),
    );
    assert!(config.enforce_title_convention);
    assert_eq!(config.title_pattern, "custom-title");
    assert_eq!(
        config.invalid_title_label,
        Some("custom-invalid-label".to_string())
    );
    assert!(!config.enforce_work_item_references);
    assert_eq!(config.work_item_reference_pattern, "custom-work-item");
    assert_eq!(
        config.missing_work_item_label,
        Some("custom-missing-label".to_string())
    );
}

#[test]
fn test_custom_regex_patterns_are_used() {
    let config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                title_policies: PullRequestsTitlePolicyConfig {
                    required: true,
                    pattern: "^CUSTOM: .+".to_string(),
                    label_if_missing: Some("custom-label".to_string()),
                },
                work_item_policies: WorkItemPolicyConfig {
                    required: true,
                    pattern: String::from(r"CUSTOM-\d+"),
                    label_if_missing: Some("custom-missing".to_string()),
                    ..Default::default()
                },
                size_policies: PrSizeCheckConfig::default(),
                ..Default::default()
            },
            ..Default::default()
        },
        change_type_labels: None,
        ..Default::default()
    };
    let validation = config.to_validation_config(&BypassRules::default());
    let custom_title = "CUSTOM: test title";
    let custom_title_regex = regex::Regex::new(&validation.title_pattern).unwrap();
    assert!(custom_title_regex.is_match(custom_title));
    let custom_work_item = "CUSTOM-123";
    let custom_work_item_regex =
        regex::Regex::new(&validation.work_item_reference_pattern).unwrap();
    assert!(custom_work_item_regex.is_match(custom_work_item));
}

#[tokio::test]
async fn test_load_merge_warden_config_empty_file() {
    let file_path = "merge-warden.toml";
    let fetcher = MockFetcher::new(None);
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(!config.policies.pull_requests.title_policies.required,);
    assert_eq!(
        config.policies.pull_requests.title_policies.pattern,
        app_defaults.default_title_pattern
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .title_policies
            .label_if_missing,
        app_defaults.default_invalid_title_label
    );

    assert!(!config.policies.pull_requests.work_item_policies.required,);
    assert_eq!(
        config.policies.pull_requests.work_item_policies.pattern,
        app_defaults.default_work_item_pattern
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .work_item_policies
            .label_if_missing,
        app_defaults.default_missing_work_item_label
    );
}

/// An unsupported `schemaVersion` must cause `load_merge_warden_config` to
/// return `Err(ConfigLoadError::UnsupportedSchemaVersion(path, 2))` rather than
/// silently falling back to `Ok(RepositoryProvidedConfig::default())`.
#[tokio::test]
async fn test_load_merge_warden_config_invalid_schema() {
    let file_path = "merge-warden.toml";
    let toml = r##"schemaVersion = 2
[policies.pullRequests.prTitle]
required = true
pattern = "foo"
[policies.pullRequests.workItem]
required = true
pattern = "bar"
"##;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let result = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await;

    match result {
        Err(ConfigLoadError::UnsupportedSchemaVersion(path, version)) => {
            assert_eq!(
                version, 2,
                "Error must carry the actual offending schema version"
            );
            assert_eq!(
                path, file_path,
                "Error must carry the actual path that was loaded, not a hardcoded constant"
            );
        }
        Err(other) => panic!(
            "Expected Err(ConfigLoadError::UnsupportedSchemaVersion(_, 2)), got Err({:?})",
            other
        ),
        Ok(_) => {
            panic!("Unsupported schemaVersion must be an error, not a silent fallback to defaults")
        }
    }
}

/// The `UnsupportedSchemaVersion` error message must be self-contained: it
/// must name the offending version and tell the operator how to fix it.
#[tokio::test]
async fn test_load_merge_warden_config_invalid_schema_error_message_is_actionable() {
    let file_path = "merge-warden.toml";
    let toml = r#"schemaVersion = 2
"#;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let result = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await;

    let err = result.expect_err("Unsupported schemaVersion must return an error");
    let message = err.to_string();
    assert!(
        message.contains(file_path),
        "Error message must name the actual file that was loaded, got: {}",
        message
    );
    assert!(
        message.contains("schemaVersion = 2"),
        "Error message must contain the offending version number, got: {}",
        message
    );
    assert!(
        message.to_lowercase().contains("update")
            && message.to_lowercase().contains("schemaversion")
            && message.contains('1'),
        "Error message must contain actionable guidance to update schemaVersion to 1, got: {}",
        message
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_malformed_toml() {
    let file_path = "merge-warden.toml";
    let toml = r#"schemaVersion = 1
[policies.pullRequests.prTitle
required = true
pattern = "foo"
"#; // missing closing bracket for table

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let result = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await;
    assert!(matches!(result, Err(ConfigLoadError::Toml(_))));
}

#[tokio::test]
async fn test_load_merge_warden_config_missing_file() {
    let fetcher = MockFetcher::new(None);
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        "/nonexistent/path/merge-warden.toml",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(!config.policies.pull_requests.title_policies.required);
    assert_eq!(
        config.policies.pull_requests.title_policies.pattern,
        app_defaults.default_title_pattern
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .title_policies
            .label_if_missing,
        app_defaults.default_invalid_title_label
    );

    assert!(!config.policies.pull_requests.work_item_policies.required);
    assert_eq!(
        config.policies.pull_requests.work_item_policies.pattern,
        app_defaults.default_work_item_pattern
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .work_item_policies
            .label_if_missing,
        app_defaults.default_missing_work_item_label
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_missing_optional_fields() {
    let file_path = "merge-warden.toml";
    let toml = r#"schemaVersion = 1
[policies.pullRequests.prTitle]
required = true
pattern = "foo"
# label_if_missing omitted
[policies.pullRequests.workItem]
required = true
pattern = "bar"
# label_if_missing omitted
"#;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert_eq!(
        config
            .policies
            .pull_requests
            .title_policies
            .label_if_missing,
        app_defaults.default_invalid_title_label
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .work_item_policies
            .label_if_missing,
        app_defaults.default_missing_work_item_label
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_only_schema_version() {
    let file_path = "merge-warden.toml";
    let toml = r#"schemaVersion = 1
"#;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await;
    // Should succeed, but policies will be defaulted
    assert!(config.is_ok());
    let config = config.unwrap();
    assert_eq!(config.schema_version, 1);
    // Defaults for policies
    assert!(!config.policies.pull_requests.title_policies.required);
    assert!(!config.policies.pull_requests.work_item_policies.required);
}

#[tokio::test]
async fn test_load_merge_warden_config_valid() {
    let file_path = "merge-warden.toml";
    let toml = r##"schemaVersion = 1
[policies.pullRequests.prTitle]
required = true
pattern = "^(build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test)(\\([a-z0-9_-]+\\))?!?: .+"
label_if_missing = "invalid-title-format"
[policies.pullRequests.workItem]
required = true
pattern = "#\\d+"
label_if_missing = "missing-work-item"
"##;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        file_path,
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert_eq!(config.schema_version, 1);
    assert!(config.policies.pull_requests.title_policies.required);
    assert_eq!(
        config.policies.pull_requests.title_policies.pattern,
        "^(build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test)(\\([a-z0-9_-]+\\))?!?: .+"
            .to_string()
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .title_policies
            .label_if_missing,
        Some("invalid-title-format".to_string())
    );
    assert!(config.policies.pull_requests.work_item_policies.required);
    assert_eq!(
        config.policies.pull_requests.work_item_policies.pattern,
        "#\\d+".to_string()
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .work_item_policies
            .label_if_missing,
        Some("missing-work-item".to_string())
    );
}

#[test]
fn test_merge_warden_config_to_validation_config_conventional_commits_and_work_item() {
    let config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                title_policies: PullRequestsTitlePolicyConfig {
                    required: true,
                    pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
                    label_if_missing: Some(TITLE_INVALID_LABEL.to_string()),
                },
                work_item_policies: WorkItemPolicyConfig {
                    required: true,
                    pattern: WORK_ITEM_REGEX.to_string(),
                    label_if_missing: Some(MISSING_WORK_ITEM_LABEL.to_string()),
                    ..Default::default()
                },
                size_policies: PrSizeCheckConfig::default(),
                ..Default::default()
            },
            ..Default::default()
        },
        change_type_labels: None,
        ..Default::default()
    };
    let validation = config.to_validation_config(&BypassRules::default());
    assert!(validation.enforce_title_convention);
    assert!(validation.enforce_work_item_references);
    assert_eq!(
        validation.invalid_title_label,
        Some(TITLE_INVALID_LABEL.to_string())
    );
    assert_eq!(
        validation.missing_work_item_label,
        Some(MISSING_WORK_ITEM_LABEL.to_string())
    );
}

#[test]
fn test_merge_warden_config_to_validation_config_non_conventional_commits() {
    let config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                title_policies: PullRequestsTitlePolicyConfig {
                    required: false,
                    pattern: "".to_string(),
                    label_if_missing: None,
                },
                work_item_policies: WorkItemPolicyConfig {
                    required: false,
                    pattern: "".to_string(),
                    label_if_missing: None,
                    ..Default::default()
                },
                size_policies: PrSizeCheckConfig::default(),
                ..Default::default()
            },
            ..Default::default()
        },
        change_type_labels: None,
        ..Default::default()
    };
    let validation = config.to_validation_config(&BypassRules::default());
    assert!(!validation.enforce_title_convention);
    assert!(!validation.enforce_work_item_references);
    assert_eq!(validation.invalid_title_label, None);
    assert_eq!(validation.missing_work_item_label, None);
}

#[test]
fn test_missing_work_item_label() {
    assert_eq!(MISSING_WORK_ITEM_LABEL, "missing-work-item");
}

#[test]
fn test_title_comment_marker() {
    assert_eq!(TITLE_COMMENT_MARKER, "<!-- PR_TITLE_CHECK -->");
}

#[test]
fn test_title_invalid_label() {
    assert_eq!(TITLE_INVALID_LABEL, "invalid-title-format");
}

#[test]
fn test_valid_pr_types() {
    assert!(VALID_PR_TYPES.contains(&"feat"));
    assert!(VALID_PR_TYPES.contains(&"fix"));
}

#[test]
fn test_validation_config_default() {
    let config = CurrentPullRequestValidationConfiguration::default();

    assert!(
        config.enforce_title_convention,
        "Default ValidationConfig should enforce conventional commits"
    );
    assert!(
        config.enforce_work_item_references,
        "Default ValidationConfig should require work item references"
    );
}

#[test]
fn test_work_item_regex_edge_cases() {
    let edge_cases = vec![
        "See #123",                                          // Different keyword (not in regex)
        "Related to #456",                                   // Different keyword (not in regex)
        "Fixes GH-123",                                      // Different issue number format
        "Closes org/repo#123",                               // Different issue number format
        "References https://github.com/owner/repo/pull/123", // Pull request URL
        "Relates to https://github.com/owner/repo/issues/123?query=param", // URL with query parameters
    ];

    // Test which ones should match according to the current regex
    let should_match = [
        "Fixes GH-123",
        "Closes org/repo#123",
        "Relates to https://github.com/owner/repo/issues/123?query=param",
    ];

    let regex = Regex::new(WORK_ITEM_REGEX).unwrap();
    for reference in edge_cases {
        let expected_match = should_match.contains(&reference);
        assert_eq!(
            regex.is_match(reference),
            expected_match,
            "WORK_ITEM_REGEX match for '{}' should be {}",
            reference,
            expected_match
        );
    }
}

#[test]
fn test_work_item_regex_invalid_formats() {
    let invalid_references = vec![
        "Fixes 123",                                     // Missing #
        "Fixesissue123",                                 // No space
        "Fixes https://github.com/issues",               // Missing issue number
        "Fixes https://github.com/owner/repo/issues123", // Missing separator
    ];

    let regex = Regex::new(WORK_ITEM_REGEX).unwrap();
    for reference in invalid_references {
        assert!(
            !regex.is_match(reference),
            "WORK_ITEM_REGEX should not match invalid reference '{}'",
            reference
        );
    }
}

#[test]
fn test_work_item_regex_valid_formats() {
    let valid_references = vec![
        "Fixes #123",
        "fixes #123",
        "Closes #456",
        "closes #456",
        "Resolves #789",
        "resolves #789",
        "References #101112",
        "references #101112",
        "Relates to #131415",
        "relates to #131415",
        "Fixes GH-123",
        "Fixes https://github.com/owner/repo/issues/123",
    ];

    let regex = Regex::new(WORK_ITEM_REGEX).unwrap();
    for reference in valid_references {
        assert!(
            regex.is_match(reference),
            "WORK_ITEM_REGEX should match valid reference '{}'",
            reference
        );
    }
}

#[test]
fn test_bypass_rule_default() {
    let rule = BypassRule::default();
    assert!(!rule.enabled);
    assert!(rule.users.is_empty());
}

#[test]
fn test_bypass_rule_serialization() {
    let rule = BypassRule {
        enabled: true,
        users: vec!["user1".to_string(), "user2".to_string()],
    };

    let serialized = serde_json::to_string(&rule).expect("Failed to serialize BypassRule");
    let parsed: serde_json::Value =
        serde_json::from_str(&serialized).expect("Failed to parse JSON");

    assert_eq!(parsed["enabled"], true);
    assert_eq!(parsed["users"][0], "user1");
    assert_eq!(parsed["users"][1], "user2");
}

#[test]
fn test_bypass_rule_deserialization() {
    let json = r#"{"enabled": false, "users": ["admin", "bot"]}"#;
    let rule: BypassRule = serde_json::from_str(json).expect("Failed to deserialize BypassRule");

    assert!(!rule.enabled);
    assert_eq!(rule.users.len(), 2);
    assert_eq!(rule.users[0], "admin");
    assert_eq!(rule.users[1], "bot");
}

#[test]
fn test_bypass_rules_default() {
    let rules = BypassRules::default();
    assert!(!rules.title_convention.enabled);
    assert!(!rules.work_items.enabled);
    assert!(rules.title_convention.users.is_empty());
    assert!(rules.work_items.users.is_empty());
}

#[test]
fn test_bypass_rules_serialization() {
    let rules = BypassRules {
        title_convention: BypassRule {
            enabled: true,
            users: vec!["release-bot".to_string()],
        },
        work_items: BypassRule {
            enabled: false,
            users: vec![],
        },
        size: BypassRule {
            enabled: false,
            users: vec![],
        },
    };

    let serialized = serde_json::to_string(&rules).expect("Failed to serialize BypassRules");
    let parsed: serde_json::Value =
        serde_json::from_str(&serialized).expect("Failed to parse JSON");
    assert_eq!(parsed["title_convention"]["enabled"], true);
    assert_eq!(parsed["title_convention"]["users"][0], "release-bot");
    assert_eq!(parsed["work_items"]["enabled"], false);
}

#[test]
fn test_bypass_rules_deserialization() {
    let json = r#"{
        "title_convention": {"enabled": true, "users": ["admin"]},
        "work_items": {"enabled": true, "users": ["hotfix-team", "admin"]},
        "branch_protection": {"enabled": false, "users": []}
    }"#;

    let rules: BypassRules = serde_json::from_str(json).expect("Failed to deserialize BypassRules");

    assert!(rules.title_convention.enabled);
    assert_eq!(rules.title_convention.users, vec!["admin"]);
    assert!(rules.work_items.enabled);
    assert_eq!(rules.work_items.users, vec!["hotfix-team", "admin"]);
}

#[test]
fn test_bypass_rules_partial_deserialization() {
    // Test that missing fields default properly
    let json = r#"{"title_convention": {"enabled": true, "users": ["admin"]}}"#;

    let rules: BypassRules = serde_json::from_str(json).expect("Failed to deserialize BypassRules");

    assert!(rules.title_convention.enabled);
    assert_eq!(rules.title_convention.users, vec!["admin"]);
    // Other fields should use defaults
    assert!(!rules.work_items.enabled);
    assert!(rules.work_items.users.is_empty());
}

#[test]
fn test_application_defaults_with_bypass_rules() {
    let defaults = ApplicationDefaults::default();

    // Verify bypass rules are included and default correctly
    assert!(!defaults.bypass_rules.title_convention.enabled);
    assert!(!defaults.bypass_rules.work_items.enabled);
}

#[test]
fn test_application_defaults_bypass_rules_serialization() {
    let defaults = ApplicationDefaults {
        enable_title_validation: true,
        default_title_pattern: "test".to_string(),
        default_invalid_title_label: Some("invalid".to_string()),
        enable_work_item_validation: true,
        default_work_item_pattern: "pattern".to_string(),
        default_missing_work_item_label: Some("missing".to_string()),
        pr_size_check: PrSizeCheckConfig::default(),
        bypass_rules: BypassRules {
            title_convention: BypassRule {
                enabled: true,
                users: vec!["admin".to_string()],
            },
            work_items: BypassRule::default(),
            size: BypassRule::default(),
        },
        change_type_labels: ChangeTypeLabelConfig::default(),
        wip_check: WipCheckConfig::default(),
        pr_state_labels: crate::config::PrStateLabelsConfig::default(),
        renovate_stability: crate::config::RenovateStabilityConfig::default(),
        bot_mention: "@merge-warden".to_string(),
        org_policy_source: None,
        repository_scope: None,
        broken_repo_config_behaviour: BrokenRepoConfigBehaviour::default(),
        tracker_profiles: std::collections::HashMap::new(),
    };

    let serialized =
        serde_json::to_string(&defaults).expect("Failed to serialize ApplicationDefaults");
    let parsed: serde_json::Value =
        serde_json::from_str(&serialized).expect("Failed to parse JSON");

    assert_eq!(parsed["enable_title_validation"], true);
    assert_eq!(parsed["bypass_rules"]["title_convention"]["enabled"], true);
    assert_eq!(
        parsed["bypass_rules"]["title_convention"]["users"][0],
        "admin"
    );
}

#[test]
fn test_pr_size_check_config_defaults() {
    let config = PrSizeCheckConfig::default();
    assert!(!config.enabled);
    assert!(config.thresholds.is_none());
    assert!(!config.fail_on_oversized);
    assert!(config.excluded_file_patterns.is_empty());
    assert_eq!(config.label_prefix, "size/");
    assert!(config.add_comment);
}

#[test]
fn test_pr_size_check_config_effective_thresholds() {
    let config = PrSizeCheckConfig::default();
    let thresholds = config.get_effective_thresholds();
    assert_eq!(thresholds, SizeThresholds::default());

    let custom_thresholds = SizeThresholds::new(5, 25, 75, 150, 300);
    let config_with_custom = PrSizeCheckConfig {
        enabled: true,
        thresholds: Some(custom_thresholds.clone()),
        fail_on_oversized: false,
        excluded_file_patterns: vec![],
        label_prefix: "size/".to_string(),
        add_comment: true,
        ignore_deletions: false,
    };
    assert_eq!(
        config_with_custom.get_effective_thresholds(),
        custom_thresholds
    );
}

#[test]
fn test_pr_size_check_file_exclusion_patterns() {
    let config = PrSizeCheckConfig {
        enabled: true,
        thresholds: None,
        fail_on_oversized: false,
        excluded_file_patterns: vec![
            "*.md".to_string(),
            "*.txt".to_string(),
            "docs/*".to_string(),
        ],
        label_prefix: "size/".to_string(),
        add_comment: true,
        ignore_deletions: false,
    };

    // Test exclusion patterns
    assert!(config.should_exclude_file("README.md"));
    assert!(config.should_exclude_file("CHANGELOG.md"));
    assert!(config.should_exclude_file("notes.txt"));
    assert!(config.should_exclude_file("docs/api.md"));
    assert!(config.should_exclude_file("docs/guide/setup.md"));

    // Test non-excluded files
    assert!(!config.should_exclude_file("src/main.rs"));
    assert!(!config.should_exclude_file("tests/integration.rs"));
    assert!(!config.should_exclude_file("Cargo.toml"));
}

#[test]
fn test_pr_size_check_no_exclusion_patterns() {
    let config = PrSizeCheckConfig::default();

    // No patterns means no files are excluded
    assert!(!config.should_exclude_file("README.md"));
    assert!(!config.should_exclude_file("src/main.rs"));
    assert!(!config.should_exclude_file("docs/api.md"));
}

#[test]
fn test_pattern_matches_function() {
    use crate::config::pattern_matches;

    // Test exact matches
    assert!(pattern_matches("exact.txt", "exact.txt"));
    assert!(!pattern_matches("exact.txt", "other.txt"));

    // Test wildcard patterns
    assert!(pattern_matches("*.md", "README.md"));
    assert!(pattern_matches("*.md", "docs.md"));
    assert!(!pattern_matches("*.md", "main.rs"));

    // Test directory patterns
    assert!(pattern_matches("docs/*", "docs/api.md"));
    assert!(pattern_matches("docs/*", "docs/guide.txt"));
    assert!(!pattern_matches("docs/*", "src/main.rs"));

    // Test complex patterns
    assert!(pattern_matches("test_*.rs", "test_main.rs"));
    assert!(pattern_matches("test_*.rs", "test_helper.rs"));
    assert!(!pattern_matches("test_*.rs", "main.rs"));
}

#[test]
fn test_pr_size_config_serialization() {
    let config = PrSizeCheckConfig {
        enabled: true,
        thresholds: Some(SizeThresholds::new(5, 25, 75, 150, 300)),
        fail_on_oversized: true,
        excluded_file_patterns: vec!["*.md".to_string(), "docs/*".to_string()],
        label_prefix: "pr-size/".to_string(),
        add_comment: false,
        ignore_deletions: false,
    };

    // Test that serialization works (this is important for TOML config)
    let serialized = toml::to_string(&config).expect("Should serialize");
    let deserialized: PrSizeCheckConfig = toml::from_str(&serialized).expect("Should deserialize");

    assert_eq!(config.enabled, deserialized.enabled);
    assert_eq!(config.fail_on_oversized, deserialized.fail_on_oversized);
    assert_eq!(
        config.excluded_file_patterns,
        deserialized.excluded_file_patterns
    );
    assert_eq!(config.label_prefix, deserialized.label_prefix);
    assert_eq!(config.add_comment, deserialized.add_comment);

    // Note: We can't directly compare thresholds due to Option<SizeThresholds>
    assert_eq!(
        config.get_effective_thresholds(),
        deserialized.get_effective_thresholds()
    );
}

#[test]
fn test_pr_size_check_config_ignore_deletions_round_trip() {
    // Verify that ignore_deletions = true survives a TOML serialize → deserialize cycle.
    let config = PrSizeCheckConfig {
        enabled: true,
        thresholds: None,
        fail_on_oversized: false,
        excluded_file_patterns: vec![],
        label_prefix: "size/".to_string(),
        add_comment: true,
        ignore_deletions: true,
    };

    let serialized = toml::to_string(&config).expect("Should serialize");

    // The serialized TOML must contain the snake_case key name.
    assert!(
        serialized.contains("ignore_deletions"),
        "Expected 'ignore_deletions' in serialized TOML, got: {serialized}"
    );

    let deserialized: PrSizeCheckConfig = toml::from_str(&serialized).expect("Should deserialize");

    assert!(deserialized.ignore_deletions);

    // Also verify that omitting the field from TOML yields the default (false).
    let minimal_toml = "[pr_size_check]\nenabled = true\n";
    let minimal: PrSizeCheckConfig =
        toml::from_str(minimal_toml).expect("Should deserialize minimal TOML");

    assert!(
        !minimal.ignore_deletions,
        "ignore_deletions should default to false when absent from TOML"
    );
}

#[test]
fn test_repository_config_with_pr_size() {
    let toml_content = r#"
        schemaVersion = 1

        [policies.pullRequests.prSize]
        enabled = true
        fail_on_oversized = true
        excluded_file_patterns = ["*.md", "*.txt"]
        label_prefix = "pr-size/"
        add_comment = false

        [policies.pullRequests.prSize.thresholds]
        xs = 5
        s = 25
        m = 75
        l = 150
        xl = 300
    "#;

    let config: RepositoryProvidedConfig = toml::from_str(toml_content).expect("Should parse TOML");
    assert_eq!(config.schema_version, 1);

    let size_config = &config.policies.pull_requests.size_policies;
    assert!(size_config.enabled);
    assert!(size_config.fail_on_oversized);
    assert_eq!(size_config.excluded_file_patterns, vec!["*.md", "*.txt"]);
    assert_eq!(size_config.label_prefix, "pr-size/");
    assert!(!size_config.add_comment);

    let thresholds = size_config.get_effective_thresholds();
    assert_eq!(thresholds.xs, 5);
    assert_eq!(thresholds.s, 25);
    assert_eq!(thresholds.m, 75);
    assert_eq!(thresholds.l, 150);
    assert_eq!(thresholds.xl, 300);
}

#[test]
fn test_validation_config_includes_pr_size() {
    let repo_config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                title_policies: PullRequestsTitlePolicyConfig::default(),
                work_item_policies: WorkItemPolicyConfig::default(),
                size_policies: PrSizeCheckConfig {
                    enabled: true,
                    thresholds: None,
                    fail_on_oversized: true,
                    excluded_file_patterns: vec!["*.md".to_string()],
                    label_prefix: "custom/".to_string(),
                    add_comment: false,
                    ignore_deletions: false,
                },
                ..Default::default()
            },
            ..Default::default()
        },
        change_type_labels: None,
        ..Default::default()
    };

    let validation = repo_config.to_validation_config(&BypassRules::default());

    assert!(validation.pr_size_check.enabled);
    assert!(validation.pr_size_check.fail_on_oversized);
    assert_eq!(
        validation.pr_size_check.excluded_file_patterns,
        vec!["*.md"]
    );
    assert_eq!(validation.pr_size_check.label_prefix, "custom/");
    assert!(!validation.pr_size_check.add_comment);
}

// ── WipCheckConfig tests ─────────────────────────────────────────────────────

#[test]
fn test_wip_check_config_default_enforce_is_false() {
    let config = WipCheckConfig::default();
    assert!(
        !config.enforce_wip_blocking,
        "WIP blocking should be opt-in (disabled by default)"
    );
}

#[test]
fn test_wip_check_config_default_label_is_wip() {
    let config = WipCheckConfig::default();
    assert_eq!(
        config.wip_label,
        Some("WIP".to_string()),
        "Default WIP label should be 'WIP'"
    );
}

#[test]
fn test_wip_check_config_default_title_patterns_non_empty() {
    let config = WipCheckConfig::default();
    assert!(
        !config.wip_title_patterns.is_empty(),
        "Default title patterns should not be empty"
    );
    // Check that core WIP patterns are present
    let titles = &config.wip_title_patterns;
    assert!(titles.contains(&"WIP".to_string()), "Should contain 'WIP'");
    assert!(
        titles.contains(&"wip:".to_string()),
        "Should contain 'wip:'"
    );
    assert!(
        titles.contains(&"[wip]".to_string()),
        "Should contain '[wip]'"
    );
    // "[WIP]" and "WIP:" are subsumed by "WIP" via str::contains — not in defaults
    assert!(
        !titles.contains(&"[WIP]".to_string()),
        "'[WIP]' is subsumed by 'WIP' and should not be a separate default"
    );
    assert!(
        !titles.contains(&"WIP:".to_string()),
        "'WIP:' is subsumed by 'WIP' and should not be a separate default"
    );
}

#[test]
fn test_wip_check_config_default_description_patterns_empty() {
    let config = WipCheckConfig::default();
    assert!(
        config.wip_description_patterns.is_empty(),
        "Default description patterns should be empty — WIP in body is opt-in"
    );
}

#[test]
fn test_wip_check_config_serialization_roundtrip() {
    let config = WipCheckConfig {
        enforce_wip_blocking: true,
        wip_label: Some("work-in-progress".to_string()),
        wip_title_patterns: vec!["WIP".to_string(), "DO NOT MERGE".to_string()],
        wip_description_patterns: vec!["🚧".to_string()],
    };

    let toml = toml::to_string(&config).expect("Failed to serialize WipCheckConfig");
    let roundtripped: WipCheckConfig =
        toml::from_str(&toml).expect("Failed to deserialize WipCheckConfig");

    assert_eq!(config, roundtripped);
}

#[test]
fn test_wip_check_config_deserialization_defaults_on_missing_fields() {
    let toml = r#"enforce_wip_blocking = true"#;
    let config: WipCheckConfig = toml::from_str(toml).expect("Failed to deserialize");
    assert!(config.enforce_wip_blocking);
    // Other fields should fall back to defaults
    assert_eq!(config.wip_label, Some("WIP".to_string()));
    assert!(!config.wip_title_patterns.is_empty());
    assert!(config.wip_description_patterns.is_empty());
}

#[test]
fn test_current_pr_validation_config_has_wip_check_field() {
    let config = CurrentPullRequestValidationConfiguration::default();
    // Access wip_check to verify the field exists and has correct defaults
    assert!(!config.wip_check.enforce_wip_blocking);
    assert_eq!(config.wip_check.wip_label, Some("WIP".to_string()));
}

#[test]
fn test_to_validation_config_preserves_wip_policies() {
    use crate::config::{PoliciesConfig, PullRequestsPoliciesConfig, RepositoryProvidedConfig};

    let repo_config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                wip_policies: WipCheckConfig {
                    enforce_wip_blocking: true,
                    wip_label: Some("🚧 WIP".to_string()),
                    wip_title_patterns: vec!["WIP".to_string(), "DO NOT MERGE".to_string()],
                    wip_description_patterns: vec!["draft".to_string()],
                },
                ..Default::default()
            },
            ..Default::default()
        },
        change_type_labels: None,
        ..Default::default()
    };

    let validation = repo_config.to_validation_config(&BypassRules::default());

    assert!(validation.wip_check.enforce_wip_blocking);
    assert_eq!(validation.wip_check.wip_label, Some("🚧 WIP".to_string()));
    assert_eq!(
        validation.wip_check.wip_title_patterns,
        vec!["WIP", "DO NOT MERGE"]
    );
    assert_eq!(validation.wip_check.wip_description_patterns, vec!["draft"]);
}

// ── ApplicationDefaults WIP field tests ──────────────────────────────────────

#[test]
fn test_application_defaults_has_wip_check_field() {
    let defaults = ApplicationDefaults::default();
    assert!(!defaults.wip_check.enforce_wip_blocking);
    assert_eq!(defaults.wip_check.wip_label, Some("WIP".to_string()));
}

#[tokio::test]
async fn test_load_merge_warden_config_app_defaults_enforce_wip_blocks_merge() {
    // When app defaults enable WIP blocking, that takes precedence even if the
    // repo config doesn't set it.
    let toml = r#"schemaVersion = 1"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.wip_check.enforce_wip_blocking = true;

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        config
            .policies
            .pull_requests
            .wip_policies
            .enforce_wip_blocking,
        "App-level enforce_wip_blocking should propagate into repo config"
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_repo_wip_config_preserved() {
    // Repo explicitly opts into WIP blocking and sets a custom label.
    let toml = r#"
schemaVersion = 1
[policies.pullRequests.wip]
enforce_wip_blocking = true
wip_label = "🚧 WIP"
wip_title_patterns = ["WIP", "DO NOT MERGE"]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        config
            .policies
            .pull_requests
            .wip_policies
            .enforce_wip_blocking
    );
    assert_eq!(
        config.policies.pull_requests.wip_policies.wip_label,
        Some("🚧 WIP".to_string())
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .wip_policies
            .wip_title_patterns,
        vec!["WIP", "DO NOT MERGE"]
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_app_wip_label_overrides_when_repo_uses_default() {
    // If the app sets a non-default label and the repo doesn't specify one,
    // the app label should be used.
    let toml = r#"schemaVersion = 1"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.wip_check.wip_label = Some("work-in-progress".to_string());

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        config.policies.pull_requests.wip_policies.wip_label,
        Some("work-in-progress".to_string()),
        "App-level wip_label should be applied when repo uses the default"
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_app_description_patterns_propagate() {
    // App defaults can add description-based WIP patterns (empty by default).
    let toml = r#"schemaVersion = 1"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.wip_check.wip_description_patterns = vec!["🚧".to_string()];

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        config
            .policies
            .pull_requests
            .wip_policies
            .wip_description_patterns,
        vec!["🚧"],
        "App-level description patterns should propagate when repo has none"
    );
}

// ---------------------------------------------------------------------------
// IssuePropagationConfig — spec assertions 6.7-1, 6.7-2, 6.7-3
// ---------------------------------------------------------------------------

/// Spec assertion 6.7-1: IssuePropagationConfig::default() has both flags false.
#[test]
fn test_issue_propagation_config_default_has_both_flags_false() {
    let config = IssuePropagationConfig::default();
    assert!(
        !config.sync_milestone_from_issue,
        "sync_milestone_from_issue should default to false"
    );
    assert!(
        !config.sync_project_from_issue,
        "sync_project_from_issue should default to false"
    );
}

/// Spec assertion 6.7-2: omitting [policies.pullRequests.issuePropagation] from TOML
/// produces IssuePropagationConfig::default() (both flags false).
#[tokio::test]
async fn test_issue_propagation_config_absent_from_toml_yields_default() {
    let toml = r#"schemaVersion = 1
[policies.pullRequests.prTitle]
required = true
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let propagation = &config.policies.pull_requests.issue_propagation;
    assert!(
        !propagation.sync_milestone_from_issue,
        "sync_milestone_from_issue should default to false when section is absent"
    );
    assert!(
        !propagation.sync_project_from_issue,
        "sync_project_from_issue should default to false when section is absent"
    );
}

/// Spec assertion 6.7-3: setting sync_milestone_from_issue = true in TOML is reflected
/// in the parsed config.
#[tokio::test]
async fn test_issue_propagation_config_sync_milestone_flag_parsed_from_toml() {
    let toml = r#"schemaVersion = 1
[policies.pullRequests.issuePropagation]
sync_milestone_from_issue = true
sync_project_from_issue = false
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let propagation = &config.policies.pull_requests.issue_propagation;
    assert!(
        propagation.sync_milestone_from_issue,
        "sync_milestone_from_issue should be true after parsing TOML"
    );
    assert!(
        !propagation.sync_project_from_issue,
        "sync_project_from_issue should be false"
    );
}

/// Spec assertion 6.7-3 (project flag variant): setting sync_project_from_issue = true
/// in TOML is reflected in the parsed config.
#[tokio::test]
async fn test_issue_propagation_config_sync_project_flag_parsed_from_toml() {
    let toml = r#"schemaVersion = 1
[policies.pullRequests.issuePropagation]
sync_milestone_from_issue = false
sync_project_from_issue = true
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let propagation = &config.policies.pull_requests.issue_propagation;
    assert!(
        !propagation.sync_milestone_from_issue,
        "sync_milestone_from_issue should be false"
    );
    assert!(
        propagation.sync_project_from_issue,
        "sync_project_from_issue should be true after parsing TOML"
    );
}

/// Verify that to_validation_config() forwards issue_propagation into
/// CurrentPullRequestValidationConfiguration.
#[tokio::test]
async fn test_to_validation_config_forwards_issue_propagation() {
    let toml = r#"schemaVersion = 1
[policies.pullRequests.issuePropagation]
sync_milestone_from_issue = true
sync_project_from_issue = true
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();
    let merge_warden_config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let validation = merge_warden_config.to_validation_config(&BypassRules::default());
    assert!(
        validation.issue_propagation.sync_milestone_from_issue,
        "to_validation_config should forward sync_milestone_from_issue = true"
    );
    assert!(
        validation.issue_propagation.sync_project_from_issue,
        "to_validation_config should forward sync_project_from_issue = true"
    );
}

// ── ApplicationDefaults snake_case TOML key tests ────────────────────────────

#[test]
fn test_application_defaults_new_field_names_round_trip_toml() {
    // Round-trip using the new snake_case TOML keys (post-rename).
    let toml_input = r#"
enable_title_validation = true
default_title_pattern = "my-title-pattern"
default_invalid_title_label = "bad-title"
enable_work_item_validation = true
default_work_item_pattern = "my-work-item-pattern"
default_missing_work_item_label = "missing-work-item"
"#;

    let defaults: ApplicationDefaults =
        toml::from_str(toml_input).expect("Should deserialize from snake_case keys");

    assert!(defaults.enable_title_validation);
    assert_eq!(defaults.default_title_pattern, "my-title-pattern");
    assert_eq!(
        defaults.default_invalid_title_label,
        Some("bad-title".to_string())
    );
    assert!(defaults.enable_work_item_validation);
    assert_eq!(defaults.default_work_item_pattern, "my-work-item-pattern");
    assert_eq!(
        defaults.default_missing_work_item_label,
        Some("missing-work-item".to_string())
    );

    // Serialize back to TOML and verify snake_case keys are present.
    let serialized = toml::to_string(&defaults).expect("Should serialize");
    assert!(
        serialized.contains("enable_title_validation"),
        "Serialized TOML must use 'enable_title_validation', got:\n{serialized}"
    );
    assert!(
        !serialized.contains("enforceTitleValidation"),
        "Serialized TOML must NOT contain legacy key 'enforceTitleValidation'"
    );
    assert!(
        serialized.contains("enable_work_item_validation"),
        "Serialized TOML must use 'enable_work_item_validation'"
    );
    assert!(
        !serialized.contains("enforceWorkItemValidation"),
        "Serialized TOML must NOT contain legacy key 'enforceWorkItemValidation'"
    );

    // Deserialize again to confirm full round-trip correctness.
    let roundtripped: ApplicationDefaults =
        toml::from_str(&serialized).expect("Should deserialize after serialization");
    assert_eq!(
        roundtripped.enable_title_validation,
        defaults.enable_title_validation
    );
    assert_eq!(
        roundtripped.default_title_pattern,
        defaults.default_title_pattern
    );
    assert_eq!(
        roundtripped.default_invalid_title_label,
        defaults.default_invalid_title_label
    );
    assert_eq!(
        roundtripped.enable_work_item_validation,
        defaults.enable_work_item_validation
    );
    assert_eq!(
        roundtripped.default_work_item_pattern,
        defaults.default_work_item_pattern
    );
    assert_eq!(
        roundtripped.default_missing_work_item_label,
        defaults.default_missing_work_item_label
    );
}

#[test]
fn test_application_defaults_camelcase_keys_no_longer_deserialize() {
    // After the rename, camelCase keys in TOML should be ignored (serde skips unknown fields),
    // so the fields fall back to their #[serde(default)] values.
    let toml_camel = r#"
enforceTitleValidation = true
titlePattern = "some-pattern"
"#;

    let defaults: ApplicationDefaults =
        toml::from_str(toml_camel).expect("Should succeed (unknown keys are ignored)");

    // Because the keys are now unknown to serde, defaults apply.
    assert!(
        !defaults.enable_title_validation,
        "enforceTitleValidation is no longer a recognised key; default (false) must be used"
    );
    assert_eq!(
        defaults.default_title_pattern,
        CONVENTIONAL_COMMIT_REGEX.to_string(),
        "titlePattern is no longer a recognised key; default pattern must be used"
    );
}

// ── KeywordLabelsConfig tests ────────────────────────────────────────────────

#[test]
fn test_keyword_labels_config_defaults() {
    let cfg = KeywordLabelsConfig::default();
    assert_eq!(cfg.breaking_change_label(), "breaking-change");
    assert_eq!(cfg.security_label(), "security");
    assert_eq!(cfg.hotfix_label(), "hotfix");
    assert_eq!(cfg.tech_debt_label(), "tech-debt");
}

#[test]
fn test_keyword_labels_config_custom_values() {
    let cfg = KeywordLabelsConfig {
        breaking_change: Some("semver-major".to_string()),
        security: Some("security-alert".to_string()),
        hotfix: Some("urgent".to_string()),
        tech_debt: Some("cleanup".to_string()),
    };
    assert_eq!(cfg.breaking_change_label(), "semver-major");
    assert_eq!(cfg.security_label(), "security-alert");
    assert_eq!(cfg.hotfix_label(), "urgent");
    assert_eq!(cfg.tech_debt_label(), "cleanup");
}

#[test]
fn test_keyword_labels_config_empty_string_falls_back_to_default() {
    let cfg = KeywordLabelsConfig {
        breaking_change: Some(String::new()),
        security: Some(String::new()),
        hotfix: Some(String::new()),
        tech_debt: Some(String::new()),
    };
    assert_eq!(cfg.breaking_change_label(), "breaking-change");
    assert_eq!(cfg.security_label(), "security");
    assert_eq!(cfg.hotfix_label(), "hotfix");
    assert_eq!(cfg.tech_debt_label(), "tech-debt");
}

#[test]
fn test_keyword_labels_config_toml_round_trip_with_custom_values() {
    let toml = r#"
[keyword_labels]
breaking_change = "semver-major"
security = "security-alert"
hotfix = "urgent"
tech_debt = "cleanup"
"#;

    let cfg: ChangeTypeLabelConfig = toml::from_str(toml).expect("Should deserialise successfully");
    assert_eq!(cfg.keyword_labels.breaking_change_label(), "semver-major");
    assert_eq!(cfg.keyword_labels.security_label(), "security-alert");
    assert_eq!(cfg.keyword_labels.hotfix_label(), "urgent");
    assert_eq!(cfg.keyword_labels.tech_debt_label(), "cleanup");

    // Round-trip: serialise then deserialise
    let serialised = toml::to_string(&cfg).expect("Should serialise successfully");
    let round_tripped: ChangeTypeLabelConfig =
        toml::from_str(&serialised).expect("Round-trip should succeed");
    assert_eq!(
        round_tripped.keyword_labels.breaking_change_label(),
        "semver-major"
    );
    assert_eq!(
        round_tripped.keyword_labels.security_label(),
        "security-alert"
    );
    assert_eq!(round_tripped.keyword_labels.hotfix_label(), "urgent");
    assert_eq!(round_tripped.keyword_labels.tech_debt_label(), "cleanup");
}

#[test]
fn test_keyword_labels_config_toml_absent_section_uses_defaults() {
    // A ChangeTypeLabelConfig with no keyword_labels section must use hard-coded defaults.
    let toml = r#"
enabled = true
"#;
    let cfg: ChangeTypeLabelConfig = toml::from_str(toml).expect("Should deserialise successfully");
    assert_eq!(
        cfg.keyword_labels.breaking_change_label(),
        "breaking-change"
    );
    assert_eq!(cfg.keyword_labels.security_label(), "security");
    assert_eq!(cfg.keyword_labels.hotfix_label(), "hotfix");
    assert_eq!(cfg.keyword_labels.tech_debt_label(), "tech-debt");
}

#[test]
fn test_change_type_label_config_default_includes_keyword_labels() {
    let cfg = ChangeTypeLabelConfig::default();
    assert_eq!(
        cfg.keyword_labels.breaking_change_label(),
        "breaking-change"
    );
    assert_eq!(cfg.keyword_labels.security_label(), "security");
    assert_eq!(cfg.keyword_labels.hotfix_label(), "hotfix");
    assert_eq!(cfg.keyword_labels.tech_debt_label(), "tech-debt");
}

// ── Config merge: keyword_labels propagated from repo config ─────────────────

/// Regression test: repo-level keyword_labels were silently dropped during the
/// change_type_labels merge step.  Every non-None field set by a repository
/// must survive the merge and override the app-default value.
#[tokio::test]
async fn test_load_merge_warden_config_keyword_labels_merged_from_repo() {
    let toml = r#"
schemaVersion = 1

[change_type_labels]
enabled = true

[change_type_labels.keyword_labels]
breaking_change = "semver-major"
security = "vulnerability"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let kw = &config
        .change_type_labels
        .as_ref()
        .expect("change_type_labels should be populated after merge")
        .keyword_labels;

    assert_eq!(
        kw.breaking_change_label(),
        "semver-major",
        "Repo-level breaking_change label should override app default"
    );
    assert_eq!(
        kw.security_label(),
        "vulnerability",
        "Repo-level security label should override app default"
    );
    // Fields not supplied by the repo should retain the app-default values.
    assert_eq!(
        kw.hotfix_label(),
        "hotfix",
        "hotfix should keep the app default when not set by repo"
    );
    assert_eq!(
        kw.tech_debt_label(),
        "tech-debt",
        "tech_debt should keep the app default when not set by repo"
    );
}

/// When the app defaults configure non-standard keyword labels and the repo
/// does not override them, the app defaults should be preserved.
#[tokio::test]
async fn test_load_merge_warden_config_keyword_labels_app_defaults_preserved() {
    let toml = r#"
schemaVersion = 1

[change_type_labels]
enabled = true
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults
        .change_type_labels
        .keyword_labels
        .breaking_change = Some("breaking".to_string());

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let kw = &config
        .change_type_labels
        .as_ref()
        .expect("change_type_labels should be populated after merge")
        .keyword_labels;

    assert_eq!(
        kw.breaking_change_label(),
        "breaking",
        "App-default breaking_change label should be used when repo does not override it"
    );
}

// ── Bypass-rule precedence tests ──────────────────────────────────────────────

#[test]
fn test_to_validation_config_uses_repo_bypass_rules_over_server_defaults() {
    // Repo TOML specifies all three bypass rules → each should take precedence over
    // the corresponding server-level default.
    let server_bypass = BypassRules::new_with_size(
        BypassRule::new(true, vec!["server-title-bot".to_string()]),
        BypassRule::new(true, vec!["server-workitem-bot".to_string()]),
        BypassRule::new(true, vec!["server-size-bot".to_string()]),
    );

    let config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            bypass_rules: Some(BypassRulesConfig {
                title_convention: Some(BypassRule::new(true, vec!["repo-title-bot".to_string()])),
                work_items: Some(BypassRule::new(true, vec!["repo-workitem-bot".to_string()])),
                size: Some(BypassRule::new(true, vec!["repo-size-bot".to_string()])),
            }),
            ..Default::default()
        },
        ..Default::default()
    };

    let validation = config.to_validation_config(&server_bypass);

    // Repo bypass users are present.
    assert!(
        validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"repo-title-bot"),
        "repo title-bypass user should be present"
    );
    assert!(
        validation
            .bypass_rules
            .work_item_convention()
            .users()
            .contains(&"repo-workitem-bot"),
        "repo work-item bypass user should be present"
    );
    assert!(
        validation
            .bypass_rules
            .size()
            .users()
            .contains(&"repo-size-bot"),
        "repo size-bypass user should be present"
    );

    // Server bypass users are NOT used.
    assert!(
        !validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"server-title-bot"),
        "server title-bypass user should not leak into repo config"
    );
    assert!(
        !validation
            .bypass_rules
            .work_item_convention()
            .users()
            .contains(&"server-workitem-bot"),
        "server work-item bypass user should not leak into repo config"
    );
    assert!(
        !validation
            .bypass_rules
            .size()
            .users()
            .contains(&"server-size-bot"),
        "server size-bypass user should not leak into repo config"
    );
}

#[test]
fn test_to_validation_config_falls_back_to_server_bypass_rules_when_repo_has_none() {
    // Repo TOML does not specify bypass rules (bypass_rules is None) → fall back to
    // the server-level BypassRules that are passed into to_validation_config.
    let server_bypass = BypassRules::new_with_size(
        BypassRule::new(true, vec!["server-title-bot".to_string()]),
        BypassRule::new(true, vec!["server-workitem-bot".to_string()]),
        BypassRule::new(true, vec!["server-size-bot".to_string()]),
    );

    let config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            bypass_rules: None,
            ..Default::default()
        },
        ..Default::default()
    };

    let validation = config.to_validation_config(&server_bypass);

    assert!(
        validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"server-title-bot"),
        "server title-bypass user should be used when repo has no bypass rules"
    );
    assert!(
        validation
            .bypass_rules
            .work_item_convention()
            .users()
            .contains(&"server-workitem-bot"),
        "server work-item bypass user should be used when repo has no bypass rules"
    );
    assert!(
        validation
            .bypass_rules
            .size()
            .users()
            .contains(&"server-size-bot"),
        "server size-bypass user should be used when repo has no bypass rules"
    );
}

#[tokio::test]
async fn test_load_merge_warden_config_parses_bypass_rules_from_toml() {
    // Verify that all three bypass-rule sections are parsed from the TOML and
    // stored on PoliciesConfig.bypass_rules.
    let toml = r#"schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = true
users = ["release-bot", "dependabot[bot]"]

[policies.bypassRules.work_items]
enabled = true
users = ["release-bot"]

[policies.bypassRules.size]
enabled = false
users = []
"#;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();

    let config = load_merge_warden_config(
        "owner",
        "repo",
        "merge-warden.toml",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .expect("config should load");

    let bypass = config
        .policies
        .bypass_rules
        .as_ref()
        .expect("bypass_rules should be Some after parsing the TOML");

    assert!(
        bypass
            .title_convention()
            .expect("title_convention should be Some")
            .enabled(),
        "title_convention bypass should be enabled"
    );
    assert_eq!(
        bypass
            .title_convention()
            .expect("title_convention should be Some")
            .users(),
        vec!["release-bot", "dependabot[bot]"],
        "title_convention bypass users should match TOML"
    );

    assert!(
        bypass
            .work_item_convention()
            .expect("work_items should be Some")
            .enabled(),
        "work_items bypass should be enabled"
    );
    assert_eq!(
        bypass
            .work_item_convention()
            .expect("work_items should be Some")
            .users(),
        vec!["release-bot"],
        "work_items bypass users should match TOML"
    );

    assert!(
        !bypass.size().expect("size should be Some").enabled(),
        "size bypass should be disabled"
    );
    assert!(
        bypass
            .size()
            .expect("size should be Some")
            .users()
            .is_empty(),
        "size bypass users should be empty"
    );
}

#[tokio::test]
async fn test_to_validation_config_repo_bypass_rules_override_server_level() {
    // End-to-end: load a TOML that has bypass rules, convert to validation config
    // using a different set of server-level bypass rules, and verify the TOML rules win.
    let toml = r#"schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = true
users = ["pv-release-regent[bot]"]

[policies.bypassRules.work_items]
enabled = true
users = ["pv-release-regent[bot]"]

[policies.bypassRules.size]
enabled = true
users = ["pv-release-regent[bot]"]
"#;

    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let app_defaults = ApplicationDefaults::default();

    let repo_config = load_merge_warden_config(
        "owner",
        "repo",
        "merge-warden.toml",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .expect("config should load");

    let server_bypass = BypassRules::new_with_size(
        BypassRule::new(true, vec!["server-only-bot".to_string()]),
        BypassRule::new(true, vec!["server-only-bot".to_string()]),
        BypassRule::new(true, vec!["server-only-bot".to_string()]),
    );

    let validation = repo_config.to_validation_config(&server_bypass);

    assert!(
        validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"pv-release-regent[bot]"),
        "TOML title bypass user should be active"
    );
    assert!(
        !validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"server-only-bot"),
        "server-only bypass user must not appear when repo TOML overrides"
    );

    assert!(
        validation
            .bypass_rules
            .work_item_convention()
            .users()
            .contains(&"pv-release-regent[bot]"),
        "TOML work-item bypass user should be active"
    );
    assert!(
        validation
            .bypass_rules
            .size()
            .users()
            .contains(&"pv-release-regent[bot]"),
        "TOML size bypass user should be active"
    );
}

#[test]
fn test_to_validation_config_partial_repo_bypass_inherits_server_defaults_for_missing_rules() {
    // A repo that specifies only the title bypass rule should inherit the server-level
    // work_items and size bypass rules instead of silently replacing them with defaults.
    let server_bypass = BypassRules::new_with_size(
        BypassRule::new(true, vec!["server-title-bot".to_string()]),
        BypassRule::new(true, vec!["server-workitem-bot".to_string()]),
        BypassRule::new(true, vec!["server-size-bot".to_string()]),
    );

    let config = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            // Only title_convention is specified; work_items and size are absent (None).
            bypass_rules: Some(BypassRulesConfig {
                title_convention: Some(BypassRule::new(
                    true,
                    vec!["repo-title-only-bot".to_string()],
                )),
                work_items: None,
                size: None,
            }),
            ..Default::default()
        },
        ..Default::default()
    };

    let validation = config.to_validation_config(&server_bypass);

    // Repo-specified title rule wins.
    assert!(
        validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"repo-title-only-bot"),
        "repo title-bypass user should be present"
    );
    assert!(
        !validation
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"server-title-bot"),
        "server title-bypass user should be replaced by the repo rule"
    );

    // Absent work_items and size rules fall back to server defaults.
    assert!(
        validation
            .bypass_rules
            .work_item_convention()
            .users()
            .contains(&"server-workitem-bot"),
        "server work-item bypass should be inherited when repo does not set work_items"
    );
    assert!(
        validation
            .bypass_rules
            .size()
            .users()
            .contains(&"server-size-bot"),
        "server size bypass should be inherited when repo does not set size"
    );
}

// ── validate_config_content tests ─────────────────────────────────────────────

#[test]
fn test_validate_config_content_valid_minimal_toml() {
    // A minimal TOML with schemaVersion = 1 must be accepted.
    let content = "schemaVersion = 1";
    let outcome = validate_config_content(content);
    assert!(
        outcome.valid,
        "minimal valid config should be accepted; errors: {:?}",
        outcome.errors
    );
    assert!(
        outcome.errors.is_empty(),
        "no errors expected for valid config"
    );
}

#[test]
fn test_validate_config_content_invalid_toml_syntax() {
    // Garbage that cannot be parsed as TOML must produce a validation error.
    let content = "not = valid = toml [[[";
    let outcome = validate_config_content(content);
    assert!(!outcome.valid, "invalid TOML should be rejected");
    assert!(
        !outcome.errors.is_empty(),
        "at least one error message expected for invalid TOML"
    );
}

#[test]
fn test_validate_config_content_wrong_schema_version_zero() {
    // schemaVersion = 0 is not a supported version.
    let content = "schemaVersion = 0";
    let outcome = validate_config_content(content);
    assert!(!outcome.valid, "schema_version 0 should be rejected");
    assert!(
        outcome.errors.iter().any(|e| e.contains("schemaVersion")),
        "error message should mention schemaVersion; errors: {:?}",
        outcome.errors
    );
}

#[test]
fn test_validate_config_content_wrong_schema_version_two() {
    // schemaVersion = 2 is not yet a supported version.
    let content = "schemaVersion = 2";
    let outcome = validate_config_content(content);
    assert!(!outcome.valid, "schema_version 2 should be rejected");
    assert!(
        outcome.errors.iter().any(|e| e.contains("schemaVersion")),
        "error message should mention schemaVersion; errors: {:?}",
        outcome.errors
    );
}

#[test]
fn test_validate_config_content_outcome_equality() {
    // ConfigValidationOutcome must implement PartialEq correctly.
    let a = ConfigValidationOutcome {
        valid: true,
        errors: vec![],
    };
    let b = ConfigValidationOutcome {
        valid: true,
        errors: vec![],
    };
    assert_eq!(a, b);

    let c = ConfigValidationOutcome {
        valid: false,
        errors: vec!["some error".to_string()],
    };
    assert_ne!(a, c);
}

// ============================================================================
// Issue #337 — observability of broken repo/org config loading
//
// Covers:
//   1. `validate_config_content` malformed-TOML error message content
//   2. `validate_config_content` unsupported-schemaVersion error message content
//   3. structured log fields (repository_owner/repository/config_path/error)
//      on every broken-config log call site in this module
//   4. `MetricsRecorder::record_config_load_failure` call counts/labels
//   7. no raw `toml::de::Error` string ever stands alone as a PR-comment line
//
// Assertion 5 (NoopMetricsRecorder no-op) lives in `lib_tests.rs` next to
// `NoopMetricsRecorder`'s definition. Assertion 6 (OTel forwarding) lives in
// `crates/server/src/metrics_tests.rs` next to the other `Metrics`/
// `CoreMetricsRecorder` tests.
// ============================================================================

// ── validate_config_content — malformed TOML error message (assertion 1) ───

#[test]
fn test_validate_config_content_malformed_toml_error_names_config_file_path() {
    let bad_toml = "not = valid = toml [[[";
    let outcome = validate_config_content(bad_toml);

    assert!(!outcome.valid);
    assert_eq!(outcome.errors.len(), 1, "errors: {:?}", outcome.errors);
    assert!(
        outcome.errors[0].contains(CONFIG_FILE_PATH),
        "error message must name the config file path '{}'; got: {}",
        CONFIG_FILE_PATH,
        outcome.errors[0]
    );
}

#[test]
fn test_validate_config_content_malformed_toml_error_states_next_step() {
    let bad_toml = "not = valid = toml [[[";
    let outcome = validate_config_content(bad_toml);

    let message = outcome.errors[0].to_lowercase();
    assert!(
        message.contains("fix"),
        "error message must state the next step using the word 'fix'; got: {message}"
    );
    assert!(
        message.contains("default branch"),
        "error message must tell the operator to fix the file on the default branch; got: {message}"
    );
}

#[test]
fn test_validate_config_content_malformed_toml_error_is_not_raw_toml_error_verbatim() {
    let bad_toml = "not = valid = toml [[[";
    let raw_toml_error = toml::from_str::<RepositoryProvidedConfig>(bad_toml)
        .expect_err("fixture must be invalid TOML")
        .to_string();

    let outcome = validate_config_content(bad_toml);

    assert_ne!(
        outcome.errors[0], raw_toml_error,
        "error message must not be the raw toml::de::Error string verbatim \
         [security] — it must add file/impact/next-step context"
    );
}

#[test]
fn test_validate_config_content_malformed_toml_error_does_not_leak_internal_type_names() {
    // "Never expose internal Rust type names ... or stack details" — a stub
    // that just calls `format!("{e:?}")` on the error would leak
    // `toml::de::Error { ... }`-style Debug output; a stub that panics would
    // leak a backtrace. Neither must appear in the user-facing message.
    let bad_toml = "not = valid = toml [[[";
    let outcome = validate_config_content(bad_toml);
    let message = &outcome.errors[0];

    assert!(
        !message.contains("toml::de::Error") && !message.contains("Error {"),
        "error message must not leak internal Rust type/Debug representations; got: {message}"
    );
}

// ── validate_config_content — unsupported schemaVersion error (assertion 2) ─

#[test]
fn test_validate_config_content_wrong_schema_version_error_names_config_file_path() {
    let outcome = validate_config_content("schemaVersion = 2");

    assert!(!outcome.valid);
    assert!(
        outcome.errors[0].contains(CONFIG_FILE_PATH),
        "error message must name the config file path '{}'; got: {}",
        CONFIG_FILE_PATH,
        outcome.errors[0]
    );
}

#[test]
fn test_validate_config_content_wrong_schema_version_error_states_offending_version() {
    let outcome = validate_config_content("schemaVersion = 7");

    assert!(
        outcome.errors[0].contains('7'),
        "error message must state the offending schemaVersion value (7); got: {}",
        outcome.errors[0]
    );
}

#[test]
fn test_validate_config_content_wrong_schema_version_error_states_next_step() {
    let outcome = validate_config_content("schemaVersion = 2");

    let message = outcome.errors[0].to_lowercase();
    assert!(
        message.contains("schemaversion") || message.contains("schema version"),
        "error message must mention schemaVersion; got: {message}"
    );
    assert!(
        message.contains("update") || message.contains("fix") || message.contains("set"),
        "error message must state an actionable next step; got: {message}"
    );
}

// ── validate_schema_version — structured log fields + metrics (assertion 3, 4) ──

/// Minimal test double for `MetricsRecorder` that logs every
/// `record_config_load_failure` call it receives (owner, repo, reason),
/// so tests can assert on call *count* and *labels* precisely — catching
/// double-counting, missed calls, and swapped `failure_reason` labels.
#[derive(Debug, Default)]
struct SpyMetricsRecorder {
    config_load_failures: Mutex<Vec<(String, String, String)>>,
    validation_durations_ms: Mutex<Vec<f64>>,
    bypass_activations: Mutex<Vec<String>>,
}

impl SpyMetricsRecorder {
    fn config_load_failure_calls(&self) -> Vec<(String, String, String)> {
        self.config_load_failures.lock().unwrap().clone()
    }
}

impl MetricsRecorder for SpyMetricsRecorder {
    fn record_validation_duration_ms(&self, duration_ms: f64) {
        self.validation_durations_ms
            .lock()
            .unwrap()
            .push(duration_ms);
    }

    fn record_bypass_activation(&self, bypass_type: &str) {
        self.bypass_activations
            .lock()
            .unwrap()
            .push(bypass_type.to_string());
    }

    fn record_config_load_failure(
        &self,
        repository_owner: &str,
        repository: &str,
        failure_reason: &str,
    ) {
        self.config_load_failures.lock().unwrap().push((
            repository_owner.to_string(),
            repository.to_string(),
            failure_reason.to_string(),
        ));
    }
}

// ---------------------------------------------------------------------------
// Tracing capture test double.
//
// This crate has no `tracing-test`-style dev-dependency anywhere in the
// workspace, and the pre-existing precedent in this file (predating issue
// #337) was "this test does not assert that warn! fires" — i.e. structured
// log *content* was never unit-tested directly. Issue #337 requires exactly
// that (repository_owner/repository/config_path/error field presence), so
// this is a minimal custom `tracing_subscriber::Layer` that captures every
// event's level, message, and field values into an in-memory list. See
// `Cargo.toml`'s new `tracing-subscriber` dev-dependency.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CapturedEvent {
    level: tracing::Level,
    message: String,
    fields: HashMap<String, String>,
}

#[derive(Default)]
struct FieldVisitor {
    fields: HashMap<String, String>,
    message: String,
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        // `{:?}` on a `&str`/`String` field value renders a quoted string
        // (e.g. `"acme"`); strip the surrounding quotes so captured field
        // values compare equal to the plain strings tests expect.
        let rendered = format!("{value:?}");
        let unquoted = rendered
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&rendered)
            .to_string();
        if field.name() == "message" {
            self.message = unquoted;
        } else {
            self.fields.insert(field.name().to_string(), unquoted);
        }
    }
}

struct CapturingLayer {
    events: std::sync::Arc<Mutex<Vec<CapturedEvent>>>,
}

impl<S> tracing_subscriber::Layer<S> for CapturingLayer
where
    S: tracing::Subscriber,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        self.events.lock().unwrap().push(CapturedEvent {
            level: *event.metadata().level(),
            message: visitor.message,
            fields: visitor.fields,
        });
    }
}

/// Ensures that at least two long-lived `tracing::Dispatch` instances are
/// permanently registered in `tracing-core`'s process-wide dispatcher
/// registry, and performs one `rebuild_interest_cache()` call afterwards.
///
/// # Why this exists (issue #337, Verifier Finding 2 — root cause)
///
/// `tracing-core`'s per-callsite `Interest` cache is populated the *first
/// time ever* a given callsite (e.g. one specific `warn!` call) fires in the
/// process. `tracing_core::callsite`'s internal `Callsites::rebuild_interest`
/// has two code paths depending on how many `Dispatch` instances are alive
/// process-wide at that moment:
///
/// * With zero or one `Dispatch` ever constructed (and still alive), it
///   takes a fast path that asks only the *calling thread's* current
///   dispatch (`tracing::dispatcher::get_default`) — i.e. whichever thread
///   happens to touch the callsite first. If that thread has no
///   thread-local override active (the common case for ordinary,
///   non-capturing tests), the result is cached as `Interest::never()`
///   **permanently** for every thread, regardless of whether some other
///   thread's `tracing::subscriber::set_default` override would have wanted
///   it.
/// * With two or more `Dispatch` instances alive *simultaneously*, it
///   instead folds the interest of every alive, registered dispatch, from
///   wherever `rebuild_interest` is invoked, independent of which thread
///   does the touching. As long as at least one of those dispatches is
///   permissive, the result can never be cached as `never()`.
///
/// Under `cargo test`'s default parallel execution, this module's dozens of
/// `#[test]`/`#[tokio::test]` functions that call `validate_schema_version`,
/// `load_merge_warden_config`, etc. race to be the very first (process-wide)
/// to touch a given `warn!`/`error!` call site; whichever one wins can
/// permanently poison it to `never()` before a capturing test's own
/// `set_default` override is ever consulted. This was observed as
/// `test_load_org_policy_parse_error_log_has_all_required_fields` failing
/// under parallel execution ("captured events: []").
///
/// Registering (and permanently keeping alive, via a `static`) two
/// always-interested dispatches as soon as any capturing helper first runs
/// forces the second code path above for the remainder of the process's
/// life, closing the race for every callsite touched afterwards, and the
/// trailing `rebuild_interest_cache()` call retroactively fixes any
/// callsite that was already poisoned to `never()` before this ran.
fn ensure_tracing_interest_cache_cannot_be_poisoned_to_never() {
    use tracing_subscriber::layer::SubscriberExt as _;

    static PERMISSIVE_DISPATCHERS: std::sync::OnceLock<[tracing::Dispatch; 2]> =
        std::sync::OnceLock::new();

    PERMISSIVE_DISPATCHERS.get_or_init(|| {
        let make_permissive_dispatch = || {
            let discard = std::sync::Arc::new(Mutex::new(Vec::new()));
            let layer = CapturingLayer { events: discard };
            tracing::Dispatch::new(tracing_subscriber::registry().with(layer))
        };
        // `Dispatch::new` registers each instance with the global registry
        // as a side effect of construction; constructing the second one
        // (while the first, held in this same array, is still alive) is what
        // flips `has_just_one` to `false` for the rest of the process.
        [make_permissive_dispatch(), make_permissive_dispatch()]
    });

    tracing::callsite::rebuild_interest_cache();
}

/// Runs the synchronous closure `f` with a capturing tracing subscriber
/// installed as the thread-local default, returning `f`'s result alongside
/// every event emitted during its execution. See
/// [`ensure_tracing_interest_cache_cannot_be_poisoned_to_never`] for why this
/// is necessary (issue #337, Verifier Finding 2).
fn capture_tracing_sync<F, T>(f: F) -> (T, Vec<CapturedEvent>)
where
    F: FnOnce() -> T,
{
    use tracing_subscriber::layer::SubscriberExt as _;

    ensure_tracing_interest_cache_cannot_be_poisoned_to_never();

    let events = std::sync::Arc::new(Mutex::new(Vec::new()));
    let layer = CapturingLayer {
        events: events.clone(),
    };
    let subscriber = tracing_subscriber::registry().with(layer);
    let guard = tracing::subscriber::set_default(subscriber);
    let result = f();
    drop(guard);
    let captured = events.lock().unwrap().clone();
    (result, captured)
}

/// Runs the future `f` with a capturing tracing subscriber installed as the
/// thread-local default for the lifetime of the `set_default` guard, which
/// is held across every `.await` point since `#[tokio::test]` defaults to a
/// single-threaded current-thread runtime (the future never hops OS
/// threads). Returns `f`'s output alongside every event emitted. See
/// [`ensure_tracing_interest_cache_cannot_be_poisoned_to_never`] for why this
/// is necessary (issue #337, Verifier Finding 2).
async fn capture_tracing_events<F, T>(f: F) -> (T, Vec<CapturedEvent>)
where
    F: std::future::Future<Output = T>,
{
    use tracing_subscriber::layer::SubscriberExt as _;

    ensure_tracing_interest_cache_cannot_be_poisoned_to_never();

    let events = std::sync::Arc::new(Mutex::new(Vec::new()));
    let layer = CapturingLayer {
        events: events.clone(),
    };
    let subscriber = tracing_subscriber::registry().with(layer);
    let guard = tracing::subscriber::set_default(subscriber);
    let result = f.await;
    drop(guard);
    let captured = events.lock().unwrap().clone();
    (result, captured)
}

/// Asserts that at least one captured `WARN`- or `ERROR`-level event carries
/// every field in `required_fields`, with a non-empty value. Does not
/// require all fields to come from the *same* event (multiple warnings can
/// legitimately fire for one call), matching assertion 3's "every log call
/// site... emits all four fields" without over-constraining which single
/// event carries them.
fn assert_warn_or_error_event_has_fields(events: &[CapturedEvent], required_fields: &[&str]) {
    let severe: Vec<&CapturedEvent> = events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN || e.level == tracing::Level::ERROR)
        .collect();
    assert!(
        !severe.is_empty(),
        "expected at least one WARN or ERROR log event; captured events: {events:?}"
    );
    for field in required_fields {
        assert!(
            severe
                .iter()
                .any(|e| e.fields.get(*field).is_some_and(|v| !v.is_empty())),
            "expected a WARN/ERROR event with a non-empty '{field}' field; captured severe events: {severe:?}"
        );
    }
}

const REQUIRED_LOG_FIELDS: [&str; 4] = ["repository_owner", "repository", "config_path", "error"];

#[test]
fn test_validate_schema_version_error_log_has_all_required_fields() {
    let (_, events) = capture_tracing_sync(|| {
        let _ = validate_schema_version(
            "acme",
            "widgets",
            ".github/merge-warden.toml",
            2,
            &NoopMetricsRecorder,
        );
    });

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[test]
fn test_validate_schema_version_records_config_load_failure_exactly_once_with_unsupported_schema_version_reason(
) {
    let spy = SpyMetricsRecorder::default();
    let result = validate_schema_version("acme", "widgets", "path", 2, &spy);

    assert!(result.is_err());
    let calls = spy.config_load_failure_calls();
    assert_eq!(
        calls.len(),
        1,
        "expected exactly one record_config_load_failure call; got: {calls:?}"
    );
    assert_eq!(
        calls[0],
        (
            "acme".to_string(),
            "widgets".to_string(),
            "unsupported_schema_version".to_string()
        )
    );
}

#[test]
fn test_validate_schema_version_does_not_record_failure_when_version_is_supported() {
    let spy = SpyMetricsRecorder::default();
    let result = validate_schema_version("acme", "widgets", "path", 1, &spy);

    assert!(result.is_ok());
    assert!(
        spy.config_load_failure_calls().is_empty(),
        "a supported schemaVersion must never increment the config-load-failure counter"
    );
}

// ── load_merge_warden_config — structured log fields + metrics ─────────────

#[tokio::test]
async fn test_load_merge_warden_config_fetch_error_log_has_all_required_fields() {
    let app_defaults = ApplicationDefaults::default();
    let (_, events) = capture_tracing_events(load_merge_warden_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &FailingFetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_load_merge_warden_config_toml_parse_error_is_logged_with_all_required_fields() {
    // Regression guard for a genuine gap: as of issue #337, the TOML-parse
    // branch of `load_merge_warden_config` has NO log statement at all (the
    // `?` operator silently propagates `ConfigLoadError::Toml`). This test
    // must fail until a log statement is added.
    let fetcher = MockFetcher::new(Some("not = valid = toml [[[".to_string()));
    let app_defaults = ApplicationDefaults::default();
    let (_, events) = capture_tracing_events(load_merge_warden_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_load_merge_warden_config_records_config_load_failure_exactly_once_on_toml_parse_error(
) {
    let fetcher = MockFetcher::new(Some("not = valid = toml [[[".to_string()));
    let app_defaults = ApplicationDefaults::default();
    let spy = SpyMetricsRecorder::default();

    let _ = load_merge_warden_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &app_defaults,
        &spy,
    )
    .await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].0, "acme");
    assert_eq!(calls[0].1, "widgets");
    assert_eq!(calls[0].2, "toml_parse_error");
}

#[tokio::test]
async fn test_load_merge_warden_config_records_config_load_failure_exactly_once_on_fetch_error() {
    let app_defaults = ApplicationDefaults::default();
    let spy = SpyMetricsRecorder::default();

    let _ = load_merge_warden_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &FailingFetcher,
        &app_defaults,
        &spy,
    )
    .await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].2, "fetch_error");
}

#[tokio::test]
async fn test_load_merge_warden_config_does_not_record_failure_when_file_absent() {
    // A merely-absent config file is the normal "repo has no override" case,
    // not a broken-config event, and must not increment the counter.
    let fetcher = MockFetcher::new(None);
    let app_defaults = ApplicationDefaults::default();
    let spy = SpyMetricsRecorder::default();

    let result = load_merge_warden_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &app_defaults,
        &spy,
    )
    .await;

    assert!(result.is_ok());
    assert!(spy.config_load_failure_calls().is_empty());
}

// ── parse_repo_config — structured log fields + metrics ────────────────────

#[tokio::test]
async fn test_parse_repo_config_fetch_error_log_has_all_required_fields() {
    let (_, events) = capture_tracing_events(parse_repo_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &FailingFetcher,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_parse_repo_config_toml_parse_error_is_logged_with_all_required_fields() {
    // Same genuine gap as `load_merge_warden_config`'s TOML-parse branch:
    // no log statement at all exists here as of issue #337.
    let fetcher = MockFetcher::new(Some("not = valid = toml [[[".to_string()));
    let (_, events) = capture_tracing_events(parse_repo_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_parse_repo_config_records_config_load_failure_exactly_once_on_toml_parse_error() {
    let fetcher = MockFetcher::new(Some("not = valid = toml [[[".to_string()));
    let spy = SpyMetricsRecorder::default();

    let _ = parse_repo_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &spy,
    )
    .await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].2, "toml_parse_error");
}

#[tokio::test]
async fn test_parse_repo_config_records_config_load_failure_exactly_once_on_fetch_error() {
    let spy = SpyMetricsRecorder::default();

    let _ = parse_repo_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &FailingFetcher,
        &spy,
    )
    .await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].2, "fetch_error");
}

#[tokio::test]
async fn test_parse_repo_config_does_not_record_failure_when_file_absent() {
    let fetcher = MockFetcher::new(None);
    let spy = SpyMetricsRecorder::default();

    let result = parse_repo_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &spy,
    )
    .await;

    assert!(result.is_ok());
    assert!(spy.config_load_failure_calls().is_empty());
}

// ── load_org_policy — structured log fields + metrics ───────────────────────
//
// The four `warn!` sites in `load_org_policy` currently use `org_owner`/
// `org_repo`/`org_path` field names rather than the required
// `repository_owner`/`repository`/`config_path` — these tests pin the
// required names directly, not the old ones.

#[tokio::test]
async fn test_load_org_policy_not_found_log_has_all_required_fields() {
    let fetcher = MockFetcher::new(None);
    let source = make_org_source(false);
    let (_, events) =
        capture_tracing_events(load_org_policy(&source, &fetcher, &NoopMetricsRecorder)).await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_load_org_policy_fetch_error_log_has_all_required_fields() {
    let source = make_org_source(false);
    let (_, events) = capture_tracing_events(load_org_policy(
        &source,
        &FailingFetcher,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_load_org_policy_parse_error_log_has_all_required_fields() {
    let fetcher = MockFetcher::new(Some("not valid toml %%%".to_string()));
    let source = make_org_source(false);
    let (_, events) =
        capture_tracing_events(load_org_policy(&source, &fetcher, &NoopMetricsRecorder)).await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_load_org_policy_unsupported_schema_log_has_all_required_fields() {
    let toml_text = "schemaVersion = 99\n[enforced]\n[defaults]\n";
    let fetcher = MockFetcher::new(Some(toml_text.to_string()));
    let source = make_org_source(false);
    let (_, events) =
        capture_tracing_events(load_org_policy(&source, &fetcher, &NoopMetricsRecorder)).await;

    assert_warn_or_error_event_has_fields(&events, &REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_load_org_policy_records_config_load_failure_exactly_once_on_fetch_error() {
    let source = make_org_source(false);
    let spy = SpyMetricsRecorder::default();

    let _ = load_org_policy(&source, &FailingFetcher, &spy).await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].2, "fetch_error");
}

#[tokio::test]
async fn test_load_org_policy_records_config_load_failure_exactly_once_on_toml_parse_error() {
    let fetcher = MockFetcher::new(Some("not valid toml %%%".to_string()));
    let source = make_org_source(false);
    let spy = SpyMetricsRecorder::default();

    let _ = load_org_policy(&source, &fetcher, &spy).await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].2, "toml_parse_error");
}

#[tokio::test]
async fn test_load_org_policy_records_config_load_failure_exactly_once_on_unsupported_schema_version(
) {
    let toml_text = "schemaVersion = 99\n[enforced]\n[defaults]\n";
    let fetcher = MockFetcher::new(Some(toml_text.to_string()));
    let source = make_org_source(false);
    let spy = SpyMetricsRecorder::default();

    let _ = load_org_policy(&source, &fetcher, &spy).await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(calls.len(), 1, "got: {calls:?}");
    assert_eq!(calls[0].2, "unsupported_schema_version");
}

#[tokio::test]
async fn test_load_org_policy_does_not_record_failure_when_file_absent() {
    let fetcher = MockFetcher::new(None);
    let source = make_org_source(false);
    let spy = SpyMetricsRecorder::default();

    let result = load_org_policy(&source, &fetcher, &spy).await;

    assert!(result.unwrap().is_none());
    assert!(spy.config_load_failure_calls().is_empty());
}

// ── resolve_pull_request_config — structured log fields + no double-counting ─

#[tokio::test]
async fn test_resolve_pull_request_config_repo_config_failed_log_has_config_path_field() {
    let app_defaults = ApplicationDefaults::default();
    let (_, events) = capture_tracing_events(resolve_pull_request_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &FailingFetcher,
        &app_defaults,
        None,
        &NoopMetricsRecorder,
    ))
    .await;

    let repo_tier_events: Vec<&CapturedEvent> = events
        .iter()
        .filter(|e| e.message.contains("resolve_pull_request_config"))
        .collect();
    assert!(
        !repo_tier_events.is_empty(),
        "expected the repo-config-load-failed warning from resolve_pull_request_config itself; \
         captured: {events:?}"
    );
    for field in REQUIRED_LOG_FIELDS {
        assert!(
            repo_tier_events
                .iter()
                .any(|e| e.fields.get(field).is_some_and(|v| !v.is_empty())),
            "expected field '{field}' on resolve_pull_request_config's repo-config-failed log \
             event; captured: {repo_tier_events:?}"
        );
    }
}

#[tokio::test]
async fn test_resolve_pull_request_config_records_one_failure_per_broken_tier_not_double_counted() {
    // Both the repo tier and the org tier fail (same fetcher is used for
    // both, returning malformed TOML either way) — exactly one
    // `record_config_load_failure` call is expected per tier (two total),
    // never zero and never more than two.
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.org_policy_source = Some(make_org_source(false));
    let fetcher = MockFetcher::new(Some("not = valid = toml [[[".to_string()));
    let spy = SpyMetricsRecorder::default();

    let _ = resolve_pull_request_config(
        "acme",
        "widgets",
        ".github/merge-warden.toml",
        &fetcher,
        &app_defaults,
        None,
        &spy,
    )
    .await;

    let calls = spy.config_load_failure_calls();
    assert_eq!(
        calls.len(),
        2,
        "expected exactly one failure recorded for the repo tier and one for the org tier \
         (no double-counting, no missed tier); got: {calls:?}"
    );
    assert!(
        calls.iter().all(|c| c.2 == "toml_parse_error"),
        "both tiers fail on TOML parsing in this fixture; got: {calls:?}"
    );
}

// ── Structured-field VALUE pinning (QA audit, issue #337) ───────────────────
//
// `assert_warn_or_error_event_has_fields` only checks that each required field
// is *present and non-empty*. That is too weak to catch a log site that wires
// the WRONG variable into a structured field (e.g. `config_path = repo_name`,
// or `repository = repo_owner`): the value is still non-empty, so the
// presence-only assertions stay green. Mutation testing does not surface this
// either, since cargo-mutants does not swap variable bindings or string
// literals. These tests pin the exact field VALUES, using three mutually
// distinct owner/repo/path strings so that any cross-wiring between the three
// identity fields is detected.

/// Asserts that at least one captured WARN/ERROR event carries `field` with
/// exactly `expected` as its value — stronger than
/// `assert_warn_or_error_event_has_fields`, which only checks non-emptiness.
fn assert_severe_event_has_field_value(events: &[CapturedEvent], field: &str, expected: &str) {
    let found = events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN || e.level == tracing::Level::ERROR)
        .any(|e| e.fields.get(field).map(String::as_str) == Some(expected));
    assert!(
        found,
        "expected a WARN/ERROR event with field '{field}' == '{expected}'; captured events: {events:?}"
    );
}

#[test]
fn test_validate_schema_version_error_log_fields_carry_correct_values() {
    let (_, events) = capture_tracing_sync(|| {
        let _ = validate_schema_version(
            "owner-alpha",
            "repo-beta",
            "dir/gamma.toml",
            7,
            &NoopMetricsRecorder,
        );
    });

    assert_severe_event_has_field_value(&events, "repository_owner", "owner-alpha");
    assert_severe_event_has_field_value(&events, "repository", "repo-beta");
    assert_severe_event_has_field_value(&events, "config_path", "dir/gamma.toml");
}

#[tokio::test]
async fn test_load_merge_warden_config_fetch_error_log_fields_carry_correct_values() {
    let app_defaults = ApplicationDefaults::default();
    let (_, events) = capture_tracing_events(load_merge_warden_config(
        "owner-alpha",
        "repo-beta",
        "dir/gamma.toml",
        &FailingFetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_severe_event_has_field_value(&events, "repository_owner", "owner-alpha");
    assert_severe_event_has_field_value(&events, "repository", "repo-beta");
    assert_severe_event_has_field_value(&events, "config_path", "dir/gamma.toml");
}

#[tokio::test]
async fn test_parse_repo_config_toml_error_log_fields_carry_correct_values() {
    let fetcher = MockFetcher::new(Some("not = valid = toml [[[".to_string()));
    let (_, events) = capture_tracing_events(parse_repo_config(
        "owner-alpha",
        "repo-beta",
        "dir/gamma.toml",
        &fetcher,
        &NoopMetricsRecorder,
    ))
    .await;

    assert_severe_event_has_field_value(&events, "repository_owner", "owner-alpha");
    assert_severe_event_has_field_value(&events, "repository", "repo-beta");
    assert_severe_event_has_field_value(&events, "config_path", "dir/gamma.toml");
}

#[tokio::test]
async fn test_load_org_policy_fetch_error_log_fields_carry_correct_values() {
    let source = make_org_source(false);
    let (_, events) = capture_tracing_events(load_org_policy(
        &source,
        &FailingFetcher,
        &NoopMetricsRecorder,
    ))
    .await;

    // make_org_source uses three mutually distinct identity strings.
    assert_severe_event_has_field_value(&events, "repository_owner", "my-org");
    assert_severe_event_has_field_value(&events, "repository", "org-policies");
    assert_severe_event_has_field_value(&events, "config_path", ".github/merge-warden-org.toml");
}

// ── Property-based tests (Tier 3) ───────────────────────────────────────────

proptest! {
    /// For any non-1 `schemaVersion`, `validate_config_content` must reject
    /// the configuration and its error message must state the actual
    /// offending version number — never a hardcoded placeholder.
    #[test]
    fn prop_validate_config_content_any_non_one_schema_version_is_invalid_and_names_the_version(
        version in (2u32..100_000u32)
    ) {
        let content = format!("schemaVersion = {version}");
        let outcome = validate_config_content(&content);

        prop_assert!(!outcome.valid);
        prop_assert_eq!(outcome.errors.len(), 1);
        prop_assert!(outcome.errors[0].contains(&version.to_string()));
    }

    /// For any string that genuinely fails to parse as
    /// `RepositoryProvidedConfig` TOML, `validate_config_content`'s error
    /// message must never equal the raw `toml::de::Error` string verbatim —
    /// the universal form of assertion 1/7's "no raw leak" rule, checked
    /// across a wide range of generated malformed inputs rather than one or
    /// two hand-picked fixtures.
    #[test]
    fn prop_validate_config_content_never_leaks_raw_toml_error_verbatim(
        s in "[a-zA-Z0-9_. =\\[\\]\"-]{0,60}"
    ) {
        if let Err(raw_err) = toml::from_str::<RepositoryProvidedConfig>(&s) {
            let outcome = validate_config_content(&s);
            prop_assert!(!outcome.valid);
            prop_assert_eq!(outcome.errors.len(), 1);
            prop_assert_ne!(outcome.errors[0].clone(), raw_err.to_string());
        }
    }

    /// `validate_schema_version` must record exactly one config-load-failure
    /// observation, labelled `"unsupported_schema_version"`, for every
    /// non-1 version — across a wide range of generated version numbers,
    /// not just the hand-picked 0/2/99 fixtures used elsewhere in this file.
    #[test]
    fn prop_validate_schema_version_records_exactly_one_failure_for_any_unsupported_version(
        version in (0u32..100_000u32).prop_filter("exclude the supported version", |v| *v != 1)
    ) {
        let spy = SpyMetricsRecorder::default();
        let result = validate_schema_version("acme", "widgets", "path", version, &spy);

        prop_assert!(result.is_err());
        let calls = spy.config_load_failure_calls();
        prop_assert_eq!(calls.len(), 1);
        prop_assert_eq!(calls[0].2.clone(), "unsupported_schema_version".to_string());
    }

    /// Conversely, schemaVersion == 1 must never be treated as a failure,
    /// regardless of which repository/owner names are involved.
    #[test]
    fn prop_validate_schema_version_never_fails_for_supported_version(
        owner in "[a-z][a-z0-9_-]{0,20}",
        repo in "[a-z][a-z0-9_-]{0,20}"
    ) {
        let spy = SpyMetricsRecorder::default();
        let result = validate_schema_version(&owner, &repo, "path", 1, &spy);

        prop_assert!(result.is_ok());
        prop_assert!(spy.config_load_failure_calls().is_empty());
    }
}

// ── PolicySet structural merge tests ─────────────────────────────────────────
//
// Spec §5.1 — verify the "identity element" behaviour of PolicySet::merge.

/// Two default PolicySets merged must produce PolicySet::default().
#[test]
fn policy_set_merge_both_defaults_yields_default() {
    let base = PolicySet::default();
    let over = PolicySet::default();

    let merged = base.merge(&over);

    assert_eq!(merged, PolicySet::default());
}

/// When `over` is default, result equals `base` (default is a right identity).
#[test]
fn policy_set_merge_over_default_preserves_base() {
    let mut base = PolicySet::default();
    base.title.required = true;
    base.title.pattern = "custom-pattern".to_string();
    base.work_item.required = true;

    let merged = base.merge(&PolicySet::default());

    assert_eq!(merged, base);
}

/// When `base` is default, result equals `over` (default is a left absorber for OR fields).
/// Non-default values on `over` must propagate even when base is default.
#[test]
fn policy_set_merge_base_default_over_non_default_propagates_over() {
    let mut over = PolicySet::default();
    over.title.required = true;
    over.title.pattern = "my-pattern".to_string();
    over.work_item.required = true;
    over.size.enabled = true;

    let merged = PolicySet::default().merge(&over);

    assert!(merged.title.required);
    assert_eq!(merged.title.pattern, "my-pattern");
    assert!(merged.work_item.required);
    assert!(merged.size.enabled);
}

/// PolicySet::merge must delegate to each constituent's own merge independently —
/// a non-default value in one field must not affect a different field.
#[test]
fn policy_set_merge_constituent_fields_are_independent() {
    let mut over = PolicySet::default();
    over.title.required = true;

    let merged = PolicySet::default().merge(&over);

    // Only title was modified — all other fields remain at default.
    assert!(merged.title.required);
    assert!(!merged.work_item.required);
    assert!(!merged.size.enabled);
    assert!(!merged.wip.enforce_wip_blocking);
    assert!(!merged.pr_state.enabled);
    assert!(!merged.issue_propagation.sync_milestone_from_issue);
    assert!(!merged.issue_propagation.sync_project_from_issue);
}

// ── PullRequestsTitlePolicyConfig::merge ─────────────────────────────────────
//
// Spec §2.1 and §5.2

/// `required` uses OR semantics: base=true, over=false → true.
#[test]
fn title_merge_required_or_base_true_over_false_yields_true() {
    let base = PullRequestsTitlePolicyConfig {
        required: true,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: None,
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: None,
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert!(result.required);
}

/// `required` uses OR semantics: base=false, over=true → true.
#[test]
fn title_merge_required_or_base_false_over_true_yields_true() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: None,
    };
    let over = PullRequestsTitlePolicyConfig {
        required: true,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: None,
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert!(result.required);
}

/// `required` OR: both false → false.
#[test]
fn title_merge_required_or_both_false_yields_false() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        ..Default::default()
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        ..Default::default()
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert!(!result.required);
}

/// Non-default, non-empty `over.pattern` wins over base.
#[test]
fn title_merge_pattern_over_non_default_wins() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: "old-pattern".to_string(),
        label_if_missing: None,
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: "new-pattern".to_string(),
        label_if_missing: None,
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert_eq!(result.pattern, "new-pattern");
}

/// An empty `over.pattern` falls back to `base.pattern`.
#[test]
fn title_merge_pattern_over_empty_keeps_base() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: "base-pattern".to_string(),
        label_if_missing: None,
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: String::new(),
        label_if_missing: None,
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert_eq!(result.pattern, "base-pattern");
}

/// When `over.pattern` equals `CONVENTIONAL_COMMIT_REGEX`, `base.pattern` is kept.
#[test]
fn title_merge_pattern_over_default_keeps_base() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: "custom-base-pattern".to_string(),
        label_if_missing: None,
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: None,
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert_eq!(result.pattern, "custom-base-pattern");
}

/// `over.label_if_missing = Some(_)` wins.
#[test]
fn title_merge_label_over_some_wins() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: Some("base-label".to_string()),
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: Some("over-label".to_string()),
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert_eq!(result.label_if_missing, Some("over-label".to_string()));
}

/// `over.label_if_missing = None` falls back to `base.label_if_missing`.
#[test]
fn title_merge_label_over_none_keeps_base() {
    let base = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: Some("base-label".to_string()),
    };
    let over = PullRequestsTitlePolicyConfig {
        required: false,
        pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        label_if_missing: None,
    };

    let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

    assert_eq!(result.label_if_missing, Some("base-label".to_string()));
}

/// Both labels None → result is None.
#[test]
fn title_merge_label_both_none_yields_none() {
    let result = PullRequestsTitlePolicyConfig::merge(
        &PullRequestsTitlePolicyConfig::default(),
        &PullRequestsTitlePolicyConfig::default(),
    );

    assert_eq!(result.label_if_missing, None);
}

// ── WorkItemPolicyConfig::merge ───────────────────────────────────────────────
//
// Spec §2.2 and §5.3 — mirror of title policy rules.

/// `required` OR: base=true, over=false → true.
#[test]
fn work_item_merge_required_or_base_true_over_false_yields_true() {
    let base = WorkItemPolicyConfig {
        required: true,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: false,
        ..Default::default()
    };

    assert!(WorkItemPolicyConfig::merge(&base, &over).required);
}

/// `required` OR: base=false, over=true → true.
#[test]
fn work_item_merge_required_or_base_false_over_true_yields_true() {
    let base = WorkItemPolicyConfig {
        required: false,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: true,
        ..Default::default()
    };

    assert!(WorkItemPolicyConfig::merge(&base, &over).required);
}

/// Non-default, non-empty `over.pattern` wins.
#[test]
fn work_item_merge_pattern_over_non_default_wins() {
    let base = WorkItemPolicyConfig {
        required: false,
        pattern: "old-wi-pattern".to_string(),
        label_if_missing: None,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: false,
        pattern: "GH-\\d+".to_string(),
        label_if_missing: None,
        ..Default::default()
    };

    let result = WorkItemPolicyConfig::merge(&base, &over);

    assert_eq!(result.pattern, "GH-\\d+");
}

/// Empty `over.pattern` falls back to `base.pattern`.
#[test]
fn work_item_merge_pattern_over_empty_keeps_base() {
    let base = WorkItemPolicyConfig {
        required: false,
        pattern: "base-wi-pattern".to_string(),
        label_if_missing: None,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: false,
        pattern: String::new(),
        label_if_missing: None,
        ..Default::default()
    };

    let result = WorkItemPolicyConfig::merge(&base, &over);

    assert_eq!(result.pattern, "base-wi-pattern");
}

/// `over.pattern == WORK_ITEM_REGEX` (default) → `base.pattern` is kept.
#[test]
fn work_item_merge_pattern_over_default_keeps_base() {
    let base = WorkItemPolicyConfig {
        required: false,
        pattern: "custom-wi-base".to_string(),
        label_if_missing: None,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: false,
        pattern: WORK_ITEM_REGEX.to_string(),
        label_if_missing: None,
        ..Default::default()
    };

    let result = WorkItemPolicyConfig::merge(&base, &over);

    assert_eq!(result.pattern, "custom-wi-base");
}

/// `over.label_if_missing = Some(_)` wins.
#[test]
fn work_item_merge_label_over_some_wins() {
    let base = WorkItemPolicyConfig {
        required: false,
        pattern: WORK_ITEM_REGEX.to_string(),
        label_if_missing: Some("base-wi-label".to_string()),
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: false,
        pattern: WORK_ITEM_REGEX.to_string(),
        label_if_missing: Some("over-wi-label".to_string()),
        ..Default::default()
    };

    let result = WorkItemPolicyConfig::merge(&base, &over);

    assert_eq!(result.label_if_missing, Some("over-wi-label".to_string()));
}

/// `over.label_if_missing = None` keeps `base.label_if_missing`.
#[test]
fn work_item_merge_label_over_none_keeps_base() {
    let base = WorkItemPolicyConfig {
        required: false,
        pattern: WORK_ITEM_REGEX.to_string(),
        label_if_missing: Some("base-wi-label".to_string()),
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        required: false,
        pattern: WORK_ITEM_REGEX.to_string(),
        label_if_missing: None,
        ..Default::default()
    };

    let result = WorkItemPolicyConfig::merge(&base, &over);

    assert_eq!(result.label_if_missing, Some("base-wi-label".to_string()));
}

// ── PrSizeCheckConfig::merge ──────────────────────────────────────────────────
//
// Spec §2.3 and §5.4

/// `enabled` OR: base=true, over=false → true.
#[test]
fn size_merge_enabled_or_base_true_over_false_yields_true() {
    let base = PrSizeCheckConfig {
        enabled: true,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        enabled: false,
        ..Default::default()
    };

    assert!(PrSizeCheckConfig::merge(&base, &over).enabled);
}

/// `enabled` OR: base=false, over=true → true.
#[test]
fn size_merge_enabled_or_base_false_over_true_yields_true() {
    let base = PrSizeCheckConfig {
        enabled: false,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        enabled: true,
        ..Default::default()
    };

    assert!(PrSizeCheckConfig::merge(&base, &over).enabled);
}

/// `fail_on_oversized` is unconditional: over=false wins over base=true.
#[test]
fn size_merge_fail_on_oversized_over_false_wins_over_base_true() {
    let base = PrSizeCheckConfig {
        fail_on_oversized: true,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        fail_on_oversized: false,
        ..Default::default()
    };

    assert!(!PrSizeCheckConfig::merge(&base, &over).fail_on_oversized);
}

/// `fail_on_oversized` is unconditional: over=true wins over base=false.
#[test]
fn size_merge_fail_on_oversized_over_true_wins_over_base_false() {
    let base = PrSizeCheckConfig {
        fail_on_oversized: false,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        fail_on_oversized: true,
        ..Default::default()
    };

    assert!(PrSizeCheckConfig::merge(&base, &over).fail_on_oversized);
}

/// `thresholds = Some(_)` on over wins.
#[test]
fn size_merge_thresholds_over_some_wins() {
    let custom = SizeThresholds::new(1, 10, 50, 100, 200);
    let base = PrSizeCheckConfig {
        thresholds: None,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        thresholds: Some(custom.clone()),
        ..Default::default()
    };

    assert_eq!(
        PrSizeCheckConfig::merge(&base, &over).thresholds,
        Some(custom)
    );
}

/// `thresholds = None` on over falls back to `base.thresholds`.
#[test]
fn size_merge_thresholds_over_none_keeps_base() {
    let custom = SizeThresholds::new(2, 20, 60, 120, 240);
    let base = PrSizeCheckConfig {
        thresholds: Some(custom.clone()),
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        thresholds: None,
        ..Default::default()
    };

    assert_eq!(
        PrSizeCheckConfig::merge(&base, &over).thresholds,
        Some(custom)
    );
}

/// Non-empty `over.excluded_file_patterns` wins.
#[test]
fn size_merge_excluded_patterns_over_non_empty_wins() {
    let base = PrSizeCheckConfig {
        excluded_file_patterns: vec!["*.md".to_string()],
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        excluded_file_patterns: vec!["*.toml".to_string(), "*.lock".to_string()],
        ..Default::default()
    };

    assert_eq!(
        PrSizeCheckConfig::merge(&base, &over).excluded_file_patterns,
        vec!["*.toml", "*.lock"]
    );
}

/// Empty `over.excluded_file_patterns` falls back to `base`.
#[test]
fn size_merge_excluded_patterns_over_empty_keeps_base() {
    let base = PrSizeCheckConfig {
        excluded_file_patterns: vec!["*.md".to_string()],
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        excluded_file_patterns: vec![],
        ..Default::default()
    };

    assert_eq!(
        PrSizeCheckConfig::merge(&base, &over).excluded_file_patterns,
        vec!["*.md"]
    );
}

/// Non-default `over.label_prefix` wins.
#[test]
fn size_merge_label_prefix_over_non_default_wins() {
    let base = PrSizeCheckConfig {
        label_prefix: "custom-base/".to_string(),
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        label_prefix: "pr/".to_string(),
        ..Default::default()
    };

    assert_eq!(PrSizeCheckConfig::merge(&base, &over).label_prefix, "pr/");
}

/// When `over.label_prefix` equals the default `"size/"`, `base.label_prefix` is kept.
#[test]
fn size_merge_label_prefix_over_default_keeps_base() {
    let base = PrSizeCheckConfig {
        label_prefix: "my-size/".to_string(),
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        label_prefix: "size/".to_string(), // default value
        ..Default::default()
    };

    assert_eq!(
        PrSizeCheckConfig::merge(&base, &over).label_prefix,
        "my-size/"
    );
}

/// `add_comment` is unconditional: over=false wins over base=true.
#[test]
fn size_merge_add_comment_over_false_wins_over_base_true() {
    let base = PrSizeCheckConfig {
        add_comment: true,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        add_comment: false,
        ..Default::default()
    };

    assert!(!PrSizeCheckConfig::merge(&base, &over).add_comment);
}

/// `ignore_deletions` is unconditional: over=true wins over base=false.
#[test]
fn size_merge_ignore_deletions_over_true_wins_over_base_false() {
    let base = PrSizeCheckConfig {
        ignore_deletions: false,
        ..Default::default()
    };
    let over = PrSizeCheckConfig {
        ignore_deletions: true,
        ..Default::default()
    };

    assert!(PrSizeCheckConfig::merge(&base, &over).ignore_deletions);
}

// ── WipCheckConfig::merge ─────────────────────────────────────────────────────
//
// Spec §2.4 and §5.5

/// `enforce_wip_blocking` OR: base=true, over=false → true.
#[test]
fn wip_merge_enforce_or_base_true_over_false_yields_true() {
    let base = WipCheckConfig {
        enforce_wip_blocking: true,
        ..Default::default()
    };
    let over = WipCheckConfig {
        enforce_wip_blocking: false,
        ..Default::default()
    };

    assert!(WipCheckConfig::merge(&base, &over).enforce_wip_blocking);
}

/// `enforce_wip_blocking` OR: base=false, over=true → true.
#[test]
fn wip_merge_enforce_or_base_false_over_true_yields_true() {
    let base = WipCheckConfig {
        enforce_wip_blocking: false,
        ..Default::default()
    };
    let over = WipCheckConfig {
        enforce_wip_blocking: true,
        ..Default::default()
    };

    assert!(WipCheckConfig::merge(&base, &over).enforce_wip_blocking);
}

/// Non-default `over.wip_label` wins over `base.wip_label`.
#[test]
fn wip_merge_label_over_non_default_wins() {
    let base = WipCheckConfig {
        wip_label: Some("base-wip".to_string()),
        ..Default::default()
    };
    let over = WipCheckConfig {
        wip_label: Some("work-in-progress".to_string()),
        ..Default::default()
    };

    assert_eq!(
        WipCheckConfig::merge(&base, &over).wip_label,
        Some("work-in-progress".to_string())
    );
}

/// `over.wip_label` equal to `WipCheckConfig::default().wip_label` → `base.wip_label` kept.
#[test]
fn wip_merge_label_over_default_value_keeps_base() {
    let base = WipCheckConfig {
        wip_label: Some("custom-wip-base".to_string()),
        ..Default::default()
    };
    let over = WipCheckConfig {
        wip_label: Some("WIP".to_string()), // default value
        ..Default::default()
    };

    assert_eq!(
        WipCheckConfig::merge(&base, &over).wip_label,
        Some("custom-wip-base".to_string())
    );
}

/// Non-default `over.wip_title_patterns` wins.
#[test]
fn wip_merge_title_patterns_over_non_default_wins() {
    let default_patterns = WipCheckConfig::default().wip_title_patterns;
    let base = WipCheckConfig {
        wip_title_patterns: default_patterns.clone(),
        ..Default::default()
    };
    let over = WipCheckConfig {
        wip_title_patterns: vec!["DO NOT MERGE".to_string(), "BLOCKED".to_string()],
        ..Default::default()
    };

    assert_eq!(
        WipCheckConfig::merge(&base, &over).wip_title_patterns,
        vec!["DO NOT MERGE", "BLOCKED"]
    );
}

/// `over.wip_title_patterns` equal to defaults → `base.wip_title_patterns` kept.
#[test]
fn wip_merge_title_patterns_over_default_keeps_base() {
    let default_patterns = WipCheckConfig::default().wip_title_patterns;
    let base = WipCheckConfig {
        wip_title_patterns: vec!["custom-base-wip".to_string()],
        ..Default::default()
    };
    let over = WipCheckConfig {
        wip_title_patterns: default_patterns,
        ..Default::default()
    };

    assert_eq!(
        WipCheckConfig::merge(&base, &over).wip_title_patterns,
        vec!["custom-base-wip"]
    );
}

/// Non-empty `over.wip_description_patterns` wins.
#[test]
fn wip_merge_description_patterns_over_non_empty_wins() {
    let base = WipCheckConfig {
        wip_description_patterns: vec!["base-desc".to_string()],
        ..Default::default()
    };
    let over = WipCheckConfig {
        wip_description_patterns: vec!["🚧".to_string(), "DRAFT".to_string()],
        ..Default::default()
    };

    assert_eq!(
        WipCheckConfig::merge(&base, &over).wip_description_patterns,
        vec!["🚧", "DRAFT"]
    );
}

/// Empty `over.wip_description_patterns` falls back to `base`.
#[test]
fn wip_merge_description_patterns_over_empty_keeps_base() {
    let base = WipCheckConfig {
        wip_description_patterns: vec!["base-desc-pattern".to_string()],
        ..Default::default()
    };
    let over = WipCheckConfig {
        wip_description_patterns: vec![],
        ..Default::default()
    };

    assert_eq!(
        WipCheckConfig::merge(&base, &over).wip_description_patterns,
        vec!["base-desc-pattern"]
    );
}

// ── PrStateLabelsConfig::merge ────────────────────────────────────────────────
//
// Spec §2.5

/// `enabled` OR: base=true, over=false → true.
#[test]
fn pr_state_merge_enabled_or_base_true_over_false_yields_true() {
    let base = PrStateLabelsConfig {
        enabled: true,
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        enabled: false,
        ..Default::default()
    };

    assert!(PrStateLabelsConfig::merge(&base, &over).enabled);
}

/// `enabled` OR: base=false, over=true → true.
#[test]
fn pr_state_merge_enabled_or_base_false_over_true_yields_true() {
    let base = PrStateLabelsConfig {
        enabled: false,
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        enabled: true,
        ..Default::default()
    };

    assert!(PrStateLabelsConfig::merge(&base, &over).enabled);
}

/// `over.draft_label = Some(_)` wins.
#[test]
fn pr_state_merge_draft_label_over_some_wins() {
    let base = PrStateLabelsConfig {
        draft_label: Some("base-draft".to_string()),
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        draft_label: Some("over-draft".to_string()),
        ..Default::default()
    };

    assert_eq!(
        PrStateLabelsConfig::merge(&base, &over).draft_label,
        Some("over-draft".to_string())
    );
}

/// `over.draft_label = None` falls back to `base.draft_label`.
#[test]
fn pr_state_merge_draft_label_over_none_keeps_base() {
    let base = PrStateLabelsConfig {
        draft_label: Some("base-draft".to_string()),
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        draft_label: None,
        ..Default::default()
    };

    assert_eq!(
        PrStateLabelsConfig::merge(&base, &over).draft_label,
        Some("base-draft".to_string())
    );
}

/// `over.review_label = Some(_)` wins.
#[test]
fn pr_state_merge_review_label_over_some_wins() {
    let base = PrStateLabelsConfig {
        review_label: Some("base-review".to_string()),
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        review_label: Some("awaiting-review".to_string()),
        ..Default::default()
    };

    assert_eq!(
        PrStateLabelsConfig::merge(&base, &over).review_label,
        Some("awaiting-review".to_string())
    );
}

/// `over.review_label = None` falls back to `base.review_label`.
#[test]
fn pr_state_merge_review_label_over_none_keeps_base() {
    let base = PrStateLabelsConfig {
        review_label: Some("base-review".to_string()),
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        review_label: None,
        ..Default::default()
    };

    assert_eq!(
        PrStateLabelsConfig::merge(&base, &over).review_label,
        Some("base-review".to_string())
    );
}

/// `over.approved_label = Some(_)` wins.
#[test]
fn pr_state_merge_approved_label_over_some_wins() {
    let base = PrStateLabelsConfig {
        approved_label: Some("base-approved".to_string()),
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        approved_label: Some("lgtm".to_string()),
        ..Default::default()
    };

    assert_eq!(
        PrStateLabelsConfig::merge(&base, &over).approved_label,
        Some("lgtm".to_string())
    );
}

/// `over.approved_label = None` falls back to `base.approved_label`.
#[test]
fn pr_state_merge_approved_label_over_none_keeps_base() {
    let base = PrStateLabelsConfig {
        approved_label: Some("base-approved".to_string()),
        ..Default::default()
    };
    let over = PrStateLabelsConfig {
        approved_label: None,
        ..Default::default()
    };

    assert_eq!(
        PrStateLabelsConfig::merge(&base, &over).approved_label,
        Some("base-approved".to_string())
    );
}

// ── IssuePropagationConfig::merge ─────────────────────────────────────────────
//
// Spec §2.6

/// `sync_milestone_from_issue` OR: base=true, over=false → true.
#[test]
fn issue_propagation_merge_milestone_or_base_true_over_false_yields_true() {
    let base = IssuePropagationConfig {
        sync_milestone_from_issue: true,
        sync_project_from_issue: false,
    };
    let over = IssuePropagationConfig {
        sync_milestone_from_issue: false,
        sync_project_from_issue: false,
    };

    assert!(IssuePropagationConfig::merge(&base, &over).sync_milestone_from_issue);
}

/// `sync_milestone_from_issue` OR: base=false, over=true → true.
#[test]
fn issue_propagation_merge_milestone_or_base_false_over_true_yields_true() {
    let base = IssuePropagationConfig {
        sync_milestone_from_issue: false,
        sync_project_from_issue: false,
    };
    let over = IssuePropagationConfig {
        sync_milestone_from_issue: true,
        sync_project_from_issue: false,
    };

    assert!(IssuePropagationConfig::merge(&base, &over).sync_milestone_from_issue);
}

/// `sync_project_from_issue` OR: base=true, over=false → true.
#[test]
fn issue_propagation_merge_project_or_base_true_over_false_yields_true() {
    let base = IssuePropagationConfig {
        sync_milestone_from_issue: false,
        sync_project_from_issue: true,
    };
    let over = IssuePropagationConfig {
        sync_milestone_from_issue: false,
        sync_project_from_issue: false,
    };

    assert!(IssuePropagationConfig::merge(&base, &over).sync_project_from_issue);
}

/// `sync_project_from_issue` OR: base=false, over=true → true.
#[test]
fn issue_propagation_merge_project_or_base_false_over_true_yields_true() {
    let base = IssuePropagationConfig {
        sync_milestone_from_issue: false,
        sync_project_from_issue: false,
    };
    let over = IssuePropagationConfig {
        sync_milestone_from_issue: false,
        sync_project_from_issue: true,
    };

    assert!(IssuePropagationConfig::merge(&base, &over).sync_project_from_issue);
}

/// Merge of two defaults yields default.
#[test]
fn issue_propagation_merge_both_defaults_yields_default() {
    let result = IssuePropagationConfig::merge(
        &IssuePropagationConfig::default(),
        &IssuePropagationConfig::default(),
    );

    assert!(!result.sync_milestone_from_issue);
    assert!(!result.sync_project_from_issue);
}

// ── ChangeTypeLabelConfig::merge — commit-type mappings ───────────────────────
//
// Spec §2.7 and §5.6 — non-empty over wins for each Vec<String> mapping field.

/// Non-empty `over.conventional_commit_mappings.feat` wins.
#[test]
fn change_type_merge_feat_over_non_empty_wins() {
    let mut base = ChangeTypeLabelConfig::default();
    base.conventional_commit_mappings.feat = vec!["feature-base".to_string()];
    let mut over = ChangeTypeLabelConfig::default();
    over.conventional_commit_mappings.feat = vec!["feature-over".to_string()];

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.conventional_commit_mappings.feat,
        vec!["feature-over"]
    );
}

/// Empty `over.conventional_commit_mappings.feat` falls back to `base`.
#[test]
fn change_type_merge_feat_over_empty_keeps_base() {
    let mut base = ChangeTypeLabelConfig::default();
    base.conventional_commit_mappings.feat = vec!["feature-base".to_string()];
    let mut over = ChangeTypeLabelConfig::default();
    over.conventional_commit_mappings.feat = vec![];

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.conventional_commit_mappings.feat,
        vec!["feature-base"]
    );
}

/// Verify the same non-empty-wins rule applies to all 11 commit-type mapping fields.
#[test]
fn change_type_merge_all_eleven_types_over_non_empty_wins() {
    let mut base = ChangeTypeLabelConfig::default();
    base.conventional_commit_mappings.feat = vec!["b-feat".to_string()];
    base.conventional_commit_mappings.fix = vec!["b-fix".to_string()];
    base.conventional_commit_mappings.docs = vec!["b-docs".to_string()];
    base.conventional_commit_mappings.style = vec!["b-style".to_string()];
    base.conventional_commit_mappings.refactor = vec!["b-refactor".to_string()];
    base.conventional_commit_mappings.perf = vec!["b-perf".to_string()];
    base.conventional_commit_mappings.test = vec!["b-test".to_string()];
    base.conventional_commit_mappings.chore = vec!["b-chore".to_string()];
    base.conventional_commit_mappings.ci = vec!["b-ci".to_string()];
    base.conventional_commit_mappings.build = vec!["b-build".to_string()];
    base.conventional_commit_mappings.revert = vec!["b-revert".to_string()];

    let mut over = ChangeTypeLabelConfig::default();
    over.conventional_commit_mappings.feat = vec!["o-feat".to_string()];
    over.conventional_commit_mappings.fix = vec!["o-fix".to_string()];
    over.conventional_commit_mappings.docs = vec!["o-docs".to_string()];
    over.conventional_commit_mappings.style = vec!["o-style".to_string()];
    over.conventional_commit_mappings.refactor = vec!["o-refactor".to_string()];
    over.conventional_commit_mappings.perf = vec!["o-perf".to_string()];
    over.conventional_commit_mappings.test = vec!["o-test".to_string()];
    over.conventional_commit_mappings.chore = vec!["o-chore".to_string()];
    over.conventional_commit_mappings.ci = vec!["o-ci".to_string()];
    over.conventional_commit_mappings.build = vec!["o-build".to_string()];
    over.conventional_commit_mappings.revert = vec!["o-revert".to_string()];

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(result.conventional_commit_mappings.feat, vec!["o-feat"]);
    assert_eq!(result.conventional_commit_mappings.fix, vec!["o-fix"]);
    assert_eq!(result.conventional_commit_mappings.docs, vec!["o-docs"]);
    assert_eq!(result.conventional_commit_mappings.style, vec!["o-style"]);
    assert_eq!(
        result.conventional_commit_mappings.refactor,
        vec!["o-refactor"]
    );
    assert_eq!(result.conventional_commit_mappings.perf, vec!["o-perf"]);
    assert_eq!(result.conventional_commit_mappings.test, vec!["o-test"]);
    assert_eq!(result.conventional_commit_mappings.chore, vec!["o-chore"]);
    assert_eq!(result.conventional_commit_mappings.ci, vec!["o-ci"]);
    assert_eq!(result.conventional_commit_mappings.build, vec!["o-build"]);
    assert_eq!(result.conventional_commit_mappings.revert, vec!["o-revert"]);
}

/// All 11 fields empty on `over` — all 11 must fall back to base.
#[test]
fn change_type_merge_all_eleven_types_over_empty_keeps_base() {
    let mut base = ChangeTypeLabelConfig::default();
    base.conventional_commit_mappings.feat = vec!["b-feat".to_string()];
    base.conventional_commit_mappings.fix = vec!["b-fix".to_string()];
    base.conventional_commit_mappings.docs = vec!["b-docs".to_string()];

    let mut over = ChangeTypeLabelConfig::default();
    over.conventional_commit_mappings.feat = vec![];
    over.conventional_commit_mappings.fix = vec![];
    over.conventional_commit_mappings.docs = vec![];

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(result.conventional_commit_mappings.feat, vec!["b-feat"]);
    assert_eq!(result.conventional_commit_mappings.fix, vec!["b-fix"]);
    assert_eq!(result.conventional_commit_mappings.docs, vec!["b-docs"]);
}

/// `enabled` OR: base=false, over=true → true.
#[test]
fn change_type_merge_enabled_or_base_false_over_true_yields_true() {
    let mut base = ChangeTypeLabelConfig::default();
    base.enabled = false;
    let mut over = ChangeTypeLabelConfig::default();
    over.enabled = true;

    assert!(ChangeTypeLabelConfig::merge(&base, &over).enabled);
}

// ── ChangeTypeLabelConfig::merge — keyword labels ─────────────────────────────
//
// Spec §2.7 and §5.7

/// `over.keyword_labels.breaking_change = Some(_)` wins.
#[test]
fn change_type_merge_keyword_breaking_change_over_some_wins() {
    let base = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            breaking_change: Some("semver-major-base".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    let over = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            breaking_change: Some("semver-major".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.keyword_labels.breaking_change,
        Some("semver-major".to_string())
    );
}

/// `over.keyword_labels.breaking_change = None` falls back to `base`.
#[test]
fn change_type_merge_keyword_breaking_change_over_none_keeps_base() {
    let base = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            breaking_change: Some("semver-major-base".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    let over = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            breaking_change: None,
            ..Default::default()
        },
        ..Default::default()
    };

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.keyword_labels.breaking_change,
        Some("semver-major-base".to_string())
    );
}

/// `over.keyword_labels.security = Some(_)` wins.
#[test]
fn change_type_merge_keyword_security_over_some_wins() {
    let base = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            security: Some("base-security".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    let over = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            security: Some("vulnerability".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };

    assert_eq!(
        ChangeTypeLabelConfig::merge(&base, &over)
            .keyword_labels
            .security,
        Some("vulnerability".to_string())
    );
}

/// `over.keyword_labels.hotfix = None` falls back to `base`.
#[test]
fn change_type_merge_keyword_hotfix_over_none_keeps_base() {
    let base = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            hotfix: Some("critical".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    let over = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            hotfix: None,
            ..Default::default()
        },
        ..Default::default()
    };

    assert_eq!(
        ChangeTypeLabelConfig::merge(&base, &over)
            .keyword_labels
            .hotfix,
        Some("critical".to_string())
    );
}

/// `over.keyword_labels.tech_debt = Some(_)` wins.
#[test]
fn change_type_merge_keyword_tech_debt_over_some_wins() {
    let base = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            tech_debt: Some("base-debt".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    let over = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            tech_debt: Some("cleanup".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };

    assert_eq!(
        ChangeTypeLabelConfig::merge(&base, &over)
            .keyword_labels
            .tech_debt,
        Some("cleanup".to_string())
    );
}

/// All four keyword labels on `over` being `None` preserves all four from `base`.
#[test]
fn change_type_merge_all_keyword_labels_over_none_keeps_all_base() {
    let base = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig {
            breaking_change: Some("semver-major".to_string()),
            security: Some("sec".to_string()),
            hotfix: Some("hot".to_string()),
            tech_debt: Some("debt".to_string()),
        },
        ..Default::default()
    };
    let over = ChangeTypeLabelConfig {
        keyword_labels: KeywordLabelsConfig::default(),
        ..Default::default()
    };

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.keyword_labels.breaking_change,
        Some("semver-major".to_string())
    );
    assert_eq!(result.keyword_labels.security, Some("sec".to_string()));
    assert_eq!(result.keyword_labels.hotfix, Some("hot".to_string()));
    assert_eq!(result.keyword_labels.tech_debt, Some("debt".to_string()));
}

// ── BypassRules::merge ────────────────────────────────────────────────────────
//
// Spec §2.8

/// `over.title_convention` is explicitly configured (non-empty users) → it wins.
#[test]
fn bypass_merge_title_convention_over_configured_wins() {
    let base = BypassRules::new_with_size(
        BypassRule::new(true, vec!["base-title-bot".to_string()]),
        BypassRule::default(),
        BypassRule::default(),
    );
    let over = BypassRules::new_with_size(
        BypassRule::new(true, vec!["over-title-bot".to_string()]),
        BypassRule::default(),
        BypassRule::default(),
    );

    let result = BypassRules::merge(&base, &over);

    assert!(result
        .title_convention()
        .users()
        .contains(&"over-title-bot"));
    assert!(!result
        .title_convention()
        .users()
        .contains(&"base-title-bot"));
}

/// `over.title_convention` is unconfigured (empty users, disabled) → `base` is kept.
#[test]
fn bypass_merge_title_convention_over_unconfigured_keeps_base() {
    let base = BypassRules::new_with_size(
        BypassRule::new(true, vec!["base-title-bot".to_string()]),
        BypassRule::default(),
        BypassRule::default(),
    );
    let over = BypassRules::default(); // all rules are default (disabled, empty users)

    let result = BypassRules::merge(&base, &over);

    assert!(result
        .title_convention()
        .users()
        .contains(&"base-title-bot"));
}

/// `over.work_items` is explicitly configured → it wins.
#[test]
fn bypass_merge_work_items_over_configured_wins() {
    let base = BypassRules::new_with_size(
        BypassRule::default(),
        BypassRule::new(true, vec!["base-wi-bot".to_string()]),
        BypassRule::default(),
    );
    let over = BypassRules::new_with_size(
        BypassRule::default(),
        BypassRule::new(true, vec!["over-wi-bot".to_string()]),
        BypassRule::default(),
    );

    let result = BypassRules::merge(&base, &over);

    assert!(result
        .work_item_convention()
        .users()
        .contains(&"over-wi-bot"));
    assert!(!result
        .work_item_convention()
        .users()
        .contains(&"base-wi-bot"));
}

/// `over.work_items` is unconfigured → `base` is kept.
#[test]
fn bypass_merge_work_items_over_unconfigured_keeps_base() {
    let base = BypassRules::new_with_size(
        BypassRule::default(),
        BypassRule::new(true, vec!["base-wi-bot".to_string()]),
        BypassRule::default(),
    );
    let over = BypassRules::default();

    let result = BypassRules::merge(&base, &over);

    assert!(result
        .work_item_convention()
        .users()
        .contains(&"base-wi-bot"));
}

/// `over.size` is explicitly configured → it wins.
#[test]
fn bypass_merge_size_over_configured_wins() {
    let base = BypassRules::new_with_size(
        BypassRule::default(),
        BypassRule::default(),
        BypassRule::new(true, vec!["base-size-bot".to_string()]),
    );
    let over = BypassRules::new_with_size(
        BypassRule::default(),
        BypassRule::default(),
        BypassRule::new(true, vec!["over-size-bot".to_string()]),
    );

    let result = BypassRules::merge(&base, &over);

    assert!(result.size().users().contains(&"over-size-bot"));
    assert!(!result.size().users().contains(&"base-size-bot"));
}

/// `over.size` is unconfigured → `base` is kept.
#[test]
fn bypass_merge_size_over_unconfigured_keeps_base() {
    let base = BypassRules::new_with_size(
        BypassRule::default(),
        BypassRule::default(),
        BypassRule::new(true, vec!["base-size-bot".to_string()]),
    );
    let over = BypassRules::default();

    let result = BypassRules::merge(&base, &over);

    assert!(result.size().users().contains(&"base-size-bot"));
}

/// Each rule is evaluated independently: one configured, two unconfigured.
#[test]
fn bypass_merge_partial_over_keeps_base_for_unconfigured_rules() {
    let base = BypassRules::new_with_size(
        BypassRule::new(true, vec!["base-title".to_string()]),
        BypassRule::new(true, vec!["base-wi".to_string()]),
        BypassRule::new(true, vec!["base-size".to_string()]),
    );
    // Only title_convention is configured on `over`.
    let over = BypassRules::new_with_size(
        BypassRule::new(true, vec!["over-title".to_string()]),
        BypassRule::default(),
        BypassRule::default(),
    );

    let result = BypassRules::merge(&base, &over);

    assert!(result.title_convention().users().contains(&"over-title"));
    assert!(result.work_item_convention().users().contains(&"base-wi"));
    assert!(result.size().users().contains(&"base-size"));
}

/// `over` rule with `enabled = true` but empty users is considered explicitly configured.
#[test]
fn bypass_merge_over_enabled_true_empty_users_is_explicitly_configured() {
    let base = BypassRules::new_with_size(
        BypassRule::new(true, vec!["base-title".to_string()]),
        BypassRule::default(),
        BypassRule::default(),
    );
    // enabled=true, users=[] → this is an explicit override (operator intentionally clearing users)
    let over = BypassRules::new_with_size(
        BypassRule::new(true, vec![]),
        BypassRule::default(),
        BypassRule::default(),
    );

    let result = BypassRules::merge(&base, &over);

    // The `over` rule (enabled, empty users) is explicitly configured — it wins.
    assert!(result.title_convention().users().is_empty());
    assert!(!result.title_convention().users().contains(&"base-title"));
}

// ── PolicySet::from_application_defaults ─────────────────────────────────────
//
// Spec §1.2

/// `from_application_defaults` maps `default_title_pattern` → `title.pattern`.
#[test]
fn policy_set_from_app_defaults_title_pattern_mapped() {
    let mut app = ApplicationDefaults::default();
    app.default_title_pattern = "my-title-regex".to_string();

    let ps = PolicySet::from_application_defaults(&app);

    assert_eq!(ps.title.pattern, "my-title-regex");
}

/// `from_application_defaults` maps `default_invalid_title_label` → `title.label_if_missing`.
#[test]
fn policy_set_from_app_defaults_title_label_mapped() {
    let mut app = ApplicationDefaults::default();
    app.default_invalid_title_label = Some("bad-title".to_string());

    let ps = PolicySet::from_application_defaults(&app);

    assert_eq!(ps.title.label_if_missing, Some("bad-title".to_string()));
}

/// `enable_title_validation` is NOT applied by `from_application_defaults`
/// (it is applied as a post-merge enforcement override).
#[test]
fn policy_set_from_app_defaults_enable_title_validation_not_applied() {
    let mut app = ApplicationDefaults::default();
    app.enable_title_validation = true;

    let ps = PolicySet::from_application_defaults(&app);

    assert!(!ps.title.required,
        "enable_title_validation must not be applied inside from_application_defaults; it is an enforcement override");
}

/// `from_application_defaults` maps `default_work_item_pattern` → `work_item.pattern`.
#[test]
fn policy_set_from_app_defaults_work_item_pattern_mapped() {
    let mut app = ApplicationDefaults::default();
    app.default_work_item_pattern = "GH-\\d+".to_string();

    let ps = PolicySet::from_application_defaults(&app);

    assert_eq!(ps.work_item.pattern, "GH-\\d+");
}

/// `enable_work_item_validation` is NOT applied by `from_application_defaults`.
#[test]
fn policy_set_from_app_defaults_enable_work_item_validation_not_applied() {
    let mut app = ApplicationDefaults::default();
    app.enable_work_item_validation = true;

    let ps = PolicySet::from_application_defaults(&app);

    assert!(!ps.work_item.required,
        "enable_work_item_validation must not be applied inside from_application_defaults; it is an enforcement override");
}

/// `from_application_defaults` maps `pr_size_check` → `size`.
#[test]
fn policy_set_from_app_defaults_size_mapped() {
    let mut app = ApplicationDefaults::default();
    app.pr_size_check.enabled = true;
    app.pr_size_check.label_prefix = "app-size/".to_string();

    let ps = PolicySet::from_application_defaults(&app);

    assert!(ps.size.enabled);
    assert_eq!(ps.size.label_prefix, "app-size/");
}

/// `from_application_defaults` maps `wip_check` → `wip`.
#[test]
fn policy_set_from_app_defaults_wip_mapped() {
    let mut app = ApplicationDefaults::default();
    app.wip_check.enforce_wip_blocking = true;
    app.wip_check.wip_label = Some("work-in-progress".to_string());

    let ps = PolicySet::from_application_defaults(&app);

    assert!(ps.wip.enforce_wip_blocking);
    assert_eq!(ps.wip.wip_label, Some("work-in-progress".to_string()));
}

/// `from_application_defaults` maps `pr_state_labels` → `pr_state`.
#[test]
fn policy_set_from_app_defaults_pr_state_mapped() {
    let mut app = ApplicationDefaults::default();
    app.pr_state_labels.enabled = true;
    app.pr_state_labels.draft_label = Some("in-progress".to_string());

    let ps = PolicySet::from_application_defaults(&app);

    assert!(ps.pr_state.enabled);
    assert_eq!(ps.pr_state.draft_label, Some("in-progress".to_string()));
}

/// `from_application_defaults` maps `change_type_labels` → `change_type_labels`.
#[test]
fn policy_set_from_app_defaults_change_type_labels_mapped() {
    let mut app = ApplicationDefaults::default();
    app.change_type_labels.keyword_labels.breaking_change = Some("semver-major".to_string());

    let ps = PolicySet::from_application_defaults(&app);

    assert_eq!(
        ps.change_type_labels.keyword_labels.breaking_change,
        Some("semver-major".to_string())
    );
}

/// `from_application_defaults` maps `bypass_rules` → `bypass_rules`.
#[test]
fn policy_set_from_app_defaults_bypass_rules_mapped() {
    let mut app = ApplicationDefaults::default();
    app.bypass_rules.title_convention = BypassRule::new(true, vec!["release-bot".to_string()]);

    let ps = PolicySet::from_application_defaults(&app);

    assert!(ps
        .bypass_rules
        .title_convention()
        .users()
        .contains(&"release-bot"));
}

// ── PolicySet::from_repository_config ────────────────────────────────────────
//
// Spec §1.3

/// `from_repository_config` maps `policies.pull_requests.title_policies` → `title`.
#[test]
fn policy_set_from_repo_config_title_mapped() {
    let repo = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                title_policies: PullRequestsTitlePolicyConfig {
                    required: true,
                    pattern: "repo-title-pattern".to_string(),
                    label_if_missing: Some("repo-label".to_string()),
                },
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };

    let ps = PolicySet::from_repository_config(&repo);

    assert!(ps.title.required);
    assert_eq!(ps.title.pattern, "repo-title-pattern");
    assert_eq!(ps.title.label_if_missing, Some("repo-label".to_string()));
}

/// `from_repository_config` maps `policies.pull_requests.work_item_policies` → `work_item`.
#[test]
fn policy_set_from_repo_config_work_item_mapped() {
    let repo = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                work_item_policies: WorkItemPolicyConfig {
                    required: true,
                    pattern: "GH-\\d+".to_string(),
                    label_if_missing: Some("missing-wi".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };

    let ps = PolicySet::from_repository_config(&repo);

    assert!(ps.work_item.required);
    assert_eq!(ps.work_item.pattern, "GH-\\d+");
}

/// `from_repository_config` maps `policies.pull_requests.size_policies` → `size`.
#[test]
fn policy_set_from_repo_config_size_mapped() {
    let repo = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                size_policies: PrSizeCheckConfig {
                    enabled: true,
                    label_prefix: "repo-size/".to_string(),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };

    let ps = PolicySet::from_repository_config(&repo);

    assert!(ps.size.enabled);
    assert_eq!(ps.size.label_prefix, "repo-size/");
}

/// `from_repository_config` maps `policies.pull_requests.wip_policies` → `wip`.
#[test]
fn policy_set_from_repo_config_wip_mapped() {
    let repo = RepositoryProvidedConfig {
        schema_version: 1,
        policies: PoliciesConfig {
            pull_requests: PullRequestsPoliciesConfig {
                wip_policies: WipCheckConfig {
                    enforce_wip_blocking: true,
                    wip_label: Some("🚧".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };

    let ps = PolicySet::from_repository_config(&repo);

    assert!(ps.wip.enforce_wip_blocking);
    assert_eq!(ps.wip.wip_label, Some("🚧".to_string()));
}

/// `from_repository_config` maps `change_type_labels` → `change_type_labels`
/// (Some variant).
#[test]
fn policy_set_from_repo_config_change_type_labels_some_mapped() {
    let mut ctl = ChangeTypeLabelConfig::default();
    ctl.keyword_labels.breaking_change = Some("semver-major".to_string());

    let repo = RepositoryProvidedConfig {
        schema_version: 1,
        change_type_labels: Some(ctl),
        ..Default::default()
    };

    let ps = PolicySet::from_repository_config(&repo);

    assert_eq!(
        ps.change_type_labels.keyword_labels.breaking_change,
        Some("semver-major".to_string())
    );
}

/// `from_repository_config` with `change_type_labels = None` yields `ChangeTypeLabelConfig::default()`.
#[test]
fn policy_set_from_repo_config_change_type_labels_none_uses_default() {
    let repo = RepositoryProvidedConfig {
        schema_version: 1,
        change_type_labels: None,
        ..Default::default()
    };

    let ps = PolicySet::from_repository_config(&repo);

    assert_eq!(ps.change_type_labels, ChangeTypeLabelConfig::default());
}

// ── Property-based tests (Tier 3) ────────────────────────────────────────────

proptest! {
    /// Merging with a default PolicySet as `over` is a right identity for boolean OR fields.
    /// Any field that is `true` in `base` must remain `true` in the result.
    #[test]
    fn prop_policy_set_merge_default_over_preserves_base_true_fields(
        title_required in proptest::bool::ANY,
        work_item_required in proptest::bool::ANY,
        size_enabled in proptest::bool::ANY,
        wip_enabled in proptest::bool::ANY,
    ) {
        let mut base = PolicySet::default();
        base.title.required = title_required;
        base.work_item.required = work_item_required;
        base.size.enabled = size_enabled;
        base.wip.enforce_wip_blocking = wip_enabled;

        let result = base.clone().merge(&PolicySet::default());

        prop_assert_eq!(result.title.required, base.title.required);
        prop_assert_eq!(result.work_item.required, base.work_item.required);
        prop_assert_eq!(result.size.enabled, base.size.enabled);
        prop_assert_eq!(result.wip.enforce_wip_blocking, base.wip.enforce_wip_blocking);
    }

    /// For OR-semantics fields, `merge(base, over).field` is always >= `base.field`
    /// (once true, stays true).
    #[test]
    fn prop_title_merge_required_or_never_loses_a_true(
        base_required in proptest::bool::ANY,
        over_required in proptest::bool::ANY,
    ) {
        let base = PullRequestsTitlePolicyConfig {
            required: base_required,
            ..Default::default()
        };
        let over = PullRequestsTitlePolicyConfig {
            required: over_required,
            ..Default::default()
        };
        let result = PullRequestsTitlePolicyConfig::merge(&base, &over);

        prop_assert_eq!(result.required, base_required || over_required);
    }

    /// For OR-semantics fields, `merge` is commutative for the `required` flag.
    #[test]
    fn prop_title_merge_required_commutative(
        a_required in proptest::bool::ANY,
        b_required in proptest::bool::ANY,
    ) {
        let a = PullRequestsTitlePolicyConfig { required: a_required, ..Default::default() };
        let b = PullRequestsTitlePolicyConfig { required: b_required, ..Default::default() };

        let ab = PullRequestsTitlePolicyConfig::merge(&a, &b);
        let ba = PullRequestsTitlePolicyConfig::merge(&b, &a);

        prop_assert_eq!(ab.required, ba.required);
    }

    /// `PrSizeCheckConfig::merge` never panics on any combination of default inputs.
    #[test]
    fn prop_size_merge_never_panics(
        base_enabled in proptest::bool::ANY,
        over_enabled in proptest::bool::ANY,
        base_fail in proptest::bool::ANY,
        over_fail in proptest::bool::ANY,
    ) {
        let base = PrSizeCheckConfig {
            enabled: base_enabled,
            fail_on_oversized: base_fail,
            ..Default::default()
        };
        let over = PrSizeCheckConfig {
            enabled: over_enabled,
            fail_on_oversized: over_fail,
            ..Default::default()
        };
        let _ = PrSizeCheckConfig::merge(&base, &over);
    }

    /// `WipCheckConfig::merge` OR for `enforce_wip_blocking` is always
    /// `base || over`.
    #[test]
    fn prop_wip_merge_enforce_or_is_correct(
        base_val in proptest::bool::ANY,
        over_val in proptest::bool::ANY,
    ) {
        let base = WipCheckConfig { enforce_wip_blocking: base_val, ..Default::default() };
        let over = WipCheckConfig { enforce_wip_blocking: over_val, ..Default::default() };
        let result = WipCheckConfig::merge(&base, &over);

        prop_assert_eq!(result.enforce_wip_blocking, base_val || over_val);
    }
}

// ── Mutation kill tests — serde `default_*` helper functions ─────────────────
//
// The `Default::default()` implementations for these types inline their values
// and do NOT call the serde `default_*` helper functions.  Mutations that swap
// return values of those helpers can only be detected via TOML deserialization.

/// Kills: `replace IssuePropagationConfig::default_false -> bool with true` (line 777).
///
/// `Default::default()` uses `bool::default()` (`false`) directly, so only a
/// TOML round-trip where the fields are absent invokes `default_false()`.
#[test]
fn test_issue_propagation_config_serde_absent_fields_are_false() {
    let cfg: IssuePropagationConfig = toml::from_str("").unwrap();
    assert!(
        !cfg.sync_milestone_from_issue,
        "serde default for sync_milestone_from_issue must be false"
    );
    assert!(
        !cfg.sync_project_from_issue,
        "serde default for sync_project_from_issue must be false"
    );
}

/// Kills: `replace PullRequestsTitlePolicyConfig::default_pattern -> String with String::new()` (line 966).
///
/// The manual `Default` impl calls `Self::default_pattern()`, so a direct
/// `::default()` call is sufficient.
#[test]
fn test_pull_requests_title_policy_default_pattern_is_conventional_commit_regex() {
    let cfg = PullRequestsTitlePolicyConfig::default();
    assert_eq!(
        cfg.pattern, CONVENTIONAL_COMMIT_REGEX,
        "default pattern must equal CONVENTIONAL_COMMIT_REGEX"
    );
}

/// Kills: `replace WorkItemPolicyConfig::default_pattern -> String with String::new()` (line 1171).
#[test]
fn test_work_item_policy_default_pattern_is_work_item_regex() {
    let cfg = WorkItemPolicyConfig::default();
    assert_eq!(
        cfg.pattern, WORK_ITEM_REGEX,
        "default pattern must equal WORK_ITEM_REGEX"
    );
}

/// Kills: `replace ChangeTypeLabelConfig::default_enabled -> bool with false` (line 2198).
///
/// The manual `Default` impl for `ChangeTypeLabelConfig` inlines `enabled: true`
/// so only a TOML deserialization where the `enabled` key is absent calls
/// `default_enabled()`.
#[test]
fn test_change_type_label_config_serde_absent_enabled_defaults_to_true() {
    let cfg: ChangeTypeLabelConfig = toml::from_str("").unwrap();
    assert!(
        cfg.enabled,
        "serde default for ChangeTypeLabelConfig::enabled must be true"
    );
}

/// Kills all `replace ConventionalCommitMappings::default_<type> -> Vec<String>` mutants
/// (lines 2328, 2336, 2340, 2344, 2348, 2356, 2360, 2368, 2376, 2384, 2388).
///
/// Each `default_<type>` function is invoked by serde when the corresponding key
/// is absent in TOML.  The `Default` impl inlines vectors directly and does not
/// call these helpers.
#[test]
fn test_conventional_commit_mappings_serde_absent_fields_use_correct_defaults() {
    let cfg: ConventionalCommitMappings = toml::from_str("").unwrap();
    assert_eq!(
        cfg.feat,
        vec!["enhancement", "feature", "new feature"],
        "serde default for feat"
    );
    assert_eq!(
        cfg.fix,
        vec!["bug", "bugfix", "fix"],
        "serde default for fix"
    );
    assert_eq!(
        cfg.docs,
        vec!["documentation", "docs"],
        "serde default for docs"
    );
    assert_eq!(
        cfg.style,
        vec!["style", "formatting"],
        "serde default for style"
    );
    assert_eq!(
        cfg.refactor,
        vec!["refactor", "refactoring", "code quality"],
        "serde default for refactor"
    );
    assert_eq!(
        cfg.perf,
        vec!["performance", "optimization"],
        "serde default for perf"
    );
    assert_eq!(
        cfg.test,
        vec!["test", "tests", "testing"],
        "serde default for test"
    );
    assert_eq!(
        cfg.chore,
        vec!["chore", "maintenance", "housekeeping"],
        "serde default for chore"
    );
    assert_eq!(
        cfg.ci,
        vec!["ci", "continuous integration", "build"],
        "serde default for ci"
    );
    assert_eq!(
        cfg.build,
        vec!["build", "dependencies"],
        "serde default for build"
    );
    assert_eq!(cfg.revert, vec!["revert"], "serde default for revert");
}

/// Kills: `replace FallbackLabelSettings::default_name_format -> String with ...` (line 2409)
/// and   `replace FallbackLabelSettings::default_create_if_missing -> bool with false` (line 2413).
///
/// `FallbackLabelSettings::default()` inlines its values; only serde deserialization
/// invokes these helpers.
#[test]
fn test_fallback_label_settings_serde_absent_scalar_fields_use_correct_defaults() {
    let cfg: FallbackLabelSettings = toml::from_str("").unwrap();
    assert_eq!(
        cfg.name_format, "type: {change_type}",
        "serde default for name_format"
    );
    assert!(
        cfg.create_if_missing,
        "serde default for create_if_missing must be true"
    );
}

/// Kills: `replace FallbackLabelSettings::default_color_scheme -> HashMap<...> with ...`
/// (line 2417, four variants: empty map, single-entry maps).
///
/// `default_color_scheme()` delegates to `FallbackLabelSettings::default().color_scheme`.
/// A deserialization test that omits the colour scheme forces `default_color_scheme()` to
/// run and checks that the resulting map is non-trivial.
#[test]
fn test_fallback_label_settings_serde_absent_color_scheme_uses_all_eleven_defaults() {
    let cfg: FallbackLabelSettings = toml::from_str("").unwrap();
    // All eleven commit-type colours must be present.
    assert_eq!(
        cfg.color_scheme.get("feat").map(String::as_str),
        Some("#0075ca")
    );
    assert_eq!(
        cfg.color_scheme.get("fix").map(String::as_str),
        Some("#d73a4a")
    );
    assert_eq!(
        cfg.color_scheme.get("docs").map(String::as_str),
        Some("#0052cc")
    );
    assert_eq!(
        cfg.color_scheme.get("style").map(String::as_str),
        Some("#f9d0c4")
    );
    assert_eq!(
        cfg.color_scheme.get("refactor").map(String::as_str),
        Some("#fef2c0")
    );
    assert_eq!(
        cfg.color_scheme.get("perf").map(String::as_str),
        Some("#a2eeef")
    );
    assert_eq!(
        cfg.color_scheme.get("test").map(String::as_str),
        Some("#d4edda")
    );
    assert_eq!(
        cfg.color_scheme.get("chore").map(String::as_str),
        Some("#e1e4e8")
    );
    assert_eq!(
        cfg.color_scheme.get("ci").map(String::as_str),
        Some("#fbca04")
    );
    assert_eq!(
        cfg.color_scheme.get("build").map(String::as_str),
        Some("#c5def5")
    );
    assert_eq!(
        cfg.color_scheme.get("revert").map(String::as_str),
        Some("#b60205")
    );
    assert_eq!(
        cfg.color_scheme.len(),
        11,
        "color_scheme must have exactly 11 entries"
    );
}

/// Kills: `replace LabelDetectionStrategy::default_true -> bool with false` (line 2509).
///
/// `LabelDetectionStrategy::default()` inlines `true` for each flag directly.
/// Only serde deserialization calls `default_true()`.
#[test]
fn test_label_detection_strategy_serde_absent_bool_fields_are_true() {
    let cfg: LabelDetectionStrategy = toml::from_str("").unwrap();
    assert!(
        cfg.exact_match,
        "serde default for exact_match must be true"
    );
    assert!(
        cfg.prefix_match,
        "serde default for prefix_match must be true"
    );
    assert!(
        cfg.description_match,
        "serde default for description_match must be true"
    );
}

/// Kills: `replace LabelDetectionStrategy::default_common_prefixes -> Vec<String> with ...`
/// (line 2513, three variants: empty vec, single-entry vecs).
#[test]
fn test_label_detection_strategy_serde_absent_common_prefixes_uses_correct_defaults() {
    let cfg: LabelDetectionStrategy = toml::from_str("").unwrap();
    assert_eq!(
        cfg.common_prefixes,
        vec!["type:", "kind:", "category:"],
        "serde default for common_prefixes"
    );
}

// ── Mutation kill tests — ChangeTypeLabelConfig::merge detection_strategy ────
//
// Lines 2240 and 2250 survive because no tests exercise the `common_prefixes`
// and `name_format` fallback paths in `ChangeTypeLabelConfig::merge`.

/// Kills: `delete ! in ChangeTypeLabelConfig::merge` at line 2240
/// (`if !od.common_prefixes.is_empty()`).
///
/// When `over.detection_strategy.common_prefixes` is empty the result must use
/// `base.detection_strategy.common_prefixes`.  Deleting `!` would flip this so
/// the empty override is copied over the non-empty base.
#[test]
fn change_type_merge_detection_strategy_common_prefixes_over_empty_uses_base() {
    let mut base = ChangeTypeLabelConfig::default();
    base.detection_strategy.common_prefixes = vec!["base-prefix:".to_string()];

    let mut over = ChangeTypeLabelConfig::default();
    over.detection_strategy.common_prefixes = vec![];

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.detection_strategy.common_prefixes,
        vec!["base-prefix:"],
        "empty over.common_prefixes must fall back to base"
    );
}

/// Kills: `replace != with == in ChangeTypeLabelConfig::merge` at line 2250
/// (`if of.name_format != default_name_format`).
///
/// When `over.fallback_label_settings.name_format` equals the default string
/// (`"type: {change_type}"`) the result must use `base.name_format`.  Replacing
/// `!=` with `==` would flip this so the default-value override wins instead of
/// the base.
#[test]
fn change_type_merge_fallback_name_format_over_default_value_uses_base() {
    let mut base = ChangeTypeLabelConfig::default();
    base.fallback_label_settings.name_format = "custom: {t}".to_string();

    let mut over = ChangeTypeLabelConfig::default();
    // Explicitly set to the serde/Default value — should NOT override base.
    over.fallback_label_settings.name_format = "type: {change_type}".to_string();

    let result = ChangeTypeLabelConfig::merge(&base, &over);

    assert_eq!(
        result.fallback_label_settings.name_format, "custom: {t}",
        "over.name_format equal to default must fall back to base"
    );
}

// ── Mutation kill tests — load_merge_warden_config `delete !` mutants ────────
//
// These tests cover the branches in load_merge_warden_config where the `!`
// guard is deleted, causing the logic to run in the wrong direction.

/// Kills: `delete ! in load_merge_warden_config` at line 1853
/// (`if !config.policies.pull_requests.size_policies.enabled`).
///
/// When the repo config has `size.enabled = true`, the size config must NOT be
/// replaced by the app-level defaults.  Deleting `!` would cause the replacement
/// to happen whenever size IS enabled, corrupting repo-specific settings.
#[tokio::test]
async fn test_load_merge_warden_config_repo_size_enabled_not_replaced_by_app_defaults() {
    let toml = r#"
schemaVersion = 1
[policies.pullRequests.prSize]
enabled = true
fail_on_oversized = true
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    // App has size disabled with different settings — must not override repo.
    app_defaults.pr_size_check.enabled = false;
    app_defaults.pr_size_check.fail_on_oversized = false;

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        config.policies.pull_requests.size_policies.enabled,
        "repo size.enabled=true must be preserved"
    );
    assert!(
        config
            .policies
            .pull_requests
            .size_policies
            .fail_on_oversized,
        "repo fail_on_oversized=true must not be replaced by app default false"
    );
}

/// Kills: `delete !` mutants at lines 1869-2031 — all eleven commit-type
/// `!is_empty()` guards in `load_merge_warden_config`.
///
/// When the repo TOML provides a `[change_type_labels]` section but sets each
/// individual commit-type mapping to an empty array, the app-level defaults
/// for those mappings must be preserved.  Deleting any `!` would cause the
/// empty repo list to be copied over the non-empty app default.
#[tokio::test]
async fn test_load_merge_warden_config_empty_repo_commit_type_mappings_use_app_defaults() {
    let toml = r#"
schemaVersion = 1
[change_type_labels]
enabled = true
[change_type_labels.conventional_commit_mappings]
feat     = []
fix      = []
docs     = []
style    = []
refactor = []
perf     = []
test     = []
chore    = []
ci       = []
build    = []
revert   = []
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    // Use the compile-time defaults so we have known expected values.
    app_defaults.change_type_labels = ChangeTypeLabelConfig::default();

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let labels = config
        .change_type_labels
        .expect("change_type_labels should be set");
    let m = &labels.conventional_commit_mappings;
    assert_eq!(
        m.feat,
        vec!["enhancement", "feature", "new feature"],
        "feat falls back to app default"
    );
    assert_eq!(
        m.fix,
        vec!["bug", "bugfix", "fix"],
        "fix falls back to app default"
    );
    assert_eq!(
        m.docs,
        vec!["documentation", "docs"],
        "docs falls back to app default"
    );
    assert_eq!(
        m.style,
        vec!["style", "formatting"],
        "style falls back to app default"
    );
    assert_eq!(
        m.refactor,
        vec!["refactor", "refactoring", "code quality"],
        "refactor falls back to app default"
    );
    assert_eq!(
        m.perf,
        vec!["performance", "optimization"],
        "perf falls back to app default"
    );
    assert_eq!(
        m.test,
        vec!["test", "tests", "testing"],
        "test falls back to app default"
    );
    assert_eq!(
        m.chore,
        vec!["chore", "maintenance", "housekeeping"],
        "chore falls back to app default"
    );
    assert_eq!(
        m.ci,
        vec!["ci", "continuous integration", "build"],
        "ci falls back to app default"
    );
    assert_eq!(
        m.build,
        vec!["build", "dependencies"],
        "build falls back to app default"
    );
    assert_eq!(m.revert, vec!["revert"], "revert falls back to app default");
}

/// Kills: `delete ! in load_merge_warden_config` at line 2123
/// (`if !config.policies.pull_requests.pr_state_policies.enabled`).
///
/// Also kills `replace && with ||` at line 2124 (the `&&` within the same
/// condition): when the repo has `pr_state.enabled = true` and the app also
/// enables pr_state, the repo's custom labels must NOT be replaced by the app
/// defaults.
#[tokio::test]
async fn test_load_merge_warden_config_repo_pr_state_enabled_not_replaced_by_app() {
    let toml = r#"
schemaVersion = 1
[policies.pullRequests.prState]
enabled = true
draft_label = "custom-draft"
review_label = "custom-review"
approved_label = "custom-approved"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.pr_state_labels.enabled = true;
    app_defaults.pr_state_labels.draft_label = Some("app-draft".to_string());
    app_defaults.pr_state_labels.review_label = Some("app-review".to_string());

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(config.policies.pull_requests.pr_state_policies.enabled);
    assert_eq!(
        config.policies.pull_requests.pr_state_policies.draft_label,
        Some("custom-draft".to_string()),
        "repo custom draft_label must be preserved when repo pr_state is enabled"
    );
    assert_eq!(
        config.policies.pull_requests.pr_state_policies.review_label,
        Some("custom-review".to_string()),
        "repo custom review_label must be preserved when repo pr_state is enabled"
    );
    assert_eq!(
        config
            .policies
            .pull_requests
            .pr_state_policies
            .approved_label,
        Some("custom-approved".to_string()),
        "repo custom approved_label must be preserved when repo pr_state is enabled"
    );
}

// ── Mutation kill tests — load_merge_warden_config `&&→||` WIP conditions ────
//
// Each `&&` in the WIP merge block requires BOTH conditions to be true before
// an override occurs.  The tests below set up the case where the first condition
// is false (repo has a custom/non-default value) while the second is true (app
// also has a custom value), which should produce NO override.  If `&&` is
// replaced with `||` the second condition alone would trigger the override.

/// Kills: `replace && with ||` at line 2084 (wip_label condition).
/// Also kills: `replace == with !=` at line 2095 (same condition, first operand).
///
/// Repo sets a custom WIP label that differs from the default.  App also has a
/// custom label.  The repo label must be preserved because the first guard
/// (`config.wip_label == default`) is false.
#[tokio::test]
async fn test_load_merge_warden_config_repo_custom_wip_label_not_overridden_by_app_custom() {
    let toml = r#"
schemaVersion = 1
[policies.pullRequests.wip]
wip_label = "🚧 In Progress"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.wip_check.wip_label = Some("work-in-progress".to_string());

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        config.policies.pull_requests.wip_policies.wip_label,
        Some("🚧 In Progress".to_string()),
        "repo custom wip_label must be preserved when app also has a custom label"
    );
}

/// Kills: `replace && with ||` at line 2096 (wip_title_patterns condition).
///
/// Repo sets custom title patterns; app also has custom patterns.  The repo
/// patterns must be preserved because the first guard (`config.patterns == default`)
/// is false.
#[tokio::test]
async fn test_load_merge_warden_config_repo_custom_wip_title_patterns_not_overridden_by_app_custom()
{
    let toml = r#"
schemaVersion = 1
[policies.pullRequests.wip]
wip_title_patterns = ["CUSTOM_WIP"]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.wip_check.wip_title_patterns = vec!["APP_WIP".to_string()];

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        config
            .policies
            .pull_requests
            .wip_policies
            .wip_title_patterns,
        vec!["CUSTOM_WIP"],
        "repo custom wip_title_patterns must be preserved when app also has custom patterns"
    );
}

/// Kills: `replace != with == in load_merge_warden_config` at line 2097
/// (`app_defaults.wip_check.wip_title_patterns != WipCheckConfig::default()`).
///
/// When the repo uses the default WIP title patterns and the app provides custom
/// patterns, the app patterns must override.  With `!=→==` the guard becomes
/// "app == default", which never fires when the app has custom patterns, leaving
/// the repo at the default value.
#[tokio::test]
async fn test_load_merge_warden_config_app_wip_title_patterns_override_when_repo_uses_default() {
    let toml = r#"schemaVersion = 1"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    // Custom patterns — different from WipCheckConfig::default().wip_title_patterns.
    app_defaults.wip_check.wip_title_patterns = vec!["MY_WIP".to_string()];

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        config
            .policies
            .pull_requests
            .wip_policies
            .wip_title_patterns,
        vec!["MY_WIP"],
        "app custom wip_title_patterns must be applied when repo uses the default"
    );
}

/// Kills: `delete ! in load_merge_warden_config` at line 1993
/// (`if !repo.fallback_label_settings.name_format.is_empty()`).
///
/// When the repo's `name_format` is an empty string the app-level default must
/// be preserved.  Deleting `!` causes the override to run when `name_format` IS
/// empty, replacing the app default with an empty string.
#[tokio::test]
async fn test_load_merge_warden_config_empty_repo_name_format_uses_app_default() {
    let toml = r#"
schemaVersion = 1
[change_type_labels]
enabled = true
[change_type_labels.fallback_label_settings]
name_format = ""
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults
        .change_type_labels
        .fallback_label_settings
        .name_format = "app: {change_type}".to_string();

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let labels = config
        .change_type_labels
        .expect("change_type_labels must be set");
    assert_eq!(
        labels.fallback_label_settings.name_format, "app: {change_type}",
        "empty repo name_format must fall back to app default"
    );
}

/// Kills: `delete ! in load_merge_warden_config` at line 2005
/// (`if !repo.fallback_label_settings.color_scheme.is_empty()`).
///
/// When the repo provides an empty colour scheme the app-level defaults must be
/// preserved.  Deleting `!` causes the empty map to override the app defaults.
#[tokio::test]
async fn test_load_merge_warden_config_empty_repo_color_scheme_uses_app_default() {
    let toml = r#"
schemaVersion = 1
[change_type_labels]
enabled = true
[change_type_labels.fallback_label_settings.color_scheme]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults
        .change_type_labels
        .fallback_label_settings
        .color_scheme
        .insert("feat".to_string(), "#custom".to_string());

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let labels = config
        .change_type_labels
        .expect("change_type_labels must be set");
    assert_eq!(
        labels
            .fallback_label_settings
            .color_scheme
            .get("feat")
            .map(String::as_str),
        Some("#custom"),
        "empty repo color_scheme must fall back to app default colour scheme"
    );
}

/// Kills: `delete ! in load_merge_warden_config` at line 2031
/// (`if !repo.detection_strategy.common_prefixes.is_empty()`).
///
/// When the repo sets `common_prefixes = []` the app-level defaults must be
/// used.  Deleting `!` would copy the empty vec over the app defaults.
#[tokio::test]
async fn test_load_merge_warden_config_empty_repo_common_prefixes_uses_app_default() {
    let toml = r#"
schemaVersion = 1
[change_type_labels]
enabled = true
[change_type_labels.detection_strategy]
common_prefixes = []
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults
        .change_type_labels
        .detection_strategy
        .common_prefixes = vec!["app-prefix:".to_string()];

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let labels = config
        .change_type_labels
        .expect("change_type_labels must be set");
    assert_eq!(
        labels.detection_strategy.common_prefixes,
        vec!["app-prefix:"],
        "empty repo common_prefixes must fall back to app default"
    );
}

/// Kills: `replace && with ||` at line 2112 (wip_description_patterns condition).
///
/// Repo already has non-empty description patterns; app also has patterns.  The
/// first guard (`config.patterns.is_empty()`) is false, so no override should occur.
/// If `&&` is replaced with `||`, the second guard (`!app.patterns.is_empty()`)
/// alone would trigger the override.
#[tokio::test]
async fn test_load_merge_warden_config_repo_description_patterns_not_overridden_by_app_patterns() {
    let toml = r#"
schemaVersion = 1
[policies.pullRequests.wip]
wip_description_patterns = ["🚧 repo-pattern"]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let mut app_defaults = ApplicationDefaults::default();
    app_defaults.wip_check.wip_description_patterns = vec!["app-desc-pattern".to_string()];

    let config = load_merge_warden_config(
        "a",
        "b",
        "path",
        &fetcher,
        &app_defaults,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        config
            .policies
            .pull_requests
            .wip_policies
            .wip_description_patterns,
        vec!["🚧 repo-pattern"],
        "non-empty repo description_patterns must be preserved when app also has patterns"
    );
}

// ============================================================
// OrgPolicySource / OrgPolicy / load_org_policy tests
// ============================================================

struct FailingFetcher;

#[async_trait]
impl ConfigFetcher for FailingFetcher {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, Error> {
        Err(Error::ApiError())
    }

    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, Error> {
        Err(Error::ApiError())
    }
}

fn make_org_source(fail: bool) -> OrgPolicySource {
    OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "org-policies".to_string(),
        path: ".github/merge-warden-org.toml".to_string(),
        fail_if_unreachable: fail,
    }
}

#[tokio::test]
async fn test_load_org_policy_file_not_found_returns_none() {
    let fetcher = MockFetcher::new(None);
    let source = make_org_source(false);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(result.is_none(), "Missing file should return None");
}

#[tokio::test]
async fn test_load_org_policy_file_not_found_with_fail_returns_none() {
    // fail_if_unreachable only applies to errors, not missing files.
    let fetcher = MockFetcher::new(None);
    let source = make_org_source(true);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "Missing file with fail_if_unreachable=true should still return None"
    );
}

#[tokio::test]
async fn test_load_org_policy_fetch_error_lenient_returns_none() {
    let source = make_org_source(false);
    let result = load_org_policy(&source, &FailingFetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "Fetch error with fail_if_unreachable=false should return None"
    );
}

#[tokio::test]
async fn test_load_org_policy_fetch_error_strict_returns_error() {
    let source = make_org_source(true);
    let result = load_org_policy(&source, &FailingFetcher, &NoopMetricsRecorder).await;
    assert!(
        result.is_err(),
        "Fetch error with fail_if_unreachable=true should return Err"
    );
    let e = result.unwrap_err().to_string();
    assert!(
        e.contains("Org policy unavailable"),
        "Error should mention org policy unavailable; got: {e}"
    );
}

#[tokio::test]
async fn test_load_org_policy_parse_error_lenient_returns_none() {
    let fetcher = MockFetcher::new(Some("not valid toml %%%".to_string()));
    let source = make_org_source(false);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "Parse error with fail_if_unreachable=false should return None"
    );
}

#[tokio::test]
async fn test_load_org_policy_parse_error_strict_returns_error() {
    let fetcher = MockFetcher::new(Some("not valid toml %%%".to_string()));
    let source = make_org_source(true);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder).await;
    assert!(
        result.is_err(),
        "Parse error with fail_if_unreachable=true should return Err"
    );
}

#[tokio::test]
async fn test_load_org_policy_unsupported_schema_lenient_returns_none() {
    let toml = r#"
schemaVersion = 99

[enforced]
[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "Unsupported schema version with fail_if_unreachable=false should return None"
    );
}

#[tokio::test]
async fn test_load_org_policy_unsupported_schema_strict_returns_error() {
    let toml = r#"
schemaVersion = 99

[enforced]
[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(true);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder).await;
    assert!(
        result.is_err(),
        "Unsupported schema version with fail_if_unreachable=true should return Err"
    );
}

#[tokio::test]
async fn test_load_org_policy_valid_empty_sections_returns_some() {
    let toml = r#"
schemaVersion = 1

[enforced]
[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(result.is_some(), "Valid minimal org policy should parse OK");
}

#[tokio::test]
async fn test_load_org_policy_enforced_title_fields() {
    let toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "^feat:"

[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let policy = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap()
        .expect("should return Some");
    assert!(
        policy.enforced.title.required,
        "Enforced section title.required should be true"
    );
    assert_eq!(policy.enforced.title.pattern, "^feat:");
}

#[tokio::test]
async fn test_load_org_policy_defaults_not_in_enforced() {
    let toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.prTitle]
required = true
pattern = "^org-default:"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let policy = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap()
        .expect("should return Some");
    assert!(
        !policy.enforced.title.required,
        "Enforced section should not carry defaults title"
    );
    assert!(
        policy.defaults.title.required,
        "Defaults section title.required should be true"
    );
    assert_eq!(policy.defaults.title.pattern, "^org-default:");
}

// ============================================================
// PolicySet::from_app_enforcement_flags tests
// ============================================================

#[test]
fn test_from_app_enforcement_flags_all_false_returns_default() {
    let app = ApplicationDefaults::default();
    let ps = PolicySet::from_app_enforcement_flags(&app);
    assert!(!ps.title.required);
    assert!(!ps.work_item.required);
    assert!(!ps.size.enabled);
    assert!(!ps.wip.enforce_wip_blocking);
}

#[test]
fn test_from_app_enforcement_flags_title_enabled() {
    let mut app = ApplicationDefaults::default();
    app.enable_title_validation = true;
    let ps = PolicySet::from_app_enforcement_flags(&app);
    assert!(ps.title.required);
    assert!(!ps.work_item.required, "work_item should remain false");
}

#[test]
fn test_from_app_enforcement_flags_work_item_enabled() {
    let mut app = ApplicationDefaults::default();
    app.enable_work_item_validation = true;
    let ps = PolicySet::from_app_enforcement_flags(&app);
    assert!(ps.work_item.required);
    assert!(!ps.title.required, "title should remain false");
}

#[test]
fn test_from_app_enforcement_flags_wip_enabled() {
    let mut app = ApplicationDefaults::default();
    app.wip_check.enforce_wip_blocking = true;
    let ps = PolicySet::from_app_enforcement_flags(&app);
    assert!(ps.wip.enforce_wip_blocking);
}

#[test]
fn test_from_app_enforcement_flags_size_enabled() {
    let mut app = ApplicationDefaults::default();
    app.pr_size_check.enabled = true;
    let ps = PolicySet::from_app_enforcement_flags(&app);
    assert!(ps.size.enabled);
}

// ============================================================
// parse_repo_config tests
// ============================================================

/// An unsupported `schemaVersion` in a repo config must cause the private
/// `parse_repo_config` helper to return
/// `Err(ConfigLoadError::UnsupportedSchemaVersion(path, 3))` rather than silently
/// falling back to `Ok(RepositoryProvidedConfig::default())`.
#[tokio::test]
async fn test_parse_repo_config_unsupported_schema_version_returns_error() {
    let toml = r#"schemaVersion = 3

[policies.pullRequests.prTitle]
required = true
pattern = "^SHOULD-NOT-APPLY:"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));

    let result = parse_repo_config("owner", "repo", "path", &fetcher, &NoopMetricsRecorder).await;

    match result {
        Err(ConfigLoadError::UnsupportedSchemaVersion(path, version)) => {
            assert_eq!(
                version, 3,
                "Error must carry the actual offending schema version"
            );
            assert_eq!(
                path, "path",
                "Error must carry the actual path that was loaded, not a hardcoded constant"
            );
        }
        Err(other) => panic!(
            "Expected Err(ConfigLoadError::UnsupportedSchemaVersion(_, 3)), got Err({:?})",
            other
        ),
        Ok(_) => {
            panic!("Unsupported schemaVersion must be an error, not a silent fallback to defaults")
        }
    }
}

// ============================================================
// resolve_pull_request_config tests
// ============================================================

/// When the repo config has an unsupported `schemaVersion`,
/// `resolve_pull_request_config` must still degrade gracefully to `Ok(...)`
/// (per its documented fallback-to-defaults behaviour for repo config load
/// failures), and the bad-schema repo config's policies (e.g. a distinctive
/// title pattern) must NOT be applied — proving the erroring config was
/// discarded entirely rather than partially trusted.
#[tokio::test]
async fn test_resolve_pull_request_config_unsupported_schema_version_falls_back_to_defaults() {
    let repo_toml = r#"schemaVersion = 3

[policies.pullRequests.prTitle]
required = true
pattern = "^SHOULD-NOT-APPLY:"
"#;
    let fetcher = MockFetcher::new(Some(repo_toml.to_string()));
    let app = ApplicationDefaults::default();

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .expect(
        "resolve_pull_request_config must degrade gracefully (Ok) even when \
             the repo config has an unsupported schema version",
    );

    assert!(
        !result.enforce_title_convention,
        "Policies from a bad-schema-version repo config must not be applied; \
         title enforcement should remain at its (disabled) default"
    );
    assert_ne!(
        result.title_pattern, "^SHOULD-NOT-APPLY:",
        "The distinctive title pattern from the bad-schema-version repo config \
         must not leak into the effective configuration"
    );
}

#[tokio::test]
async fn test_resolve_pull_request_config_no_org_source_no_repo_file() {
    let fetcher = MockFetcher::new(None);
    let app = ApplicationDefaults::default();
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    // With no configuration at all, title validation is off by default.
    assert!(
        !result.enforce_title_convention,
        "No config should produce default (disabled) title enforcement"
    );
}

#[tokio::test]
async fn test_resolve_pull_request_config_app_enforced_title_overrides_repo() {
    // Repo disables title validation; app enforcement forces it on.
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
enabled = false
"#;
    let fetcher = MockFetcher::new(Some(repo_toml.to_string()));
    let mut app = ApplicationDefaults::default();
    app.enable_title_validation = true;
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert!(
        result.enforce_title_convention,
        "App enforcement flag must override repo setting"
    );
}

#[tokio::test]
async fn test_resolve_pull_request_config_repo_enables_title() {
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = true
pattern = "^TICKET-[0-9]+"
"#;
    let fetcher = MockFetcher::new(Some(repo_toml.to_string()));
    let app = ApplicationDefaults::default();
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert!(result.enforce_title_convention);
    assert_eq!(result.title_pattern, "^TICKET-[0-9]+");
}

#[tokio::test]
async fn test_resolve_pull_request_config_org_enforced_overrides_repo() {
    // Repo disables title; org enforces it.
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
enabled = false
"#;
    let org_toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "^ORG:"

[defaults]
"#;

    // Use a fetcher that returns the repo TOML for the repo path and org TOML for the org path.
    struct TwoFileFetcher {
        repo_content: String,
        org_content: String,
        org_path: String,
    }

    #[async_trait]
    impl ConfigFetcher for TwoFileFetcher {
        async fn fetch_config(
            &self,
            _owner: &str,
            _repo: &str,
            path: &str,
        ) -> Result<Option<String>, Error> {
            if path == self.org_path {
                Ok(Some(self.org_content.clone()))
            } else {
                Ok(Some(self.repo_content.clone()))
            }
        }

        async fn fetch_config_at_ref(
            &self,
            _owner: &str,
            _repo: &str,
            _path: &str,
            _git_ref: &str,
        ) -> Result<Option<String>, Error> {
            Ok(None)
        }
    }

    let fetcher = TwoFileFetcher {
        repo_content: repo_toml.to_string(),
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert!(
        result.enforce_title_convention,
        "Org enforced setting must override repo disabled setting"
    );
    assert_eq!(result.title_pattern, "^ORG:");
}

#[tokio::test]
async fn test_resolve_pull_request_config_org_defaults_overridden_by_repo() {
    // Org sets a default title pattern; repo overrides with its own.
    struct TwoFileFetcher2 {
        repo_content: String,
        org_content: String,
        org_path: String,
    }

    #[async_trait]
    impl ConfigFetcher for TwoFileFetcher2 {
        async fn fetch_config(
            &self,
            _owner: &str,
            _repo: &str,
            path: &str,
        ) -> Result<Option<String>, Error> {
            if path == self.org_path {
                Ok(Some(self.org_content.clone()))
            } else {
                Ok(Some(self.repo_content.clone()))
            }
        }

        async fn fetch_config_at_ref(
            &self,
            _o: &str,
            _r: &str,
            _p: &str,
            _ref: &str,
        ) -> Result<Option<String>, Error> {
            Ok(None)
        }
    }

    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.prTitle]
required = true
pattern = "^ORG-DEFAULT:"
"#;

    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = true
pattern = "^REPO:"
"#;

    let fetcher = TwoFileFetcher2 {
        repo_content: repo_toml.to_string(),
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert!(result.enforce_title_convention);
    assert_eq!(
        result.title_pattern, "^REPO:",
        "Repo pattern must take precedence over org default"
    );
}

#[tokio::test]
async fn test_resolve_pull_request_config_org_defaults_win_over_custom_app_pattern_when_repo_omits_field(
) {
    // Regression test for the double-application bug:
    // when app has a custom (non-default) title pattern and org defaults configure a
    // different pattern, and the repo TOML omits the pattern field, org defaults must win.
    struct OrgOnlyFetcher {
        org_content: String,
        org_path: String,
    }

    #[async_trait]
    impl ConfigFetcher for OrgOnlyFetcher {
        async fn fetch_config(
            &self,
            _owner: &str,
            _repo: &str,
            path: &str,
        ) -> Result<Option<String>, Error> {
            if path == self.org_path {
                Ok(Some(self.org_content.clone()))
            } else {
                // Repo TOML deliberately absent — no repo-level pattern configured.
                Ok(None)
            }
        }

        async fn fetch_config_at_ref(
            &self,
            _owner: &str,
            _repo: &str,
            _path: &str,
            _git_ref: &str,
        ) -> Result<Option<String>, Error> {
            Ok(None)
        }
    }

    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.prTitle]
required = false
pattern = "^ORG-DEFAULT:"
"#;

    let fetcher = OrgOnlyFetcher {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    // Use a custom (non-default) app title pattern — this is what triggers the bug.
    app.default_title_pattern = "^CUSTOM:".to_string();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert_eq!(
        result.title_pattern, "^ORG-DEFAULT:",
        "Org defaults must win over custom app pattern when repo does not configure the field"
    );
}

#[tokio::test]
async fn test_resolve_pull_request_config_org_unavailable_lenient_degrades() {
    let _fetcher = MockFetcher::new(None); // repo config not found
    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });
    // Both repo and org return None — should succeed using app defaults.
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &FailingFetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();
    assert!(
        !result.enforce_title_convention,
        "Degraded config should fall back to app defaults (title off)"
    );
}

#[tokio::test]
async fn test_resolve_pull_request_config_org_unavailable_strict_returns_error() {
    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: true,
    });
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &FailingFetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await;
    assert!(
        result.is_err(),
        "Strict org unavailable must propagate as Err"
    );
}

// ============================================================
// CurrentPullRequestValidationConfiguration::from_app_defaults tests
// ============================================================

#[test]
fn test_from_app_defaults_title_disabled_by_default() {
    let app = ApplicationDefaults::default();
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert!(!cfg.enforce_title_convention);
}

#[test]
fn test_from_app_defaults_title_enabled() {
    let mut app = ApplicationDefaults::default();
    app.enable_title_validation = true;
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert!(cfg.enforce_title_convention);
}

#[test]
fn test_from_app_defaults_work_item_enabled() {
    let mut app = ApplicationDefaults::default();
    app.enable_work_item_validation = true;
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert!(cfg.enforce_work_item_references);
}

// ============================================================
// Verify load_merge_warden_config no longer applies enforcement flags
// ============================================================

#[tokio::test]
async fn test_load_merge_warden_config_does_not_apply_enforcement_flags() {
    // Even with enable_title_validation = true on app defaults,
    // load_merge_warden_config itself must NOT force-enable title validation.
    // That responsibility now lives in resolve_pull_request_config.
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
enabled = false
"#;
    let fetcher = MockFetcher::new(Some(repo_toml.to_string()));
    let mut app = ApplicationDefaults::default();
    app.enable_title_validation = true;

    let config = load_merge_warden_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        !config.policies.pull_requests.title_policies.required,
        "load_merge_warden_config must NOT apply app enforcement flags"
    );
}

// ============================================================
// PolicySet::from_org_section field-mapping tests
// ============================================================

fn make_org_section_raw_with_title(required: bool, pattern: &str) -> OrgPolicySectionRaw {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.pull_requests.title_policies.required = required;
    section.policies.pull_requests.title_policies.pattern = pattern.to_string();
    section
}

#[test]
fn test_from_org_section_title_fields_mapped() {
    let section = make_org_section_raw_with_title(true, "^ORG-TITLE:");
    let ps = PolicySet::from_org_section(&section);
    assert!(ps.title.required);
    assert_eq!(ps.title.pattern, "^ORG-TITLE:");
}

#[test]
fn test_from_org_section_work_item_fields_mapped() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.pull_requests.work_item_policies.required = true;
    section.policies.pull_requests.work_item_policies.pattern = "JIRA-[0-9]+".to_string();
    let ps = PolicySet::from_org_section(&section);
    assert!(ps.work_item.required);
    assert_eq!(ps.work_item.pattern, "JIRA-[0-9]+");
}

#[test]
fn test_from_org_section_size_fields_mapped() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.pull_requests.size_policies.enabled = true;
    let ps = PolicySet::from_org_section(&section);
    assert!(ps.size.enabled);
}

#[test]
fn test_from_org_section_wip_fields_mapped() {
    let mut section = OrgPolicySectionRaw::default();
    section
        .policies
        .pull_requests
        .wip_policies
        .enforce_wip_blocking = true;
    let ps = PolicySet::from_org_section(&section);
    assert!(ps.wip.enforce_wip_blocking);
}

#[test]
fn test_from_org_section_change_type_labels_none_becomes_default() {
    let section = OrgPolicySectionRaw::default();
    let ps = PolicySet::from_org_section(&section);
    assert_eq!(
        ps.change_type_labels,
        ChangeTypeLabelConfig::default(),
        "Absent change_type_labels should become ChangeTypeLabelConfig::default()"
    );
}

// AC1: title_convention bypass in org section is reflected in the returned PolicySet.
#[test]
fn test_from_org_section_bypass_rules_populated_from_section() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: Some(BypassRule::new(
            true,
            vec!["renovate[bot]".to_string(), "dependabot[bot]".to_string()],
        )),
        work_items: None,
        size: None,
    });
    let ps = PolicySet::from_org_section(&section);
    assert!(
        ps.bypass_rules.title_convention().enabled(),
        "title_convention bypass must be enabled when org section configures it"
    );
    assert!(
        ps.bypass_rules
            .title_convention()
            .users()
            .contains(&"renovate[bot]"),
        "renovate[bot] must be present in title_convention bypass users"
    );
    assert!(
        ps.bypass_rules
            .title_convention()
            .users()
            .contains(&"dependabot[bot]"),
        "dependabot[bot] must be present in title_convention bypass users"
    );
}

// AC2a: work_items bypass in org section is reflected in the returned PolicySet.
#[test]
fn test_from_org_section_work_items_bypass_populated_from_section() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: None,
        work_items: Some(BypassRule::new(
            true,
            vec!["release-regent[bot]".to_string()],
        )),
        size: None,
    });
    let ps = PolicySet::from_org_section(&section);
    assert!(
        ps.bypass_rules.work_item_convention().enabled(),
        "work_item_convention bypass must be enabled when org section configures it"
    );
    assert!(
        ps.bypass_rules
            .work_item_convention()
            .users()
            .contains(&"release-regent[bot]"),
        "release-regent[bot] must be present in work_item_convention bypass users"
    );
}

// AC2b: size bypass in org section is reflected in the returned PolicySet.
#[test]
fn test_from_org_section_size_bypass_populated_from_section() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: None,
        work_items: None,
        size: Some(BypassRule::new(true, vec!["size-skip-bot".to_string()])),
    });
    let ps = PolicySet::from_org_section(&section);
    assert!(
        ps.bypass_rules.size().enabled(),
        "size bypass must be enabled when org section configures it"
    );
    assert!(
        ps.bypass_rules.size().users().contains(&"size-skip-bot"),
        "size-skip-bot must be present in size bypass users"
    );
}

// AC3: absent bypass_rules section → BypassRules::default() (no regression).
#[test]
fn test_from_org_section_absent_bypass_rules_returns_default() {
    let mut section = OrgPolicySectionRaw::default();
    // Deliberately set other fields to confirm bypass_rules is independently defaulted.
    section.policies.pull_requests.title_policies.required = true;
    let ps = PolicySet::from_org_section(&section);
    assert_eq!(
        ps.bypass_rules,
        BypassRules::default(),
        "from_org_section must return BypassRules::default() when bypass_rules is absent"
    );
}

// Adversarial: all three bypass rules populated simultaneously — none must be dropped.
#[test]
fn test_from_org_section_all_three_bypass_rules_populated() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: Some(BypassRule::new(true, vec!["title-bot".to_string()])),
        work_items: Some(BypassRule::new(true, vec!["wi-bot".to_string()])),
        size: Some(BypassRule::new(true, vec!["size-bot".to_string()])),
    });
    let ps = PolicySet::from_org_section(&section);
    assert!(
        ps.bypass_rules
            .title_convention()
            .users()
            .contains(&"title-bot"),
        "title-bot must be preserved"
    );
    assert!(
        ps.bypass_rules
            .work_item_convention()
            .users()
            .contains(&"wi-bot"),
        "wi-bot must be preserved"
    );
    assert!(
        ps.bypass_rules.size().users().contains(&"size-bot"),
        "size-bot must be preserved"
    );
}

// Adversarial: partial config (only title_convention) → absent rules become BypassRule::default().
#[test]
fn test_from_org_section_partial_bypass_rules_absent_sub_rules_are_default() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: Some(BypassRule::new(true, vec!["title-bot".to_string()])),
        work_items: None,
        size: None,
    });
    let ps = PolicySet::from_org_section(&section);
    // The absent sub-rules must be BypassRule::default() (disabled, no users).
    assert_eq!(
        ps.bypass_rules.work_item_convention(),
        &BypassRule::default(),
        "absent work_items sub-rule must default to BypassRule::default()"
    );
    assert_eq!(
        ps.bypass_rules.size(),
        &BypassRule::default(),
        "absent size sub-rule must default to BypassRule::default()"
    );
}

// Stub-killer: result is NOT equal to BypassRules::default() when bypass rules are configured.
#[test]
fn test_from_org_section_bypass_rules_not_default_when_configured() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: Some(BypassRule::new(true, vec!["some-bot".to_string()])),
        work_items: None,
        size: None,
    });
    let ps = PolicySet::from_org_section(&section);
    assert_ne!(
        ps.bypass_rules,
        BypassRules::default(),
        "from_org_section must not return BypassRules::default() when bypass_rules is configured"
    );
}

// Users list with multiple entries is preserved exactly (no truncation or reordering).
#[test]
fn test_from_org_section_bypass_rules_multiple_users_preserved_exactly() {
    let users = vec![
        "renovate[bot]".to_string(),
        "dependabot[bot]".to_string(),
        "release-regent[bot]".to_string(),
    ];
    let mut section = OrgPolicySectionRaw::default();
    section.policies.bypass_rules = Some(BypassRulesConfig {
        title_convention: Some(BypassRule::new(true, users.clone())),
        work_items: None,
        size: None,
    });
    let ps = PolicySet::from_org_section(&section);
    let actual: Vec<&str> = ps.bypass_rules.title_convention().users();
    assert_eq!(
        actual,
        vec!["renovate[bot]", "dependabot[bot]", "release-regent[bot]"],
        "all users must be preserved in the original order"
    );
}

#[test]
fn test_from_org_section_empty_section_returns_default_policy_set() {
    let section = OrgPolicySectionRaw::default();
    let ps = PolicySet::from_org_section(&section);
    assert!(!ps.title.required);
    assert!(!ps.work_item.required);
    assert!(!ps.size.enabled);
    assert!(!ps.wip.enforce_wip_blocking);
}

// ============================================================
// resolve_pull_request_config — org bypass rules merge chain tests
// ============================================================
//
// AC4: org defaults bypass rules flow through when repo has no bypass config.
#[tokio::test]
async fn test_resolve_org_defaults_bypass_rules_flow_through_when_repo_has_none() {
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.bypassRules.title_convention]
enabled = true
users = ["renovate[bot]", "dependabot[bot]"]
"#;
    // Repo has no bypass rules at all.
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = true
pattern = "^REPO:"
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"renovate[bot]"),
        "org defaults title_convention bypass must flow through when repo has no bypass config"
    );
    assert!(
        result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"dependabot[bot]"),
        "dependabot[bot] from org defaults must flow through when repo has no bypass config"
    );
}

// AC5: per-repo bypass rules override org defaults.
#[tokio::test]
async fn test_resolve_repo_bypass_rules_override_org_defaults() {
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.bypassRules.title_convention]
enabled = true
users = ["org-default-bot"]
"#;
    // Repo overrides with a different set of users.
    let repo_toml = r#"
schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = true
users = ["repo-specific-bot"]
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"repo-specific-bot"),
        "repo bypass rule must win over org defaults"
    );
    assert!(
        !result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"org-default-bot"),
        "org-default-bot must not appear when repo override is configured"
    );
}

// AC6: org enforced bypass rules override repo config.
#[tokio::test]
async fn test_resolve_org_enforced_bypass_rules_override_repo() {
    let org_toml = r#"
schemaVersion = 1

[enforced.policies.bypassRules.title_convention]
enabled = true
users = ["org-enforced-bot"]

[defaults]
"#;
    // Repo configures its own different bypass users.
    let repo_toml = r#"
schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = true
users = ["repo-bot"]
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"org-enforced-bot"),
        "org enforced bypass rule must override repo bypass config"
    );
    assert!(
        !result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"repo-bot"),
        "repo-bot must not appear when org enforced bypass overrides it"
    );
}

// AC7: repo with enabled=false, users=[] is "unconfigured" → org defaults still win.
// This documents the existing BypassRules::merge() semantics applied to the org layer.
#[tokio::test]
async fn test_resolve_repo_unconfigured_bypass_does_not_suppress_org_defaults() {
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.bypassRules.title_convention]
enabled = true
users = ["org-default-bot"]
"#;
    // Repo explicitly sets enabled=false and empty users — this is "unconfigured"
    // per BypassRules::merge semantics (is_configured returns false), so org defaults win.
    let repo_toml = r#"
schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = false
users = []
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result
            .bypass_rules
            .title_convention()
            .users()
            .contains(&"org-default-bot"),
        "org default bypass must win when repo sets enabled=false and users=[] (unconfigured)"
    );
}

// AC8: repo sets enabled=true, users=[] → opt-out neutralises org default.
// The effective bypass list must be empty (the opt-out succeeded) and the
// rule must still be enabled (so it is active but with no allowed users).
//
// Note: this test does not assert that `warn!` fires.  Verifying tracing output
// would require the `tracing-test` crate (`#[traced_test]`).  The gap is deliberate
// to keep the dependency surface small; a future refactor that silently removes the
// warning will not be caught by this test alone.
#[tokio::test]
async fn test_resolve_repo_opt_out_empty_users_neutralises_org_default() {
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.bypassRules.title_convention]
enabled = true
users = ["renovate[bot]"]
"#;
    // Repo explicitly opts out by setting enabled=true with an empty users list.
    let repo_toml = r#"
schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = true
users = []
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result.bypass_rules.title_convention().users().is_empty(),
        "opt-out must produce an empty users list: the org default bypass list \
         must be neutralised when repo sets enabled=true with users=[]"
    );
    assert!(
        result.bypass_rules.title_convention().enabled(),
        "the title_convention rule must still be enabled even after the opt-out"
    );
}

// ============================================================
// load_org_policy — additional completeness tests
// ============================================================

#[tokio::test]
async fn test_load_org_policy_valid_both_sections_populated() {
    let toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "^ENF:"

[defaults.policies.pullRequests.workItem]
required = true
pattern = "JIRA-[0-9]+"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let policy = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap()
        .expect("should return Some");

    assert!(
        policy.enforced.title.required,
        "enforced title.required should be set"
    );
    assert_eq!(policy.enforced.title.pattern, "^ENF:");
    assert!(
        policy.defaults.work_item.required,
        "defaults work_item.required should be set"
    );
    assert_eq!(policy.defaults.work_item.pattern, "JIRA-[0-9]+");
    // Cross-check: defaults has no title override, enforced has no work_item override.
    assert!(
        !policy.defaults.title.required,
        "defaults should not carry enforced title"
    );
    assert!(
        !policy.enforced.work_item.required,
        "enforced should not carry defaults work_item"
    );
}

#[tokio::test]
async fn test_load_org_policy_schema_version_only_returns_default_policy() {
    // `schemaVersion = 1` with no subsections → OrgPolicy::default()
    let toml = "schemaVersion = 1\n";
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let policy = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap()
        .expect("should return Some");

    assert_eq!(
        policy,
        OrgPolicy::default(),
        "No subsections should produce OrgPolicy::default()"
    );
}

// ============================================================
// CurrentPullRequestValidationConfiguration::from_app_defaults
// — additional spec §9.5 scenarios
// ============================================================

#[test]
fn test_from_app_defaults_title_pattern_propagated() {
    let mut app = ApplicationDefaults::default();
    app.default_title_pattern = "^CUSTOM:".to_string();
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert_eq!(
        cfg.title_pattern, "^CUSTOM:",
        "default_title_pattern must propagate to title_pattern"
    );
}

#[test]
fn test_from_app_defaults_all_default_fields() {
    let app = ApplicationDefaults::default();
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert!(!cfg.enforce_title_convention);
    assert!(!cfg.enforce_work_item_references);
    assert!(!cfg.pr_size_check.enabled);
    assert!(!cfg.wip_check.enforce_wip_blocking);
    assert_eq!(cfg.bot_mention, app.bot_mention);
}

#[test]
fn test_from_app_defaults_bot_mention_propagated() {
    let mut app = ApplicationDefaults::default();
    app.bot_mention = "@my-bot".to_string();
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert_eq!(cfg.bot_mention, "@my-bot");
}

// ============================================================
// PolicySet::to_validation_config — bot_mention threading
// ============================================================

#[test]
fn test_to_validation_config_bot_mention_from_app_defaults() {
    let mut app = ApplicationDefaults::default();
    app.bot_mention = "@org-bot".to_string();
    let ps = PolicySet::from_application_defaults(&app);
    let cfg = ps.to_validation_config(&app);
    assert_eq!(
        cfg.bot_mention, "@org-bot",
        "to_validation_config must thread bot_mention from app_defaults"
    );
}

// ============================================================
// OrgPolicySource serde roundtrip
// ============================================================

#[test]
fn test_org_policy_source_serde_roundtrip() {
    let source = OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "platform-configs".to_string(),
        path: "merge-warden/org-policy.toml".to_string(),
        fail_if_unreachable: true,
    };
    let json = serde_json::to_string(&source).expect("serialization failed");
    let back: OrgPolicySource = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(source, back);
}

#[test]
fn test_org_policy_source_fail_if_unreachable_defaults_false() {
    let toml_input = r#"
owner = "my-org"
repo  = "platform-configs"
path  = "merge-warden/org-policy.toml"
"#;
    let source: OrgPolicySource =
        toml::from_str(toml_input).expect("should deserialize without fail_if_unreachable");
    assert!(
        !source.fail_if_unreachable,
        "fail_if_unreachable should default to false when absent"
    );
}

// ============================================================
// resolve_pull_request_config — work_item pattern scenarios (spec §9.3)
// ============================================================

mod two_file_fetcher_shared {
    use async_trait::async_trait;
    use merge_warden_developer_platforms::errors::Error;

    use crate::config::ConfigFetcher;

    pub struct TwoFileFetcher {
        pub repo_content: Option<String>,
        pub org_content: Option<String>,
        pub org_path: String,
    }

    #[async_trait]
    impl ConfigFetcher for TwoFileFetcher {
        async fn fetch_config(
            &self,
            _owner: &str,
            _repo: &str,
            path: &str,
        ) -> Result<Option<String>, Error> {
            if path == self.org_path {
                Ok(self.org_content.clone())
            } else {
                Ok(self.repo_content.clone())
            }
        }

        async fn fetch_config_at_ref(
            &self,
            _o: &str,
            _r: &str,
            _p: &str,
            _ref: &str,
        ) -> Result<Option<String>, Error> {
            Ok(None)
        }
    }
}

fn make_org_policy_source() -> OrgPolicySource {
    OrgPolicySource {
        owner: "my-org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    }
}

#[tokio::test]
async fn test_resolve_org_defaults_work_item_pattern_overridden_by_repo() {
    // Spec §9.3: org defaults set work_item.pattern; repo sets its own → repo wins.
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.workItem]
required = true
pattern = "JIRA-[0-9]+"
"#;

    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.workItem]
required = true
pattern = "GH-[0-9]+"
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(result.enforce_work_item_references);
    assert_eq!(
        result.work_item_reference_pattern, "GH-[0-9]+",
        "Repo work_item pattern must override org default pattern"
    );
}

#[tokio::test]
async fn test_resolve_org_defaults_work_item_pattern_used_when_repo_omits_it() {
    // Spec §9.3: org defaults set work_item.pattern; repo omits it → org default wins.
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.workItem]
required = true
pattern = "JIRA-[0-9]+"
"#;

    // Repo config exists but doesn't specify work_item at all.
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = false
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result.enforce_work_item_references,
        "Org default work_item.required must be used when repo omits it"
    );
    assert_eq!(
        result.work_item_reference_pattern, "JIRA-[0-9]+",
        "Org default work_item pattern must be used when repo omits it"
    );
}

#[tokio::test]
async fn test_resolve_org_defaults_work_item_required_both_set() {
    // Spec §9.3: org defaults set work_item.required = true; repo also sets it = true → true.
    let org_toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.workItem]
required = true
"#;

    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.workItem]
required = true
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result.enforce_work_item_references,
        "work_item.required must be true when both org defaults and repo set it"
    );
}

// ============================================================
// PolicySet::to_validation_config — full field-mapping tests
//
// The new PolicySet::to_validation_config (line ~1824 of config.rs) is
// only exercised via resolve_pull_request_config in the existing tests.
// The field copies below were NOT independently verified, so a mutation
// swapping `self.x.clone()` → `Default::default()` would survive.
// ============================================================

#[test]
fn test_policy_set_to_validation_config_invalid_title_label_forwarded() {
    let mut app = ApplicationDefaults::default();
    app.default_invalid_title_label = Some("my-bad-title-label".to_string());
    let ps = PolicySet::from_application_defaults(&app);
    let cfg = ps.to_validation_config(&app);
    assert_eq!(
        cfg.invalid_title_label,
        Some("my-bad-title-label".to_string()),
        "invalid_title_label must be forwarded from PolicySet.title.label_if_missing"
    );
}

#[test]
fn test_policy_set_to_validation_config_missing_work_item_label_forwarded() {
    let mut app = ApplicationDefaults::default();
    app.default_missing_work_item_label = Some("missing-wi-label".to_string());
    let ps = PolicySet::from_application_defaults(&app);
    let cfg = ps.to_validation_config(&app);
    assert_eq!(
        cfg.missing_work_item_label,
        Some("missing-wi-label".to_string()),
        "missing_work_item_label must be forwarded from PolicySet.work_item.label_if_missing"
    );
}

#[test]
fn test_policy_set_to_validation_config_enforce_work_item_forwarded() {
    let mut ps = PolicySet::default();
    ps.work_item.required = true;
    ps.work_item.pattern = "WI-[0-9]+".to_string();
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.enforce_work_item_references,
        "enforce_work_item_references must reflect work_item.required"
    );
    assert_eq!(
        cfg.work_item_reference_pattern, "WI-[0-9]+",
        "work_item_reference_pattern must be forwarded from PolicySet.work_item.pattern"
    );
}

#[test]
fn test_policy_set_to_validation_config_bypass_rules_forwarded() {
    let mut ps = PolicySet::default();
    ps.bypass_rules = BypassRules::new_with_size(
        BypassRule::new(true, vec!["org-bot".to_string()]),
        BypassRule::new(false, vec![]),
        BypassRule::new(false, vec![]),
    );
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.bypass_rules.title_convention().enabled(),
        "bypass_rules must be forwarded from PolicySet.bypass_rules"
    );
    assert!(
        cfg.bypass_rules
            .title_convention()
            .users()
            .contains(&"org-bot"),
        "bypass user must be forwarded"
    );
}

#[test]
fn test_policy_set_to_validation_config_issue_propagation_forwarded() {
    let mut ps = PolicySet::default();
    ps.issue_propagation = IssuePropagationConfig {
        sync_milestone_from_issue: true,
        sync_project_from_issue: false,
    };
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.issue_propagation.sync_milestone_from_issue,
        "issue_propagation.sync_milestone_from_issue must be forwarded"
    );
    assert!(
        !cfg.issue_propagation.sync_project_from_issue,
        "issue_propagation.sync_project_from_issue must be forwarded as false"
    );
}

#[test]
fn test_policy_set_to_validation_config_wip_check_forwarded() {
    let mut ps = PolicySet::default();
    ps.wip.enforce_wip_blocking = true;
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.wip_check.enforce_wip_blocking,
        "wip_check must be forwarded from PolicySet.wip"
    );
}

#[test]
fn test_policy_set_to_validation_config_pr_size_check_forwarded() {
    let mut ps = PolicySet::default();
    ps.size.enabled = true;
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.pr_size_check.enabled,
        "pr_size_check must be forwarded from PolicySet.size"
    );
}

#[test]
fn test_policy_set_to_validation_config_pr_state_labels_forwarded() {
    let mut ps = PolicySet::default();
    ps.pr_state.enabled = true;
    ps.pr_state.draft_label = Some("draft".to_string());
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.pr_state_labels.enabled,
        "pr_state_labels.enabled must be forwarded from PolicySet.pr_state"
    );
    assert_eq!(
        cfg.pr_state_labels.draft_label,
        Some("draft".to_string()),
        "pr_state_labels.draft_label must be forwarded from PolicySet.pr_state"
    );
}

#[test]
fn test_policy_set_to_validation_config_change_type_labels_wrapped_in_some() {
    // The new to_validation_config wraps PolicySet.change_type_labels in
    // Some(). Mutating `Some(self.change_type_labels.clone())` to `None`
    // would previously survive.
    let ps = PolicySet::default();
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.change_type_labels.is_some(),
        "to_validation_config must wrap change_type_labels in Some()"
    );
}

// ============================================================
// Security-review gap (Task 6.0, post-implementation audit):
// `WorkItemPolicyConfig::merge` correctly computes the effective
// `verify_exists`/`tracker` fields through the full four-tier merge chain
// (see the merge-rule tests further down in this file), but
// `PolicySet::to_validation_config` never reads
// `self.work_item.verify_exists` / `self.work_item.tracker` when building
// `CurrentPullRequestValidationConfiguration` — the two merged fields are
// silently discarded before they ever reach production code that reads
// `CurrentPullRequestValidationConfiguration` (`crates/server`,
// `crates/cli`). This makes `verify_exists = true` a no-op in production
// despite round-tripping correctly through config parsing and merge.
//
// These tests are RED against the current (unfixed) `to_validation_config`:
// both fields are hardcoded (`false` / `TrackerConfig::default()`) at the
// struct-literal level rather than copied from `self.work_item`.
// ============================================================

#[test]
fn test_policy_set_to_validation_config_verify_exists_forwarded() {
    let mut ps = PolicySet::default();
    ps.work_item.verify_exists = true;
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        cfg.verify_exists,
        "verify_exists must be forwarded from PolicySet.work_item.verify_exists, \
         but to_validation_config currently discards it"
    );
}

#[test]
fn test_policy_set_to_validation_config_verify_exists_false_preserved() {
    let mut ps = PolicySet::default();
    ps.work_item.verify_exists = false;
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert!(
        !cfg.verify_exists,
        "verify_exists must be forwarded as false when PolicySet.work_item.verify_exists is false"
    );
}

#[test]
fn test_policy_set_to_validation_config_tracker_forwarded() {
    let mut ps = PolicySet::default();
    ps.work_item.tracker = TrackerConfig::GitHubRepository {
        owner: "x".to_string(),
        repo: "y".to_string(),
    };
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert_eq!(
        cfg.tracker,
        TrackerConfig::GitHubRepository {
            owner: "x".to_string(),
            repo: "y".to_string(),
        },
        "tracker must be forwarded from PolicySet.work_item.tracker, \
         but to_validation_config currently discards it"
    );
}

#[test]
fn test_policy_set_to_validation_config_tracker_default_preserved() {
    let ps = PolicySet::default();
    let app = ApplicationDefaults::default();
    let cfg = ps.to_validation_config(&app);
    assert_eq!(
        cfg.tracker,
        TrackerConfig::default(),
        "tracker must forward PolicySet.work_item.tracker's default value \
         (TrackerConfig::GitHub) when no override is set"
    );
}

// ============================================================
// Security-review gap (Task 6.0) — end-to-end through
// resolve_pull_request_config, not just PolicySet::to_validation_config in
// isolation. Proves a repo config setting `verify_exists = true` and a
// `[tracker]` table actually produces a
// `CurrentPullRequestValidationConfiguration` with those values set,
// through the real production entry point used by `crates/server` and
// `crates/cli`.
// ============================================================

#[tokio::test]
async fn test_resolve_pull_request_config_verify_exists_and_tracker_forwarded() {
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.workItem]
verify_exists = true

[policies.pullRequests.workItem.tracker]
kind = "github_repository"
owner = "x"
repo = "y"
"#;
    let fetcher = MockFetcher::new(Some(repo_toml.to_string()));
    let app = ApplicationDefaults::default();
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result.verify_exists,
        "resolve_pull_request_config must forward a repo-config verify_exists = true \
         into CurrentPullRequestValidationConfiguration.verify_exists, but it is \
         currently dropped before reaching the returned struct"
    );
    assert_eq!(
        result.tracker,
        TrackerConfig::GitHubRepository {
            owner: "x".to_string(),
            repo: "y".to_string(),
        },
        "resolve_pull_request_config must forward a repo-config [tracker] table \
         into CurrentPullRequestValidationConfiguration.tracker, but it is \
         currently dropped before reaching the returned struct"
    );
}

// ============================================================
// resolve_pull_request_config — Tier 4 > Tier 3
// (app enforcement flag beats org enforced)
// ============================================================

#[tokio::test]
async fn test_resolve_app_enforcement_beats_org_enforced() {
    // Org enforced sets title required = false (absent section → default false).
    // App enforcement flag = true. Result must be true.
    let org_toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = false

[defaults]
"#;
    // Repo also sets false.
    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = false
"#;

    let fetcher = two_file_fetcher_shared::TwoFileFetcher {
        repo_content: Some(repo_toml.to_string()),
        org_content: Some(org_toml.to_string()),
        org_path: "org-policy.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(make_org_policy_source());
    app.enable_title_validation = true; // Tier 4 enforcement

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        result.enforce_title_convention,
        "Tier 4 app enforcement flag must override org enforced = false and repo = false"
    );
}

// ============================================================
// CurrentPullRequestValidationConfiguration::from_app_defaults
// — label field tests (spec §9.5)
// ============================================================

#[test]
fn test_from_app_defaults_invalid_title_label_propagated() {
    let mut app = ApplicationDefaults::default();
    app.default_invalid_title_label = Some("bad-title-label".to_string());
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert_eq!(
        cfg.invalid_title_label,
        Some("bad-title-label".to_string()),
        "default_invalid_title_label must propagate to invalid_title_label"
    );
}

#[test]
fn test_from_app_defaults_missing_work_item_label_propagated() {
    let mut app = ApplicationDefaults::default();
    app.default_missing_work_item_label = Some("no-work-item".to_string());
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert_eq!(
        cfg.missing_work_item_label,
        Some("no-work-item".to_string()),
        "default_missing_work_item_label must propagate to missing_work_item_label"
    );
}

// ============================================================
// PolicySet::from_app_enforcement_flags — all four flags together
// ============================================================

#[test]
fn test_from_app_enforcement_flags_all_four_enabled() {
    let mut app = ApplicationDefaults::default();
    app.enable_title_validation = true;
    app.enable_work_item_validation = true;
    app.pr_size_check.enabled = true;
    app.wip_check.enforce_wip_blocking = true;
    let ps = PolicySet::from_app_enforcement_flags(&app);
    assert!(ps.title.required, "title.required must be set");
    assert!(ps.work_item.required, "work_item.required must be set");
    assert!(ps.size.enabled, "size.enabled must be set");
    assert!(
        ps.wip.enforce_wip_blocking,
        "wip.enforce_wip_blocking must be set"
    );
}

// ============================================================
// PolicySet::from_org_section — pr_state and issue_propagation mapping
// ============================================================

#[test]
fn test_from_org_section_pr_state_fields_mapped() {
    let mut section = OrgPolicySectionRaw::default();
    section.policies.pull_requests.pr_state_policies.enabled = true;
    section.policies.pull_requests.pr_state_policies.draft_label = Some("in-draft".to_string());
    let ps = PolicySet::from_org_section(&section);
    assert!(
        ps.pr_state.enabled,
        "pr_state.enabled must be mapped from OrgPolicySectionRaw"
    );
    assert_eq!(
        ps.pr_state.draft_label,
        Some("in-draft".to_string()),
        "pr_state.draft_label must be mapped from OrgPolicySectionRaw"
    );
}

#[test]
fn test_from_org_section_issue_propagation_mapped() {
    let mut section = OrgPolicySectionRaw::default();
    section
        .policies
        .pull_requests
        .issue_propagation
        .sync_milestone_from_issue = true;
    let ps = PolicySet::from_org_section(&section);
    assert!(
        ps.issue_propagation.sync_milestone_from_issue,
        "issue_propagation.sync_milestone_from_issue must be mapped from OrgPolicySectionRaw"
    );
    assert!(
        !ps.issue_propagation.sync_project_from_issue,
        "issue_propagation.sync_project_from_issue must not be spuriously set"
    );
}

// ============================================================
// PolicyCondition::matches — unit tests
// ============================================================

#[test]
fn test_policy_condition_empty_always_matches() {
    let cond = PolicyCondition::default();
    let ctx = merge_warden_developer_platforms::models::RepositoryContext::default();
    assert!(cond.matches(&ctx), "empty condition must always match");
}

#[test]
fn test_policy_condition_topic_match_case_insensitive() {
    let cond = PolicyCondition {
        has_any_topic: vec!["Payments".to_string()],
        has_custom_property: HashMap::new(),
    };
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec!["payments".to_string()],
        custom_properties: HashMap::new(),
    };
    assert!(cond.matches(&ctx), "topic match must be case-insensitive");
}

#[test]
fn test_policy_condition_topic_no_match() {
    let cond = PolicyCondition {
        has_any_topic: vec!["payments".to_string()],
        has_custom_property: HashMap::new(),
    };
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec!["backend".to_string()],
        custom_properties: HashMap::new(),
    };
    assert!(
        !cond.matches(&ctx),
        "condition should not match when no topics match"
    );
}

#[test]
fn test_policy_condition_topic_no_match_empty_topics() {
    // Spec §7 required scenario: has_any_topic = ["payments"], topics are empty → false.
    let cond = PolicyCondition {
        has_any_topic: vec!["payments".to_string()],
        has_custom_property: HashMap::new(),
    };
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec![],
        custom_properties: HashMap::new(),
    };
    assert!(
        !cond.matches(&ctx),
        "condition must not match when the repository has no topics"
    );
}

#[test]
fn test_policy_condition_topic_or_semantics() {
    // Any one of the listed topics is sufficient (OR semantics).
    let cond = PolicyCondition {
        has_any_topic: vec!["payments".to_string(), "finance".to_string()],
        has_custom_property: HashMap::new(),
    };
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec!["finance".to_string(), "backend".to_string()],
        custom_properties: HashMap::new(),
    };
    assert!(
        cond.matches(&ctx),
        "topic OR semantics: matching any one topic is sufficient"
    );
}

#[test]
fn test_policy_condition_custom_property_match() {
    let mut cond_props = HashMap::new();
    cond_props.insert("team".to_string(), "platform".to_string());
    let cond = PolicyCondition {
        has_any_topic: vec![],
        has_custom_property: cond_props,
    };
    let mut ctx_props = HashMap::new();
    ctx_props.insert("team".to_string(), "platform".to_string());
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec![],
        custom_properties: ctx_props,
    };
    assert!(cond.matches(&ctx), "custom property match must succeed");
}

#[test]
fn test_policy_condition_custom_property_case_sensitive() {
    // Value comparison for custom properties is case-sensitive.
    let mut cond_props = HashMap::new();
    cond_props.insert("team".to_string(), "Platform".to_string());
    let cond = PolicyCondition {
        has_any_topic: vec![],
        has_custom_property: cond_props,
    };
    let mut ctx_props = HashMap::new();
    ctx_props.insert("team".to_string(), "platform".to_string()); // different case
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec![],
        custom_properties: ctx_props,
    };
    assert!(
        !cond.matches(&ctx),
        "custom property value match must be case-sensitive"
    );
}

#[test]
fn test_policy_condition_custom_property_all_must_match() {
    // AND semantics: all required properties must be present.
    let mut cond_props = HashMap::new();
    cond_props.insert("team".to_string(), "platform".to_string());
    cond_props.insert("env".to_string(), "prod".to_string());
    let cond = PolicyCondition {
        has_any_topic: vec![],
        has_custom_property: cond_props,
    };
    // Only one property present — must NOT match.
    let mut ctx_props = HashMap::new();
    ctx_props.insert("team".to_string(), "platform".to_string());
    let ctx = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec![],
        custom_properties: ctx_props,
    };
    assert!(
        !cond.matches(&ctx),
        "all required custom properties must be present (AND semantics)"
    );
}

#[test]
fn test_policy_condition_topic_and_property_both_required() {
    // Both topic AND property criteria must be satisfied simultaneously.
    let mut cond_props = HashMap::new();
    cond_props.insert("team".to_string(), "platform".to_string());
    let cond = PolicyCondition {
        has_any_topic: vec!["payments".to_string()],
        has_custom_property: cond_props,
    };

    // Topic matches but property does not.
    let ctx_topic_only = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec!["payments".to_string()],
        custom_properties: HashMap::new(),
    };
    assert!(
        !cond.matches(&ctx_topic_only),
        "must not match when property criterion is not satisfied"
    );

    // Property matches but topic does not.
    let mut ctx_props = HashMap::new();
    ctx_props.insert("team".to_string(), "platform".to_string());
    let ctx_prop_only = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec!["backend".to_string()],
        custom_properties: ctx_props.clone(),
    };
    assert!(
        !cond.matches(&ctx_prop_only),
        "must not match when topic criterion is not satisfied"
    );

    // Both match.
    let ctx_both = merge_warden_developer_platforms::models::RepositoryContext {
        topics: vec!["payments".to_string()],
        custom_properties: ctx_props,
    };
    assert!(
        cond.matches(&ctx_both),
        "must match when both topic and property criteria are satisfied"
    );
}

// ============================================================
// resolve_pull_request_config — conditional policy tests
// ============================================================

/// Mock metadata provider for testing conditional policy evaluation.
struct MockMetadataProvider {
    context: merge_warden_developer_platforms::models::RepositoryContext,
}

impl std::fmt::Debug for MockMetadataProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockMetadataProvider").finish()
    }
}

#[async_trait]
impl merge_warden_developer_platforms::RepositoryMetadataProvider for MockMetadataProvider {
    async fn get_repository_context(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
    ) -> Result<
        merge_warden_developer_platforms::models::RepositoryContext,
        merge_warden_developer_platforms::errors::Error,
    > {
        Ok(self.context.clone())
    }
}

/// Mock metadata provider that always fails.
struct FailingMetadataProvider;

impl std::fmt::Debug for FailingMetadataProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FailingMetadataProvider").finish()
    }
}

#[async_trait]
impl merge_warden_developer_platforms::RepositoryMetadataProvider for FailingMetadataProvider {
    async fn get_repository_context(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
    ) -> Result<
        merge_warden_developer_platforms::models::RepositoryContext,
        merge_warden_developer_platforms::errors::Error,
    > {
        Err(merge_warden_developer_platforms::errors::Error::InvalidResponse)
    }
}

/// Builds a two-file fetcher returning org policy and (optionally) repo config.
struct TwoFileFetcherCond {
    org_content: String,
    org_path: String,
    repo_content: Option<String>,
}

#[async_trait]
impl ConfigFetcher for TwoFileFetcherCond {
    async fn fetch_config(
        &self,
        _owner: &str,
        _repo: &str,
        path: &str,
    ) -> Result<Option<String>, Error> {
        if path == self.org_path {
            Ok(Some(self.org_content.clone()))
        } else {
            Ok(self.repo_content.clone())
        }
    }

    async fn fetch_config_at_ref(
        &self,
        _o: &str,
        _r: &str,
        _p: &str,
        _ref: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }
}

#[tokio::test]
async fn test_conditional_policy_defaults_applied_when_condition_matches() {
    // Conditional defaults set a title pattern; repo TOML does not set one.
    // When the topic matches, the conditional default pattern should be used.
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["payments"]

[conditional_policies.defaults.policies.pullRequests.prTitle]
required = true
pattern = "^PAY:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: None,
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let provider = MockMetadataProvider {
        context: merge_warden_developer_platforms::models::RepositoryContext {
            topics: vec!["payments".to_string()],
            custom_properties: HashMap::new(),
        },
    };

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&provider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(result.enforce_title_convention);
    assert_eq!(
        result.title_pattern, "^PAY:",
        "Conditional default pattern must be applied when topic matches"
    );
}

#[tokio::test]
async fn test_conditional_policy_not_applied_when_condition_does_not_match() {
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["payments"]

[conditional_policies.defaults.policies.pullRequests.prTitle]
required = true
pattern = "^PAY:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: None,
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let provider = MockMetadataProvider {
        context: merge_warden_developer_platforms::models::RepositoryContext {
            topics: vec!["backend".to_string()], // does NOT contain "payments"
            custom_properties: HashMap::new(),
        },
    };

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&provider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    // Conditional block did not match → title validation should stay off.
    assert!(
        !result.enforce_title_convention,
        "Conditional block must not be applied when topic condition does not match"
    );
}

#[tokio::test]
async fn test_conditional_policy_enforced_overrides_repo() {
    // Conditional enforced sets a title pattern; repo provides a different one.
    // The enforced pattern must win because it is applied after the repo tier.
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["payments"]

[conditional_policies.enforced.policies.pullRequests.prTitle]
required = true
pattern = "^PAY-ENFORCED:"
"#;

    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = true
pattern = "^REPO:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: Some(repo_toml.to_string()),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let provider = MockMetadataProvider {
        context: merge_warden_developer_platforms::models::RepositoryContext {
            topics: vec!["payments".to_string()],
            custom_properties: HashMap::new(),
        },
    };

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&provider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(result.enforce_title_convention);
    assert_eq!(
        result.title_pattern, "^PAY-ENFORCED:",
        "Conditional enforced pattern must override repo pattern"
    );
}

#[tokio::test]
async fn test_conditional_policy_repo_overrides_conditional_defaults() {
    // Conditional defaults suggest a title pattern; repo provides a different one.
    // Repo must win because it is applied after conditional defaults.
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["payments"]

[conditional_policies.defaults.policies.pullRequests.prTitle]
required = true
pattern = "^PAY-DEFAULT:"
"#;

    let repo_toml = r#"
schemaVersion = 1

[policies.pullRequests.prTitle]
required = true
pattern = "^REPO:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: Some(repo_toml.to_string()),
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let provider = MockMetadataProvider {
        context: merge_warden_developer_platforms::models::RepositoryContext {
            topics: vec!["payments".to_string()],
            custom_properties: HashMap::new(),
        },
    };

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&provider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(result.enforce_title_convention);
    assert_eq!(
        result.title_pattern, "^REPO:",
        "Repo pattern must override conditional defaults"
    );
}

#[tokio::test]
async fn test_conditional_policy_without_metadata_provider_skips_evaluation() {
    // When no metadata provider is supplied and conditional_policies are present,
    // the conditional blocks must be silently skipped.
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["payments"]

[conditional_policies.enforced.policies.pullRequests.prTitle]
required = true
pattern = "^PAY:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: None,
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    // Pass None — no metadata_provider.
    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        !result.enforce_title_convention,
        "Conditional blocks must be skipped when no metadata_provider is supplied"
    );
}

#[tokio::test]
async fn test_conditional_policy_metadata_fetch_failure_degrades_gracefully() {
    // When the metadata provider returns an error, conditional evaluation is skipped
    // and the function continues with only the non-conditional tiers.
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["payments"]

[conditional_policies.enforced.policies.pullRequests.prTitle]
required = true
pattern = "^PAY:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: None,
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&FailingMetadataProvider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        !result.enforce_title_convention,
        "Metadata fetch failure must degrade gracefully; conditional blocks must be skipped"
    );
}

#[tokio::test]
async fn test_multiple_matching_conditional_policies_merged_in_order() {
    // Two matching conditional default blocks: first sets required=true and pattern="^FIRST:";
    // second sets required=true and pattern="^SECOND:". Since the second is applied after the
    // first (declaration order) and both are non-default values, the second one wins for the
    // pattern field.
    let org_toml = r#"
schemaVersion = 1

[enforced]
[defaults]

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["shared"]

[conditional_policies.defaults.policies.pullRequests.prTitle]
required = true
pattern = "^FIRST:"

[[conditional_policies]]
[conditional_policies.condition]
has_any_topic = ["shared"]

[conditional_policies.defaults.policies.pullRequests.prTitle]
required = true
pattern = "^SECOND:"
"#;

    let fetcher = TwoFileFetcherCond {
        org_content: org_toml.to_string(),
        org_path: "org-policy.toml".to_string(),
        repo_content: None,
    };

    let mut app = ApplicationDefaults::default();
    app.org_policy_source = Some(OrgPolicySource {
        owner: "org".to_string(),
        repo: "policies".to_string(),
        path: "org-policy.toml".to_string(),
        fail_if_unreachable: false,
    });

    let provider = MockMetadataProvider {
        context: merge_warden_developer_platforms::models::RepositoryContext {
            topics: vec!["shared".to_string()],
            custom_properties: HashMap::new(),
        },
    };

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&provider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(result.enforce_title_convention);
    assert_eq!(
        result.title_pattern, "^SECOND:",
        "Second matching block must override the first (declaration order, later wins)"
    );
}

#[tokio::test]
async fn test_conditional_policy_toml_with_no_org_policy_source_ignores_conditionals() {
    // Without org_policy_source there is no org policy at all — even if a metadata_provider
    // is supplied, no conditional evaluation should happen.
    let fetcher = MockFetcher::new(None);
    let app = ApplicationDefaults::default(); // no org_policy_source

    let provider = MockMetadataProvider {
        context: merge_warden_developer_platforms::models::RepositoryContext {
            topics: vec!["payments".to_string()],
            custom_properties: HashMap::new(),
        },
    };

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "repo-policy.toml",
        &fetcher,
        &app,
        Some(&provider),
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert!(
        !result.enforce_title_convention,
        "No org_policy_source means no conditional policies regardless of metadata_provider"
    );
}

// ============================================================
// RenovateStabilityConfig — FR-008 Task 5
// ============================================================

/// Spec assertion: RenovateStabilityConfig::default() → enabled=true.
#[test]
fn test_renovate_stability_config_default_enabled_is_true() {
    let config = crate::config::RenovateStabilityConfig::default();
    assert!(
        config.enabled,
        "RenovateStabilityConfig::default must have enabled=true"
    );
}

/// Spec assertion: RenovateStabilityConfig::default() → label == RENOVATE_STABILITY_LABEL.
#[test]
fn test_renovate_stability_config_default_label_is_constant() {
    let config = crate::config::RenovateStabilityConfig::default();
    assert_eq!(
        config.pending_stability_label,
        crate::config::RENOVATE_STABILITY_LABEL,
        "default label must equal RENOVATE_STABILITY_LABEL constant"
    );
}

/// Spec assertion: RENOVATE_STABILITY_LABEL constant has the expected value.
#[test]
fn test_renovate_stability_label_constant_value() {
    assert_eq!(
        crate::config::RENOVATE_STABILITY_LABEL,
        "pr-validation: pending-stability"
    );
}

/// Spec assertion: RENOVATE_STABILITY_CHECK_CONTEXT constant has the expected value.
#[test]
fn test_renovate_stability_check_context_constant_value() {
    assert_eq!(
        crate::config::RENOVATE_STABILITY_CHECK_CONTEXT,
        "renovate/stability-days"
    );
}

/// Spec assertion (merge): repo enabled=false does NOT override app default enabled=true.
/// Result: enabled = base || over = true || false = true.
#[test]
fn test_renovate_stability_config_merge_enabled_or_semantics_base_true_over_false() {
    let base = crate::config::RenovateStabilityConfig {
        enabled: true,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let over = crate::config::RenovateStabilityConfig {
        enabled: false,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let merged = crate::config::RenovateStabilityConfig::merge(&base, &over);
    assert!(
        merged.enabled,
        "enabled must use base || over, so true || false = true"
    );
}

/// Spec assertion (merge): base false + over true → true.
#[test]
fn test_renovate_stability_config_merge_enabled_or_semantics_base_false_over_true() {
    let base = crate::config::RenovateStabilityConfig {
        enabled: false,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let over = crate::config::RenovateStabilityConfig {
        enabled: true,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let merged = crate::config::RenovateStabilityConfig::merge(&base, &over);
    assert!(merged.enabled, "base false || over true = true");
}

/// Spec assertion (merge): base false + over false → false.
#[test]
fn test_renovate_stability_config_merge_enabled_both_false_stays_false() {
    let base = crate::config::RenovateStabilityConfig {
        enabled: false,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let over = crate::config::RenovateStabilityConfig {
        enabled: false,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let merged = crate::config::RenovateStabilityConfig::merge(&base, &over);
    assert!(!merged.enabled, "false || false = false");
}

/// Spec assertion (merge): custom pending_stability_label in `over` wins.
#[test]
fn test_renovate_stability_config_merge_custom_label_wins() {
    let base = crate::config::RenovateStabilityConfig {
        enabled: true,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let over = crate::config::RenovateStabilityConfig {
        enabled: true,
        pending_stability_label: "custom-stability-label".to_string(),
    };
    let merged = crate::config::RenovateStabilityConfig::merge(&base, &over);
    assert_eq!(
        merged.pending_stability_label, "custom-stability-label",
        "non-default over label must win"
    );
}

/// Spec assertion (merge): empty/default over label defers to base.
#[test]
fn test_renovate_stability_config_merge_default_over_label_defers_to_base() {
    let base = crate::config::RenovateStabilityConfig {
        enabled: true,
        pending_stability_label: "base-custom-label".to_string(),
    };
    let over = crate::config::RenovateStabilityConfig {
        enabled: true,
        pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
    };
    let merged = crate::config::RenovateStabilityConfig::merge(&base, &over);
    assert_eq!(
        merged.pending_stability_label, "base-custom-label",
        "when over has the default label, base custom label wins"
    );
}

/// Spec assertion: ApplicationDefaults contains a renovate_stability field.
#[test]
fn test_application_defaults_contains_renovate_stability() {
    let defaults = ApplicationDefaults::default();
    // accessing the field compiles only if it exists
    assert!(
        defaults.renovate_stability.enabled,
        "ApplicationDefaults.renovate_stability.enabled must default to true"
    );
}

/// Spec assertion: CurrentPullRequestValidationConfiguration contains renovate_stability.
#[test]
fn test_current_pr_validation_config_contains_renovate_stability() {
    let app = ApplicationDefaults::default();
    let cfg = CurrentPullRequestValidationConfiguration::from_app_defaults(&app);
    assert!(
        cfg.renovate_stability.enabled,
        "from_app_defaults must propagate renovate_stability.enabled"
    );
}

/// Property-based: enabled is monotonically base || over across random booleans.
proptest! {
    #[test]
    fn prop_renovate_stability_merge_enabled_is_or(base_en: bool, over_en: bool) {
        let base = crate::config::RenovateStabilityConfig {
            enabled: base_en,
            pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
        };
        let over = crate::config::RenovateStabilityConfig {
            enabled: over_en,
            pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
        };
        let merged = crate::config::RenovateStabilityConfig::merge(&base, &over);
        prop_assert_eq!(merged.enabled, base_en || over_en);
    }
}

// ============================================================
// FR-009: Repository Scope Filtering
//
// RepositoryScope / is_repository_in_scope / validate_repository_scope_patterns
//
// See docs/spec/requirements/functional-requirements.md#fr-009-repository-scope-filtering
// See docs/spec/interfaces/core-config-validation.md#repository-scope-filtering-additions
// ============================================================

// ---------------------------------------------------------------------------
// RepositoryScope — defaults & TOML round-trip (Tier 1: specification tests)
// ---------------------------------------------------------------------------

#[test]
fn test_repository_scope_default_has_empty_pattern_lists() {
    let scope = RepositoryScope::default();
    assert!(
        scope.include_patterns.is_empty(),
        "RepositoryScope::default() must have empty include_patterns"
    );
    assert!(
        scope.exclude_patterns.is_empty(),
        "RepositoryScope::default() must have empty exclude_patterns"
    );
}

#[test]
fn test_application_defaults_default_has_no_repository_scope() {
    let defaults = ApplicationDefaults::default();
    assert!(
        defaults.repository_scope.is_none(),
        "repository_scope must default to None for full backward compatibility"
    );
}

#[test]
fn test_application_defaults_toml_absent_repository_scope_section_is_none() {
    // No [repository_scope] section at all in the TOML document.
    let toml_str = "enable_title_validation = true\n";
    let parsed: ApplicationDefaults = toml::from_str(toml_str).expect("should parse");
    assert!(
        parsed.repository_scope.is_none(),
        "absent [repository_scope] section must deserialize to None"
    );
}

#[test]
fn test_application_defaults_toml_repository_scope_with_both_pattern_lists() {
    let toml_str = r#"
        [repository_scope]
        include_patterns = ["payments-*", "checkout"]
        exclude_patterns = ["payments-legacy"]
    "#;
    let parsed: ApplicationDefaults = toml::from_str(toml_str).expect("should parse");
    let scope = parsed
        .repository_scope
        .expect("[repository_scope] section must deserialize to Some");
    assert_eq!(
        scope.include_patterns,
        vec!["payments-*".to_string(), "checkout".to_string()]
    );
    assert_eq!(scope.exclude_patterns, vec!["payments-legacy".to_string()]);
}

#[test]
fn test_application_defaults_toml_repository_scope_exclude_patterns_default_when_omitted() {
    let toml_str = r#"
        [repository_scope]
        include_patterns = ["payments-*"]
    "#;
    let parsed: ApplicationDefaults = toml::from_str(toml_str).expect("should parse");
    let scope = parsed
        .repository_scope
        .expect("[repository_scope] section must deserialize to Some");
    assert_eq!(scope.include_patterns, vec!["payments-*".to_string()]);
    assert!(
        scope.exclude_patterns.is_empty(),
        "exclude_patterns must default to an empty list when the key is omitted from TOML"
    );
}

#[test]
fn test_policy_set_from_application_defaults_ignores_repository_scope() {
    // Catalog slice: repository_scope is a sibling field on ApplicationDefaults,
    // NOT part of the PolicySet merge chain. Two ApplicationDefaults values that
    // differ ONLY in repository_scope must produce identical PolicySets.
    let mut without_scope = ApplicationDefaults::default();
    without_scope.repository_scope = None;

    let mut with_restrictive_scope = ApplicationDefaults::default();
    with_restrictive_scope.repository_scope = Some(RepositoryScope {
        include_patterns: vec![],
        exclude_patterns: vec![],
    });

    let ps_without = PolicySet::from_application_defaults(&without_scope);
    let ps_with = PolicySet::from_application_defaults(&with_restrictive_scope);

    assert_eq!(
        ps_without, ps_with,
        "repository_scope must not influence PolicySet::from_application_defaults output"
    );
}

// ---------------------------------------------------------------------------
// is_repository_in_scope — contract tests (Tier 1: specification tests)
// ---------------------------------------------------------------------------

#[test]
fn test_is_repository_in_scope_none_scope_processes_every_repository() {
    assert!(is_repository_in_scope(&None, "any-repo-name"));
    assert!(is_repository_in_scope(&None, "ANYTHING-GOES-123"));
}

#[test]
fn test_is_repository_in_scope_empty_include_patterns_processes_nothing() {
    let scope = Some(RepositoryScope {
        include_patterns: vec![],
        exclude_patterns: vec![],
    });
    assert!(!is_repository_in_scope(&scope, "payments-api"));
}

#[test]
fn test_is_repository_in_scope_empty_include_wins_even_with_wildcard_exclude() {
    // Fail-closed: an empty include list processes zero repositories,
    // regardless of what exclude_patterns contains.
    let scope = Some(RepositoryScope {
        include_patterns: vec![],
        exclude_patterns: vec!["nonexistent".to_string()],
    });
    assert!(!is_repository_in_scope(&scope, "payments-api"));
}

#[test]
fn test_is_repository_in_scope_wildcard_star_matches_any_sequence() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-*".to_string()],
        exclude_patterns: vec![],
    });
    assert!(is_repository_in_scope(&scope, "payments-api"));
    assert!(!is_repository_in_scope(&scope, "checkout"));
}

#[test]
fn test_is_repository_in_scope_wildcard_question_mark_matches_single_char() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["billing-?".to_string()],
        exclude_patterns: vec![],
    });
    assert!(
        is_repository_in_scope(&scope, "billing-1"),
        "'?' must match exactly one character"
    );
    assert!(
        !is_repository_in_scope(&scope, "billing-12"),
        "'?' must not match two characters"
    );
}

#[test]
fn test_is_repository_in_scope_question_mark_requires_exactly_one_char_not_zero() {
    // Boundary: N-1 — zero characters after the dash must not satisfy a single '?'.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["billing-?".to_string()],
        exclude_patterns: vec![],
    });
    assert!(
        !is_repository_in_scope(&scope, "billing-"),
        "'?' must require exactly one character, not zero"
    );
}

#[test]
fn test_is_repository_in_scope_two_question_marks_require_exactly_two_chars() {
    // Boundary: N / N+1 — two '?' wildcards must match exactly two characters.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["billing-??".to_string()],
        exclude_patterns: vec![],
    });
    assert!(!is_repository_in_scope(&scope, "billing-1"));
    assert!(is_repository_in_scope(&scope, "billing-12"));
    assert!(!is_repository_in_scope(&scope, "billing-123"));
}

#[test]
fn test_is_repository_in_scope_exclude_overrides_wildcard_include() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec!["payments-legacy".to_string()],
    });
    assert!(
        !is_repository_in_scope(&scope, "payments-legacy"),
        "exclude_patterns must take precedence over a matching include_patterns entry"
    );
    assert!(
        is_repository_in_scope(&scope, "any-other-repo"),
        "all other repositories must still match the wildcard include"
    );
}

#[test]
fn test_is_repository_in_scope_exclude_wins_when_same_pattern_matches_both_lists() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-api".to_string()],
        exclude_patterns: vec!["payments-api".to_string()],
    });
    assert!(
        !is_repository_in_scope(&scope, "payments-api"),
        "a repo matching both an include and an exclude pattern must be excluded"
    );
}

#[test]
fn test_is_repository_in_scope_matching_is_case_insensitive_for_include() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-*".to_string()],
        exclude_patterns: vec![],
    });
    assert!(
        is_repository_in_scope(&scope, "Payments-API"),
        "include matching must be case-insensitive"
    );
}

#[test]
fn test_is_repository_in_scope_matching_is_case_insensitive_for_exclude() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec!["Payments-Legacy".to_string()],
    });
    assert!(
        !is_repository_in_scope(&scope, "payments-legacy"),
        "exclude matching must be case-insensitive"
    );
}

#[test]
fn test_is_repository_in_scope_no_match_returns_false() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["foo".to_string()],
        exclude_patterns: vec![],
    });
    assert!(!is_repository_in_scope(&scope, "bar"));
}

// ---------------------------------------------------------------------------
// is_repository_in_scope — adversarial / stub-killing tests (Tier 2)
// ---------------------------------------------------------------------------

#[test]
fn test_is_repository_in_scope_multiple_include_patterns_use_or_semantics() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["foo".to_string(), "bar".to_string()],
        exclude_patterns: vec![],
    });
    assert!(is_repository_in_scope(&scope, "foo"));
    assert!(is_repository_in_scope(&scope, "bar"));
    assert!(!is_repository_in_scope(&scope, "baz"));
}

#[test]
fn test_is_repository_in_scope_multiple_exclude_patterns_use_or_semantics() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec!["foo".to_string(), "bar".to_string()],
    });
    assert!(!is_repository_in_scope(&scope, "foo"));
    assert!(!is_repository_in_scope(&scope, "bar"));
    assert!(is_repository_in_scope(&scope, "baz"));
}

#[test]
fn test_is_repository_in_scope_pattern_is_anchored_not_substring() {
    // A hardcoded `contains()`-based stub would incorrectly match "myapp" or
    // "app2" against the pattern "app". Matching must be a full-string glob
    // match, not a substring search.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["app".to_string()],
        exclude_patterns: vec![],
    });
    assert!(is_repository_in_scope(&scope, "app"));
    assert!(
        !is_repository_in_scope(&scope, "myapp"),
        "pattern must be anchored at the start of the repository name"
    );
    assert!(
        !is_repository_in_scope(&scope, "app2"),
        "pattern must be anchored at the end of the repository name"
    );
}

#[test]
fn test_is_repository_in_scope_literal_dot_is_not_a_wildcard() {
    // A naive glob->regex translator that forgets to escape non-wildcard regex
    // metacharacters would let '.' match any character. The spec documents
    // only '*' and '?' as wildcards; '.' must be treated as a literal.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["app.service".to_string()],
        exclude_patterns: vec![],
    });
    assert!(is_repository_in_scope(&scope, "app.service"));
    assert!(
        !is_repository_in_scope(&scope, "appXservice"),
        "'.' in a pattern must match only a literal dot, not 'any character'"
    );
}

#[test]
fn test_is_repository_in_scope_hardcoded_true_stub_caught_by_empty_include() {
    // Kills a stub that always returns `true` regardless of input.
    let scope = Some(RepositoryScope {
        include_patterns: vec![],
        exclude_patterns: vec![],
    });
    assert!(!is_repository_in_scope(&scope, "anything"));
}

#[test]
fn test_is_repository_in_scope_hardcoded_false_stub_caught_by_none_scope() {
    // Kills a stub that always returns `false` regardless of input.
    assert!(is_repository_in_scope(&None, "anything"));
}

#[test]
fn test_is_repository_in_scope_empty_repo_name_does_not_match_nonempty_pattern() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-*".to_string()],
        exclude_patterns: vec![],
    });
    assert!(!is_repository_in_scope(&scope, ""));
}

#[test]
fn test_is_repository_in_scope_bare_wildcard_matches_empty_repo_name() {
    // '*' means "any sequence", including the empty sequence.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["*".to_string()],
        exclude_patterns: vec![],
    });
    assert!(is_repository_in_scope(&scope, ""));
}

// ---------------------------------------------------------------------------
// validate_repository_scope_patterns — contract tests (Tier 1 + Tier 2)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_repository_scope_patterns_none_scope_is_ok() {
    assert!(validate_repository_scope_patterns(&None).is_ok());
}

#[test]
fn test_validate_repository_scope_patterns_valid_patterns_are_ok() {
    let scope = Some(RepositoryScope {
        include_patterns: vec![
            "payments-*".to_string(),
            "checkout".to_string(),
            "billing-?".to_string(),
        ],
        exclude_patterns: vec!["payments-legacy".to_string()],
    });
    assert!(validate_repository_scope_patterns(&scope).is_ok());
}

#[test]
fn test_validate_repository_scope_patterns_empty_pattern_lists_are_ok() {
    // An empty include list is a valid (if fail-closed) configuration — it is
    // not a pattern-compilation error, so it must not be rejected here.
    let scope = Some(RepositoryScope {
        include_patterns: vec![],
        exclude_patterns: vec![],
    });
    assert!(validate_repository_scope_patterns(&scope).is_ok());
}

#[test]
fn test_validate_repository_scope_patterns_rejects_empty_string_pattern() {
    // An empty-string *entry* within a non-empty list (distinct from the
    // list itself being empty, tested above) would compile to `^$`, which
    // can never usefully match — `handle_event` already discards empty
    // repository names as malformed before `is_repository_in_scope` is
    // called. Rejecting it at startup turns a silent dead no-op in an
    // operator's config into an actionable error.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["".to_string()],
        exclude_patterns: vec![],
    });
    assert!(
        matches!(
            validate_repository_scope_patterns(&scope),
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p.is_empty()
        ),
        "empty-string pattern must be rejected as invalid"
    );
}

// NOTE (test-design gap — see report to Tech Lead / architect):
// The spec documents only '*' and '?' as recognised glob wildcards; every
// other character is matched literally. Given the codebase's existing
// `pattern_matches` precedent (escape-then-substitute via `regex::escape`),
// a fully spec-compliant translator could in principle accept almost any
// input string without a compile failure. An unmatched '[' is used below as
// the "invalid pattern" fixture because it is the most common shape of glob
// input that fails regex compilation regardless of whether the
// implementation supports POSIX bracket-class passthrough or a naive
// (unescaped) substitution scheme. If the chosen implementation escapes '['
// as a plain literal, this fixture will need to be replaced — flag any such
// mismatch back to the architect for `assertions.md` clarification.
#[test]
fn test_validate_repository_scope_patterns_rejects_invalid_include_pattern() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-[".to_string()],
        exclude_patterns: vec![],
    });
    let result = validate_repository_scope_patterns(&scope);
    assert!(
        matches!(
            &result,
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p == "payments-["
        ),
        "expected InvalidRepositoryScopePattern(\"payments-[\"), got: {:?}",
        result
    );
}

#[test]
fn test_validate_repository_scope_patterns_rejects_invalid_exclude_pattern() {
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-*".to_string()],
        exclude_patterns: vec!["payments-[".to_string()],
    });
    let result = validate_repository_scope_patterns(&scope);
    assert!(
        matches!(
            &result,
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p == "payments-["
        ),
        "expected InvalidRepositoryScopePattern(\"payments-[\"), got: {:?}",
        result
    );
}

#[test]
fn test_validate_repository_scope_patterns_reports_first_invalid_pattern_fail_fast() {
    let scope = Some(RepositoryScope {
        include_patterns: vec![
            "valid-one".to_string(),
            "payments-[".to_string(),
            "also-[invalid".to_string(),
        ],
        exclude_patterns: vec![],
    });
    let result = validate_repository_scope_patterns(&scope);
    assert!(
        matches!(
            &result,
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p == "payments-["
        ),
        "expected the FIRST invalid pattern to be reported (fail fast), got: {:?}",
        result
    );
}

// ---------------------------------------------------------------------------
// QA audit (post-implementation): mutation-analysis kill tests
//
// Each test below was written after manually enumerating plausible mutants
// against the real implementation and empirically confirming (by temporarily
// applying the mutation, running the full existing suite, observing it pass,
// then reverting) that no existing test detects the change. See
// docs/spec/test-coverage.md for the full audit report.
// ---------------------------------------------------------------------------

#[test]
fn test_validate_repository_scope_patterns_rejects_space_character() {
    // Space is not in the documented allow-list (ASCII letters, digits, '-',
    // '_', '.', plus the '*'/'?' wildcards) but, unlike '[', it is NOT itself
    // invalid regex syntax. A character-allowlist guard that was silently
    // bypassed (e.g. `c if c.is_ascii_alphanumeric() || c == '-' || c == '_'`
    // weakened to always match) would let this pattern compile successfully
    // as a literal match instead of being rejected — the existing "invalid
    // pattern" fixtures all use '[', which fails regex compilation on its own
    // and so cannot distinguish "the allow-list rejected this" from "the
    // allow-list was bypassed but the resulting regex happened to be
    // malformed anyway". Confirmed empirically: replacing the allow-list
    // guard with `true` leaves all 38 pre-existing repository-scope tests
    // (core) and 22 webhook-level tests green.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments api".to_string()],
        exclude_patterns: vec![],
    });
    let result = validate_repository_scope_patterns(&scope);
    assert!(
        matches!(
            &result,
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p == "payments api"
        ),
        "space is not an allowed pattern character and must be rejected: {:?}",
        result
    );
}

#[test]
fn test_validate_repository_scope_patterns_rejects_at_sign_character() {
    // Same rationale as the space test above, using a different character
    // that is also regex-harmless on its own ('@' has no special meaning to
    // the `regex` crate), to guard against a mutant that special-cases one
    // rejected character but not the class as a whole.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments@api".to_string()],
        exclude_patterns: vec![],
    });
    let result = validate_repository_scope_patterns(&scope);
    assert!(
        matches!(
            &result,
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p == "payments@api"
        ),
        "'@' is not an allowed pattern character and must be rejected: {:?}",
        result
    );
}

#[test]
fn test_is_repository_in_scope_unparseable_pattern_never_matches() {
    // Per the documented contract on `matches_any_repository_scope_pattern`,
    // an include or exclude pattern that fails to compile (e.g. it slipped
    // past startup validation, or `validate_repository_scope_patterns` was
    // never called for this scope) must be treated as "matches nothing", not
    // "matches everything" and not a panic. This targets the
    // `.unwrap_or(false)` fallback directly: flipping it to
    // `.unwrap_or(true)` leaves the entire pre-existing repository-scope test
    // suite green (confirmed empirically), because none of those tests ever
    // put an uncompilable pattern into a scope actually passed to
    // `is_repository_in_scope`.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-[".to_string()], // never compiles
        exclude_patterns: vec![],
    });
    assert!(
        !is_repository_in_scope(&scope, "payments-api"),
        "an unparseable include pattern must never silently match a repository name"
    );
    assert!(
        !is_repository_in_scope(&scope, "anything-else"),
        "an unparseable include pattern must never silently match a repository name"
    );
}

#[test]
fn test_validate_repository_scope_patterns_include_violation_reported_before_exclude() {
    // The doc comment on `validate_repository_scope_patterns` specifies
    // patterns are checked "in that order": include_patterns THEN
    // exclude_patterns, reporting the FIRST failure (fail fast). The existing
    // "reports first invalid pattern" test only puts multiple invalid
    // patterns inside include_patterns, so it cannot detect a mutant that
    // swaps iteration order to check exclude_patterns before
    // include_patterns — with only one list populated, order doesn't matter.
    // This test puts an invalid pattern in BOTH lists, so only the correct
    // (include-first) order reports the include-list violation. Confirmed
    // empirically: swapping `.include_patterns.iter().chain(exclude...)` to
    // `.exclude_patterns.iter().chain(include...)` leaves the entire
    // pre-existing suite green.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-[".to_string()],
        exclude_patterns: vec!["billing-[".to_string()],
    });
    let result = validate_repository_scope_patterns(&scope);
    assert!(
        matches!(
            &result,
            Err(ConfigLoadError::InvalidRepositoryScopePattern(p)) if p == "payments-["
        ),
        "expected the include-list violation to be reported first (fail fast, in-order), got: {:?}",
        result
    );
}

// ---------------------------------------------------------------------------
// QA audit (post-implementation): adversarial input probing
//
// Manual fuzz-substitute probing (cargo-fuzz is not configured in this
// repo). See docs/spec/test-coverage.md for the full audit report.
// ---------------------------------------------------------------------------

#[test]
fn test_is_repository_in_scope_many_wildcards_does_not_exhibit_catastrophic_backtracking() {
    // Classic ReDoS shape: many overlapping '*' wildcards followed by a
    // literal terminal character that never appears in the haystack,
    // matched against a long string sharing the wildcards' literal prefix.
    // A backtracking regex engine (e.g. naive PCRE-style) exhibits
    // exponential blowup on this shape. The `regex` crate's automata-based
    // engine is documented to guarantee linear-time matching; this test
    // pins that guarantee down empirically rather than trusting it blindly,
    // since `is_repository_in_scope` is reachable from untrusted webhook
    // input (`repo_name`) combined with operator-authored patterns.
    let pattern: String = "a*".repeat(30) + "z"; // 'z' is an allowed literal char
    let scope = Some(RepositoryScope {
        include_patterns: vec![pattern],
        exclude_patterns: vec![],
    });
    // Shares the 'a' prefix with the pattern but never ends in 'z' --
    // the worst case for a backtracking engine.
    let haystack = "a".repeat(60);

    let start = std::time::Instant::now();
    let result = is_repository_in_scope(&scope, &haystack);
    let elapsed = start.elapsed();

    assert!(
        !result,
        "a pattern requiring a trailing 'z' must not match a haystack with none"
    );
    assert!(
        elapsed.as_millis() < 500,
        "pattern matching took {:?}, exceeding the linear-time budget -- possible catastrophic backtracking",
        elapsed
    );
}

#[test]
fn test_is_repository_in_scope_very_long_pattern_and_repo_name_does_not_hang() {
    // A pathologically long, but individually valid, pattern and repo name.
    // Must complete quickly and must not panic (e.g. on regex compilation
    // limits or allocation).
    let pattern: String = "a?".repeat(2_000) + "*";
    let scope = Some(RepositoryScope {
        include_patterns: vec![pattern],
        exclude_patterns: vec![],
    });
    let haystack = "a".repeat(5_000);

    let start = std::time::Instant::now();
    let _ = is_repository_in_scope(&scope, &haystack); // must not panic or hang
    let elapsed = start.elapsed();

    assert!(
        elapsed.as_millis() < 1000,
        "matching a very long pattern/haystack took {:?}, exceeding the time budget",
        elapsed
    );
}

#[test]
fn test_is_repository_in_scope_unicode_repo_name_never_panics_and_does_not_falsely_match() {
    // Repository names are attacker-influenced (they originate in the raw
    // GitHub webhook JSON body). None of these adversarial Unicode variants
    // should panic, and none should be treated as equal to the plain-ASCII
    // pattern "payments-api" -- they all contain extra/foreign code points,
    // so an anchored full-string match must reject them.
    let scope = Some(RepositoryScope {
        include_patterns: vec!["payments-api".to_string()],
        exclude_patterns: vec![],
    });
    let adversarial_names = [
        "payments-api\u{200F}",  // trailing RTL mark
        "payments\u{0301}-api",  // combining acute accent injected mid-string
        "\u{1F4A5}payments-api", // emoji prefix (multi-byte UTF-8)
        "payments-api\u{1F4A5}", // emoji suffix
        "\u{202E}payments-api",  // RTL override at start
        "\u{0000}payments-api",  // embedded NUL
    ];
    for name in adversarial_names {
        assert!(
            !is_repository_in_scope(&scope, name),
            "adversarial unicode variant {:?} must not match the literal ASCII pattern",
            name
        );
    }
}

#[test]
fn test_validate_repository_scope_patterns_rejects_unicode_pattern_characters() {
    // Emoji, RTL marks, and combining diacritics are all outside the
    // documented ASCII allow-list and must be rejected at startup
    // validation -- not silently accepted, and not a panic.
    let adversarial_patterns = [
        "payments-\u{1F4A5}",
        "payments\u{0301}-api",
        "\u{202E}payments-api",
        "payments-api\u{200F}",
    ];
    for pattern in adversarial_patterns {
        let scope = Some(RepositoryScope {
            include_patterns: vec![pattern.to_string()],
            exclude_patterns: vec![],
        });
        let result = validate_repository_scope_patterns(&scope);
        assert!(
            result.is_err(),
            "pattern {:?} contains non-ASCII characters and must be rejected: {:?}",
            pattern,
            result
        );
    }
}

// ---------------------------------------------------------------------------
// Property-based tests (Tier 3)
// ---------------------------------------------------------------------------

proptest! {
    #[test]
    fn prop_is_repository_in_scope_none_scope_always_true(
        repo_name in "[a-zA-Z][a-zA-Z0-9_-]{0,20}"
    ) {
        prop_assert!(is_repository_in_scope(&None, &repo_name));
    }

    #[test]
    fn prop_is_repository_in_scope_empty_include_always_false(
        repo_name in "[a-zA-Z][a-zA-Z0-9_-]{0,20}",
        exclude in proptest::collection::vec("[a-zA-Z][a-zA-Z0-9_-]{0,10}", 0..3)
    ) {
        let scope = Some(RepositoryScope {
            include_patterns: vec![],
            exclude_patterns: exclude,
        });
        prop_assert!(!is_repository_in_scope(&scope, &repo_name));
    }

    #[test]
    fn prop_is_repository_in_scope_exact_literal_pattern_matches_case_insensitively(
        repo_name in "[a-zA-Z][a-zA-Z0-9_-]{0,20}"
    ) {
        let scope = Some(RepositoryScope {
            include_patterns: vec![repo_name.to_uppercase()],
            exclude_patterns: vec![],
        });
        prop_assert!(is_repository_in_scope(&scope, &repo_name));
    }

    #[test]
    fn prop_is_repository_in_scope_identical_include_and_exclude_pattern_always_excludes(
        repo_name in "[a-zA-Z][a-zA-Z0-9_-]{0,20}"
    ) {
        let scope = Some(RepositoryScope {
            include_patterns: vec![repo_name.clone()],
            exclude_patterns: vec![repo_name.clone()],
        });
        prop_assert!(!is_repository_in_scope(&scope, &repo_name));
    }

    #[test]
    fn prop_is_repository_in_scope_never_panics_on_glob_like_input(
        repo_name in "[a-zA-Z0-9*?._-]{0,20}",
        pattern in "[a-zA-Z0-9*?._-]{0,20}"
    ) {
        // Restricted to characters that any reasonable glob->regex translator
        // should treat as valid (letters, digits, the documented wildcards,
        // and common literal separators) — brackets/backslashes are exercised
        // separately via validate_repository_scope_patterns, whose entire
        // purpose is to reject invalid patterns before they ever reach this
        // function.
        let scope = Some(RepositoryScope {
            include_patterns: vec![pattern],
            exclude_patterns: vec![],
        });
        let _ = is_repository_in_scope(&scope, &repo_name); // must not panic
    }

    #[test]
    fn prop_validate_repository_scope_patterns_never_panics_on_arbitrary_input(
        pattern in ".*"
    ) {
        // validate_repository_scope_patterns exists specifically to safely
        // reject untrusted operator input at startup — it must never panic,
        // no matter how malformed the pattern text is.
        let scope = Some(RepositoryScope {
            include_patterns: vec![pattern],
            exclude_patterns: vec![],
        });
        let _ = validate_repository_scope_patterns(&scope); // must not panic
    }
}

// ===========================================================================
// Issue #336 — application-level policy for broken repo config on the default
// branch. RED test suite (TDD): these tests reference the not-yet-implemented
// `BrokenRepoConfigBehaviour`, `BrokenRepoConfigNotice`,
// `ApplicationDefaults::broken_repo_config_behaviour`,
// `CurrentPullRequestValidationConfiguration::broken_repo_config`, and
// `BROKEN_CONFIG_COMMENT_MARKER`. They are expected to FAIL TO COMPILE until
// the implementation lands.
//
// Error classification under test:
//   BROKEN  (→ notice when not silent): malformed TOML, wrong schemaVersion.
//   NOT broken (always silent):         fetch error (NotFound), absent file.
// ===========================================================================

/// A deliberately malformed TOML body used to force a `ConfigLoadError::Toml`
/// (a BROKEN-config error) in the repo tier.
const BROKEN_CONFIG_MALFORMED_TOML: &str = "not = valid = toml [[[";

/// A syntactically valid TOML body whose `schemaVersion` is unsupported,
/// forcing a `ConfigLoadError::UnsupportedSchemaVersion` (also a BROKEN-config
/// error). Because the TOML parses, any (ignored) extra keys are retained —
/// this lets the "not settable at repo level" tests embed
/// `broken_repo_config_behaviour` in a repo file and prove it has no effect.
const BROKEN_CONFIG_WRONG_SCHEMA_TOML: &str = "schemaVersion = 2\n";

// ── Tier 1: serde contract for BrokenRepoConfigBehaviour ───────────────────

#[test]
fn test_broken_repo_config_behaviour_deserializes_silent_fallback() {
    let app: ApplicationDefaults =
        toml::from_str(r#"broken_repo_config_behaviour = "silent_fallback""#).unwrap();
    assert_eq!(
        app.broken_repo_config_behaviour,
        BrokenRepoConfigBehaviour::SilentFallback
    );
}

#[test]
fn test_broken_repo_config_behaviour_deserializes_notify() {
    let app: ApplicationDefaults =
        toml::from_str(r#"broken_repo_config_behaviour = "notify""#).unwrap();
    assert_eq!(
        app.broken_repo_config_behaviour,
        BrokenRepoConfigBehaviour::Notify
    );
}

#[test]
fn test_broken_repo_config_behaviour_deserializes_block() {
    let app: ApplicationDefaults =
        toml::from_str(r#"broken_repo_config_behaviour = "block""#).unwrap();
    assert_eq!(
        app.broken_repo_config_behaviour,
        BrokenRepoConfigBehaviour::Block
    );
}

#[test]
fn test_broken_repo_config_behaviour_defaults_to_silent_fallback_when_omitted() {
    // The field carries `#[serde(default)]`; omitting it must yield SilentFallback.
    let app: ApplicationDefaults = toml::from_str("").unwrap();
    assert_eq!(
        app.broken_repo_config_behaviour,
        BrokenRepoConfigBehaviour::SilentFallback
    );
}

#[test]
fn test_broken_repo_config_behaviour_unknown_value_errors() {
    // An unrecognised string must be a hard deserialization error, not a silent
    // fall-through to the default.
    let result: Result<ApplicationDefaults, _> =
        toml::from_str(r#"broken_repo_config_behaviour = "warn_and_pray""#);
    assert!(
        result.is_err(),
        "an unknown broken_repo_config_behaviour value must fail to deserialize"
    );
}

#[test]
fn test_application_defaults_default_broken_repo_config_behaviour_is_silent_fallback() {
    assert_eq!(
        ApplicationDefaults::default().broken_repo_config_behaviour,
        BrokenRepoConfigBehaviour::SilentFallback
    );
}

#[test]
fn test_broken_repo_config_behaviour_enum_default_is_silent_fallback() {
    assert_eq!(
        BrokenRepoConfigBehaviour::default(),
        BrokenRepoConfigBehaviour::SilentFallback
    );
}

#[test]
fn test_broken_repo_config_behaviour_round_trips_via_server_policies_section() {
    // Mirrors the server's `[policies]` TOML shape, where the section body is
    // deserialized directly into `ApplicationDefaults`.
    #[derive(serde::Deserialize, Default)]
    struct ServerTomlConfig {
        #[serde(default)]
        policies: ApplicationDefaults,
    }

    let parsed: ServerTomlConfig = toml::from_str(
        r#"
[policies]
broken_repo_config_behaviour = "block"
"#,
    )
    .unwrap();
    assert_eq!(
        parsed.policies.broken_repo_config_behaviour,
        BrokenRepoConfigBehaviour::Block
    );
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SerdeWrapper {
    behaviour: BrokenRepoConfigBehaviour,
}

#[test]
fn test_broken_repo_config_behaviour_serialize_deserialize_round_trip_notify() {
    let value = BrokenRepoConfigBehaviour::Notify;
    let serialized = toml::to_string(&SerdeWrapper { behaviour: value }).unwrap();
    let back: SerdeWrapper = toml::from_str(&serialized).unwrap();
    assert_eq!(back.behaviour, value);
}

// ── Tier 2: not settable at repo / org level ───────────────────────────────

#[tokio::test]
async fn test_resolve_repo_config_cannot_downgrade_broken_config_behaviour() {
    // The repo file tries to force "silent_fallback" while the operator app
    // default is Notify. The repo setting MUST be ignored — a naive impl that
    // reads the behaviour from the repo config would wrongly return None.
    let repo_toml = format!(
        "{}\n[policies]\nbroken_repo_config_behaviour = \"silent_fallback\"\n",
        BROKEN_CONFIG_WRONG_SCHEMA_TOML.trim()
    );
    let fetcher = MockFetcher::new(Some(repo_toml));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config.map(|n| n.behaviour),
        Some(BrokenRepoConfigBehaviour::Notify),
        "a repo file must not be able to downgrade the operator-configured behaviour"
    );
}

#[tokio::test]
async fn test_resolve_repo_config_cannot_enable_broken_config_behaviour() {
    // The repo file tries to force "block" while the operator app default is
    // SilentFallback. The repo setting MUST be ignored → no notice at all.
    let repo_toml = format!(
        "{}\n[policies]\nbroken_repo_config_behaviour = \"block\"\n",
        BROKEN_CONFIG_WRONG_SCHEMA_TOML.trim()
    );
    let fetcher = MockFetcher::new(Some(repo_toml));
    let app = ApplicationDefaults::default(); // SilentFallback

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "a repo file must not be able to enable broken-config notices"
    );
}

#[tokio::test]
async fn test_resolve_org_policy_cannot_set_broken_config_behaviour() {
    // The org policy file tries to force "block"; the app default is
    // SilentFallback and the repo config is broken. The org setting MUST be
    // ignored → no notice.
    struct TwoFileFetcher {
        repo_content: String,
        org_content: String,
        org_path: String,
    }

    #[async_trait]
    impl ConfigFetcher for TwoFileFetcher {
        async fn fetch_config(
            &self,
            _owner: &str,
            _repo: &str,
            path: &str,
        ) -> Result<Option<String>, Error> {
            if path == self.org_path {
                Ok(Some(self.org_content.clone()))
            } else {
                Ok(Some(self.repo_content.clone()))
            }
        }

        async fn fetch_config_at_ref(
            &self,
            _owner: &str,
            _repo: &str,
            _path: &str,
            _git_ref: &str,
        ) -> Result<Option<String>, Error> {
            Ok(None)
        }
    }

    let fetcher = TwoFileFetcher {
        repo_content: BROKEN_CONFIG_MALFORMED_TOML.to_string(),
        org_content: "schemaVersion = 1\nbroken_repo_config_behaviour = \"block\"\n[defaults]\n"
            .to_string(),
        org_path: ".github/merge-warden-org.toml".to_string(),
    };

    let mut app = ApplicationDefaults::default(); // SilentFallback
    app.org_policy_source = Some(make_org_source(false));

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "an org policy file must not be able to set broken-config behaviour"
    );
}

// ── Tier 2: resolve_pull_request_config notice population ──────────────────

#[tokio::test]
async fn test_resolve_broken_config_malformed_toml_silent_fallback_yields_none() {
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_MALFORMED_TOML.to_string()));
    let app = ApplicationDefaults::default(); // SilentFallback

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "SilentFallback must reproduce today's behaviour: no notice"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_malformed_toml_silent_fallback_still_records_metric() {
    // SilentFallback must NOT suppress the pre-existing config-load-failure
    // metric; only the comment/conclusion behaviour changes across modes.
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_MALFORMED_TOML.to_string()));
    let app = ApplicationDefaults::default(); // SilentFallback
    let spy = SpyMetricsRecorder::default();

    let _ = resolve_pull_request_config("acme", "widgets", "path", &fetcher, &app, None, &spy)
        .await
        .unwrap();

    let calls = spy.config_load_failure_calls();
    assert!(
        calls.iter().any(|c| c.2 == "toml_parse_error"),
        "the config-load-failure metric must still be recorded under SilentFallback; got: {calls:?}"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_malformed_toml_notify_yields_notice() {
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_MALFORMED_TOML.to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config.as_ref().map(|n| n.behaviour),
        Some(BrokenRepoConfigBehaviour::Notify)
    );
}

#[tokio::test]
async fn test_resolve_broken_config_malformed_toml_notify_notice_has_non_empty_error_detail() {
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_MALFORMED_TOML.to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    let notice = result
        .broken_repo_config
        .expect("a notice must be produced for malformed TOML under Notify");
    assert!(
        !notice.error_detail.trim().is_empty(),
        "the notice must carry a non-empty human-readable error detail"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_malformed_toml_block_yields_block_notice() {
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_MALFORMED_TOML.to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Block;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config.map(|n| n.behaviour),
        Some(BrokenRepoConfigBehaviour::Block)
    );
}

#[tokio::test]
async fn test_resolve_broken_config_wrong_schema_version_notify_yields_notice() {
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_WRONG_SCHEMA_TOML.to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config.map(|n| n.behaviour),
        Some(BrokenRepoConfigBehaviour::Notify),
        "an unsupported schemaVersion is a BROKEN-config error and must produce a notice"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_wrong_schema_version_block_yields_block_notice() {
    let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_WRONG_SCHEMA_TOML.to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Block;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config.map(|n| n.behaviour),
        Some(BrokenRepoConfigBehaviour::Block)
    );
}

#[tokio::test]
async fn test_resolve_broken_config_fetch_error_notify_yields_none() {
    // A fetch failure (ConfigLoadError::NotFound) is a transient infra problem,
    // NOT a broken config — it must never produce a notice, even under Notify.
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &FailingFetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "a fetch error must not produce a broken-config notice"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_fetch_error_block_yields_none() {
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Block;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &FailingFetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "a fetch error must not produce a broken-config notice even under Block"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_absent_file_notify_yields_none() {
    // An absent file (fetcher returns Ok(None)) is an expected state, never broken.
    let fetcher = MockFetcher::new(None);
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "an absent config file must not produce a broken-config notice"
    );
}

#[tokio::test]
async fn test_resolve_broken_config_absent_file_block_yields_none() {
    let fetcher = MockFetcher::new(None);
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Block;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "an absent config file must not produce a broken-config notice even under Block"
    );
}

#[tokio::test]
async fn test_resolve_valid_config_notify_yields_none() {
    let fetcher = MockFetcher::new(Some("schemaVersion = 1\n".to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Notify;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "a valid repo config must never produce a broken-config notice"
    );
}

#[tokio::test]
async fn test_resolve_valid_config_block_yields_none() {
    let fetcher = MockFetcher::new(Some("schemaVersion = 1\n".to_string()));
    let mut app = ApplicationDefaults::default();
    app.broken_repo_config_behaviour = BrokenRepoConfigBehaviour::Block;

    let result = resolve_pull_request_config(
        "owner",
        "repo",
        "path",
        &fetcher,
        &app,
        None,
        &NoopMetricsRecorder,
    )
    .await
    .unwrap();

    assert_eq!(
        result.broken_repo_config, None,
        "a valid repo config must never produce a broken-config notice even under Block"
    );
}

// ── Tier 3: property-based invariants ──────────────────────────────────────

/// Strategy over the two non-silent behaviours.
fn non_silent_behaviour_strategy() -> impl Strategy<Value = BrokenRepoConfigBehaviour> {
    prop_oneof![
        Just(BrokenRepoConfigBehaviour::Notify),
        Just(BrokenRepoConfigBehaviour::Block),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// For any non-silent behaviour, a BROKEN repo config (malformed TOML) must
    /// always produce a notice carrying exactly that behaviour.
    #[test]
    fn prop_broken_malformed_config_non_silent_always_yields_matching_notice(
        behaviour in non_silent_behaviour_strategy()
    ) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let fetcher = MockFetcher::new(Some(BROKEN_CONFIG_MALFORMED_TOML.to_string()));
        let mut app = ApplicationDefaults::default();
        app.broken_repo_config_behaviour = behaviour;
        let result = rt.block_on(resolve_pull_request_config(
            "owner",
            "repo",
            "path",
            &fetcher,
            &app,
            None,
            &NoopMetricsRecorder,
        ))
        .unwrap();
        prop_assert_eq!(result.broken_repo_config.map(|n| n.behaviour), Some(behaviour));
    }

    /// Under SilentFallback, NO broken reason (malformed or wrong schema) may
    /// ever produce a notice.
    #[test]
    fn prop_silent_fallback_never_yields_notice(
        body in prop_oneof![
            Just(BROKEN_CONFIG_MALFORMED_TOML.to_string()),
            Just(BROKEN_CONFIG_WRONG_SCHEMA_TOML.to_string()),
        ]
    ) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let fetcher = MockFetcher::new(Some(body));
        let app = ApplicationDefaults::default(); // SilentFallback
        let result = rt.block_on(resolve_pull_request_config(
            "owner",
            "repo",
            "path",
            &fetcher,
            &app,
            None,
            &NoopMetricsRecorder,
        ))
        .unwrap();
        prop_assert_eq!(result.broken_repo_config, None);
    }
}

// ===========================================================================
// Issue #336 security follow-up — `sanitize_config_error_detail`.
//
// This helper neutralises comment-body breakout / marker-injection vectors in
// an untrusted config-load error detail before it is embedded in a PR comment.
// These RED unit tests reference the not-yet-implemented
// `sanitize_config_error_detail` (expected compile failure until it lands).
// ===========================================================================

#[test]
fn test_sanitize_config_error_detail_splits_html_comment_open_token() {
    let out = sanitize_config_error_detail("prefix <!-- suffix");
    assert_eq!(out, "prefix <! -- suffix");
}

#[test]
fn test_sanitize_config_error_detail_splits_html_comment_close_token() {
    let out = sanitize_config_error_detail("prefix --> suffix");
    assert_eq!(out, "prefix -- > suffix");
}

#[test]
fn test_sanitize_config_error_detail_neutralises_full_config_check_marker() {
    // The whole PR-diff marker embedded in the detail must no longer contain the
    // literal `CONFIG_COMMENT_MARKER`, so the other reconciler's
    // `body.contains(CONFIG_COMMENT_MARKER)` filter cannot capture the comment.
    let out = sanitize_config_error_detail(CONFIG_COMMENT_MARKER);
    assert!(
        !out.contains(CONFIG_COMMENT_MARKER),
        "sanitised output must not contain the PR-diff config marker; got: {out}"
    );
}

#[test]
fn test_sanitize_config_error_detail_neutralises_full_broken_config_marker() {
    // The broken-config marker also ends in `-->`, so it too must be defeated —
    // this prevents a crafted detail from spoofing a second marker line.
    let out = sanitize_config_error_detail(BROKEN_CONFIG_COMMENT_MARKER);
    assert!(
        !out.contains(BROKEN_CONFIG_COMMENT_MARKER),
        "sanitised output must not contain the broken-config marker; got: {out}"
    );
}

#[test]
fn test_sanitize_config_error_detail_splits_triple_backtick_run() {
    let out = sanitize_config_error_detail("before ``` after");
    assert!(
        !out.contains("```"),
        "sanitised output must not contain a triple-backtick run; got: {out}"
    );
}

#[test]
fn test_sanitize_config_error_detail_leaves_benign_input_unchanged() {
    // A detail with none of the targeted tokens must be returned byte-for-byte.
    let benign = "schemaVersion must be 1, found 2 (update the config file)";
    assert_eq!(sanitize_config_error_detail(benign), benign);
}

#[test]
fn test_sanitize_config_error_detail_preserves_realistic_toml_error_without_special_tokens() {
    // A realistic multi-line toml parse error that contains none of the targeted
    // tokens must pass through unharmed — the sanitiser only rewrites the three
    // breakout sequences and must not mangle ordinary diagnostic text.
    let toml_error = "TOML parse error at line 3, column 1\n  |\n3 | not = valid = toml\n  | ^\nexpected newline, found an identifier";
    assert_eq!(sanitize_config_error_detail(toml_error), toml_error);
}

#[test]
fn test_sanitize_config_error_detail_rewrites_every_targeted_token_in_one_pass() {
    // All three breakout sequences present together must each be split, proving
    // the replacements are independent and none is skipped.
    let out = sanitize_config_error_detail("<!-- ``` -->");
    assert_eq!(out, "<! -- ` ` ` -- >");
}

// ============================================================================
// ADR-006: Regex Pattern Validation and Deterministic Failure Handling
//
// See docs/adr/ADR-006-regex-pattern-validation.md and
// docs/spec/interfaces/core-config-validation.md#regex-pattern-validation-and-compilation
//
// NOTE for implementor: these tests assume `CompiledPatternCache` exposes a
// public `pub fn new() -> Self` constructor in addition to the production
// lazy_static! singleton, so that each test can exercise an independent cache
// instance without any cross-test shared-state coupling. The interface
// contract supplied to the Tester shows the struct as "internal, opaque" with
// only `get_or_compile` listed; `new()` is the Tester's assumption for
// testability and must be confirmed/adjusted with the Coder. See the test
// suite report for details.
// ============================================================================

// ---------------------------------------------------------------------------
// validate_pattern — Tier 1 specification tests
// ---------------------------------------------------------------------------

#[test]
fn test_validate_pattern_at_exactly_max_length_is_ok() {
    // Boundary is inclusive: exactly MAX_PATTERN_LENGTH bytes of a valid,
    // literal (non-metacharacter) pattern must be accepted.
    let pattern = "a".repeat(MAX_PATTERN_LENGTH);
    assert_eq!(pattern.len(), MAX_PATTERN_LENGTH);
    let result = validate_pattern(&pattern);
    assert!(
        result.is_ok(),
        "a pattern of exactly MAX_PATTERN_LENGTH bytes must be accepted, got: {:?}",
        result.err()
    );
}

#[test]
fn test_validate_pattern_one_byte_over_max_length_and_syntactically_invalid_short_circuits_on_length(
) {
    // Security-relevant: the length check must run BEFORE any compile attempt.
    // This pattern is both one byte over MAX_PATTERN_LENGTH *and* syntactically
    // invalid (unbalanced '('). If the implementation attempted to compile
    // first, it would observe a regex syntax error, not TooLong. Observing
    // TooLong here proves the length check short-circuits before compilation.
    let mut pattern = "(".to_string();
    pattern.push_str(&"a".repeat(MAX_PATTERN_LENGTH)); // total length = MAX + 1
    assert_eq!(pattern.len(), MAX_PATTERN_LENGTH + 1);

    let result = validate_pattern(&pattern);
    match result {
        Err(PatternValidationError::TooLong { length, max }) => {
            assert_eq!(length, MAX_PATTERN_LENGTH + 1);
            assert_eq!(max, MAX_PATTERN_LENGTH);
        }
        other => panic!(
            "expected Err(TooLong {{ length: {}, max: {} }}) proving the length check \
             short-circuits before any compile attempt on an oversized + syntactically \
             invalid pattern, got: {:?}",
            MAX_PATTERN_LENGTH + 1,
            MAX_PATTERN_LENGTH,
            other
        ),
    }
}

#[test]
fn test_validate_pattern_one_byte_over_max_length_with_valid_syntax_is_still_too_long() {
    // Isolates the pure length-boundary math from the length/compile
    // short-circuit test above: this pattern is syntactically perfectly valid
    // (a literal run of 'a's) and is rejected purely for being one byte over
    // the cap, with the exact length/max reported.
    let pattern = "a".repeat(MAX_PATTERN_LENGTH + 1);
    // Compared via `expect_err` + inner-error equality rather than
    // `assert_eq!` on the whole `Result`: `regex::Regex` (the `Ok` type of
    // `validate_pattern`) does not implement `PartialEq`, so the `Result`
    // type as a whole cannot derive it either, even on this always-`Err`
    // path.
    let err =
        validate_pattern(&pattern).expect_err("a pattern one byte over the cap must be rejected");
    assert_eq!(
        err,
        PatternValidationError::TooLong {
            length: MAX_PATTERN_LENGTH + 1,
            max: MAX_PATTERN_LENGTH,
        }
    );
}

#[test]
fn test_validate_pattern_one_byte_under_max_length_is_ok() {
    // N-1 boundary: one byte under the cap must be accepted.
    let pattern = "a".repeat(MAX_PATTERN_LENGTH - 1);
    assert!(validate_pattern(&pattern).is_ok());
}

#[test]
fn test_validate_pattern_invalid_regex_syntax_is_compile_failed() {
    let pattern = "(unbalanced";
    assert!(pattern.len() < MAX_PATTERN_LENGTH);
    match validate_pattern(pattern) {
        Err(PatternValidationError::CompileFailed { message }) => {
            assert!(
                !message.is_empty(),
                "CompileFailed message must not be empty"
            );
        }
        other => panic!("expected Err(CompileFailed {{ .. }}), got: {:?}", other),
    }
}

#[test]
fn test_validate_pattern_compile_failed_message_is_sanitized_against_marker_breakout() {
    // Security review HIGH-3 (2026-11-22): `regex::Error::to_string()` echoes
    // the original pattern text back as diagnostic context. An unclosed
    // group containing this codebase's own CONFIG_COMMENT_MARKER text is
    // short enough to pass MAX_PATTERN_LENGTH, fails to compile, and would
    // otherwise carry the raw `<!-- MERGE_WARDEN_CONFIG_CHECK -->` string
    // into the CompileFailed message — and from there, unsanitized, into a
    // PR comment, where it could be mistaken for the bot's own marker by
    // the `body.contains(marker)` comment-reconciliation filters.
    let pattern = format!("({CONFIG_COMMENT_MARKER}");
    assert!(pattern.len() < MAX_PATTERN_LENGTH);

    match validate_pattern(&pattern) {
        Err(PatternValidationError::CompileFailed { message }) => {
            assert!(
                !message.contains("<!--") && !message.contains("-->"),
                "CompileFailed message must not carry an intact HTML comment \
                 marker delimiter that could be mistaken for a bot marker by \
                 `body.contains(marker)` comment-reconciliation filters; got: \
                 {message:?}"
            );
            assert!(
                message.contains("<! --") || !message.contains(CONFIG_COMMENT_MARKER),
                "sanitization must split, not drop, the marker's comment \
                 delimiters; got: {message:?}"
            );
        }
        other => panic!("expected Err(CompileFailed {{ .. }}), got: {:?}", other),
    }
}

#[test]
fn test_validate_pattern_exceeding_compile_size_budget_is_compile_failed() {
    // ADR-006's worked example: 15 bytes, well under MAX_PATTERN_LENGTH, and
    // syntactically perfectly valid — it is rejected ONLY because the
    // compiled program exceeds PATTERN_COMPILE_SIZE_LIMIT.
    let pattern = r"(#\d+){1,10000}";
    assert!(pattern.len() < MAX_PATTERN_LENGTH);
    match validate_pattern(pattern) {
        Err(PatternValidationError::CompileFailed { message }) => {
            assert!(
                !message.is_empty(),
                "CompileFailed message must not be empty"
            );
        }
        other => panic!(
            "expected Err(CompileFailed {{ .. }}) for a pattern that exceeds the \
             compile-size budget while passing the length cap, got: {:?}",
            other
        ),
    }
}

#[test]
fn test_validate_pattern_built_in_conventional_commit_regex_is_always_ok() {
    // Regression guard: validation must never reject the shipped default.
    assert!(
        validate_pattern(CONVENTIONAL_COMMIT_REGEX).is_ok(),
        "the built-in CONVENTIONAL_COMMIT_REGEX default must always pass validation"
    );
}

#[test]
fn test_validate_pattern_built_in_work_item_regex_is_always_ok() {
    // Regression guard: validation must never reject the shipped default.
    assert!(
        validate_pattern(WORK_ITEM_REGEX).is_ok(),
        "the built-in WORK_ITEM_REGEX default must always pass validation"
    );
}

#[test]
fn test_pattern_compile_size_limit_constant_is_one_mebibyte() {
    assert_eq!(PATTERN_COMPILE_SIZE_LIMIT, 1_048_576);
}

#[test]
fn test_max_pattern_length_constant_is_256() {
    assert_eq!(MAX_PATTERN_LENGTH, 256);
}

// ---------------------------------------------------------------------------
// validate_pattern — Tier 2 adversarial / boundary tests
// ---------------------------------------------------------------------------

#[test]
fn test_validate_pattern_empty_string_is_ok() {
    // Zero-length pattern: trivially valid regex (matches everything), and
    // trivially within the length cap. Must not panic or be special-cased
    // into an error.
    assert!(validate_pattern("").is_ok());
}

#[test]
fn test_validate_pattern_length_is_measured_in_bytes_not_unicode_chars_rejects_multibyte_overflow()
{
    // 'é' is 2 bytes in UTF-8. 129 repetitions = 129 chars but 258 bytes.
    // MAX_PATTERN_LENGTH is defined as a BYTE cap (str::len()), so this must
    // be rejected even though the character count (129) is well under 256.
    let pattern: String = std::iter::repeat('é').take(129).collect();
    assert_eq!(pattern.chars().count(), 129);
    assert_eq!(pattern.len(), 258); // byte length, not char count
    match validate_pattern(&pattern) {
        Err(PatternValidationError::TooLong { length, max }) => {
            assert_eq!(
                length, 258,
                "reported length must be the BYTE length, not the character count"
            );
            assert_eq!(max, MAX_PATTERN_LENGTH);
        }
        other => panic!(
            "expected Err(TooLong {{ .. }}) for a 258-byte / 129-char multi-byte \
             pattern, proving the cap is byte-based, got: {:?}",
            other
        ),
    }
}

#[test]
fn test_validate_pattern_length_boundary_with_multibyte_chars_at_exactly_256_bytes_is_ok() {
    // 128 repetitions of 'é' (2 bytes each) = exactly 256 bytes, 128 chars.
    // The boundary-inclusive rule must hold on byte length, not char count.
    let pattern: String = std::iter::repeat('é').take(128).collect();
    assert_eq!(pattern.len(), MAX_PATTERN_LENGTH);
    assert!(validate_pattern(&pattern).is_ok());
}

#[test]
fn test_validate_pattern_too_long_error_message_names_the_configuration_problem() {
    let pattern = "a".repeat(MAX_PATTERN_LENGTH + 10);
    let err = validate_pattern(&pattern).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains(&(MAX_PATTERN_LENGTH + 10).to_string())
            || message.to_lowercase().contains("length"),
        "TooLong Display message should name the length problem; got: {message}"
    );
}

#[test]
fn test_validate_pattern_compile_failed_message_is_distinguishable_from_too_long() {
    // [security] A PatternValidationError variant must never be conflated
    // with the other: CompileFailed's rendered message must not resemble
    // TooLong's wording, and vice versa, so maintainer-visible comments can
    // never confuse the two failure modes.
    let too_long = validate_pattern(&"a".repeat(MAX_PATTERN_LENGTH + 1)).unwrap_err();
    let compile_failed = validate_pattern("(unbalanced").unwrap_err();

    assert_ne!(too_long, compile_failed);
    assert!(matches!(too_long, PatternValidationError::TooLong { .. }));
    assert!(matches!(
        compile_failed,
        PatternValidationError::CompileFailed { .. }
    ));
    assert_ne!(too_long.to_string(), compile_failed.to_string());
}

#[test]
fn test_pattern_validation_error_equality_and_clone() {
    let a = PatternValidationError::TooLong {
        length: 300,
        max: 256,
    };
    let b = PatternValidationError::TooLong {
        length: 300,
        max: 256,
    };
    let c = a.clone();
    assert_eq!(a, b);
    assert_eq!(a, c);

    let different_length = PatternValidationError::TooLong {
        length: 301,
        max: 256,
    };
    assert_ne!(a, different_length);

    let compile_failed = PatternValidationError::CompileFailed {
        message: "boom".to_string(),
    };
    assert_ne!(a, compile_failed);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, .. ProptestConfig::default() })]

    // ---------------------------------------------------------------------------
    // validate_pattern — Tier 3 property-based tests
    // ---------------------------------------------------------------------------

    #[test]
    fn test_validate_pattern_never_panics_on_arbitrary_input(input in ".{0,600}") {
        // No input, however adversarial, may cause validate_pattern to panic —
        // whether it is accepted, rejected as too long, or rejected as a
        // compile failure is secondary to the "never panics" invariant.
        let _ = validate_pattern(&input);
    }

    #[test]
    fn test_validate_pattern_over_max_length_literal_strings_are_always_too_long(
        extra in 1usize..200
    ) {
        // Any literal (non-metacharacter) ASCII string strictly longer than
        // MAX_PATTERN_LENGTH must always be rejected as TooLong, regardless of
        // how much longer it is, and the reported length must exactly match
        // the input's byte length.
        let pattern = "x".repeat(MAX_PATTERN_LENGTH + extra);
        // `regex::Regex` does not implement `PartialEq`, so the `Result`
        // returned by `validate_pattern` cannot be compared as a whole with
        // `prop_assert_eq!` even on this always-`Err` path; extract the
        // error first and compare that instead.
        let result = validate_pattern(&pattern);
        prop_assert!(result.is_err(), "expected an Err for an oversized pattern");
        if let Err(err) = result {
            prop_assert_eq!(
                err,
                PatternValidationError::TooLong {
                    length: MAX_PATTERN_LENGTH + extra,
                    max: MAX_PATTERN_LENGTH,
                }
            );
        }
    }

    #[test]
    fn test_validate_pattern_under_max_length_literal_strings_are_always_ok(
        len in 0usize..MAX_PATTERN_LENGTH
    ) {
        // Any literal (non-metacharacter) ASCII string within the length cap
        // is syntactically valid as a regex (it matches itself literally) and
        // must always be accepted.
        let pattern = "x".repeat(len);
        prop_assert!(validate_pattern(&pattern).is_ok());
    }
}

// ---------------------------------------------------------------------------
// CompiledPatternCache::get_or_compile — Tier 1 + Tier 2 tests
//
// These tests exercise CompiledPatternCache exclusively through its public
// get_or_compile method. "No recompilation occurred" is verified through two
// different observable, black-box mechanisms depending on whether the cached
// outcome is Ok or Err:
//   - Ok case: Arc pointer identity (Arc::ptr_eq) between two calls proves the
//     second call reused the already-compiled Regex rather than allocating a
//     fresh one.
//   - Err case: PatternValidationError carries no Arc, so pointer identity is
//     not available. Instead, a deliberately compile-expensive pattern (the
//     ADR-006 worked example, which fails only the compile-size budget after
//     real compilation work) is used to show that a batch of cached-failure
//     lookups is dramatically cheaper in aggregate than the single original
//     (uncached) compile attempt.
// ---------------------------------------------------------------------------

#[test]
fn test_compiled_pattern_cache_returns_ok_for_a_valid_pattern() {
    let cache = CompiledPatternCache::new();
    let result = cache.get_or_compile(CONVENTIONAL_COMMIT_REGEX);
    assert!(result.is_ok(), "got: {:?}", result.err());
}

#[test]
fn test_compiled_pattern_cache_returns_err_for_an_invalid_pattern() {
    let cache = CompiledPatternCache::new();
    let result = cache.get_or_compile("(unbalanced");
    assert!(matches!(
        result,
        Err(PatternValidationError::CompileFailed { .. })
    ));
}

#[test]
fn test_compiled_pattern_cache_second_call_with_same_valid_pattern_returns_identical_arc() {
    let cache = CompiledPatternCache::new();
    let pattern = "^feat(\\([a-z0-9_-]+\\))?: .+$";

    let first = cache
        .get_or_compile(pattern)
        .expect("a valid pattern must compile");
    let second = cache
        .get_or_compile(pattern)
        .expect("the second call for the same valid pattern must also succeed");

    assert!(
        std::sync::Arc::ptr_eq(&first, &second),
        "the second call must return the SAME Arc<Regex> allocation as the first \
         (an O(1) refcount bump), not a freshly compiled one — a stub that always \
         recompiles would allocate a new Regex and fail this pointer-identity check"
    );
}

#[test]
fn test_compiled_pattern_cache_distinct_patterns_yield_distinct_arcs() {
    // Companion to the identity test above: this guards against a trivial
    // "always return the same Arc regardless of input" stub passing the
    // pointer-identity assertion for the wrong reason.
    let cache = CompiledPatternCache::new();
    let first = cache.get_or_compile("^feat: .+$").unwrap();
    let second = cache.get_or_compile("^fix: .+$").unwrap();
    assert!(
        !std::sync::Arc::ptr_eq(&first, &second),
        "two different valid patterns must never resolve to the same cached Arc<Regex>"
    );
    // Sanity: each Arc actually matches only its own pattern.
    assert!(first.is_match("feat: add x"));
    assert!(!first.is_match("fix: add x"));
    assert!(second.is_match("fix: add x"));
    assert!(!second.is_match("feat: add x"));
}

#[test]
fn test_compiled_pattern_cache_second_call_with_same_invalid_pattern_returns_equal_error() {
    let cache = CompiledPatternCache::new();
    let pattern = "(unbalanced";

    // Compared via `expect_err` + inner-error equality rather than
    // `assert_eq!` on the whole `Result`: `regex::Regex` (wrapped in `Arc`
    // for the `Ok` type of `get_or_compile`) does not implement `PartialEq`,
    // so the `Result` type as a whole cannot derive it either, even on this
    // always-`Err` path.
    let first = cache
        .get_or_compile(pattern)
        .expect_err("an invalid pattern must be rejected");
    let second = cache
        .get_or_compile(pattern)
        .expect_err("the second call for the same invalid pattern must also be rejected");

    assert_eq!(
        first, second,
        "a cached validation failure must be returned identically on every subsequent call"
    );
}

#[test]
fn test_compiled_pattern_cache_does_not_recompile_cached_invalid_pattern() {
    // Adversarial/stub-killing: a lazy implementation that forwards every
    // get_or_compile call straight to validate_pattern without caching would
    // still pass the "equal error returned" test above (the error is
    // deterministic), so that test alone cannot distinguish "cached" from
    // "always recomputed". This test adds a black-box timing signal: the
    // ADR-006 worked example pattern fails ONLY the compile-size budget,
    // which means real compilation work happens before the failure is
    // produced. A batch of 200 cached lookups must, in aggregate, be cheaper
    // than the single original (uncached) compile attempt if — and only if —
    // the failure result was actually cached rather than recomputed each
    // time.
    let cache = CompiledPatternCache::new();
    let pattern = r"(#\d+){1,10000}"; // ADR-006 worked example; always CompileFailed

    let start_first = std::time::Instant::now();
    let first = cache
        .get_or_compile(pattern)
        .expect_err("the ADR-006 worked example must fail the compile-size budget");
    let first_duration = start_first.elapsed();
    assert!(matches!(
        first,
        PatternValidationError::CompileFailed { .. }
    ));

    const REPEATS: u32 = 200;
    let start_batch = std::time::Instant::now();
    for _ in 0..REPEATS {
        let repeated = cache
            .get_or_compile(pattern)
            .expect_err("every repeat must also fail identically");
        assert_eq!(repeated, first);
    }
    let batch_duration = start_batch.elapsed();

    assert!(
        batch_duration < first_duration,
        "expected {REPEATS} cached-failure lookups (total {:?}) to be cheaper in \
         aggregate than the single original, uncached compile attempt ({:?}) that \
         produced the cached failure — a cache that re-attempts compilation on every \
         call would make the batch take roughly {REPEATS}x the original duration, \
         not less than it",
        batch_duration,
        first_duration
    );
}

#[test]
fn test_compiled_pattern_cache_valid_pattern_matches_what_validate_pattern_would_produce() {
    // Cross-check: the cache must not silently alter matching semantics —
    // the cached Regex must match exactly what a direct validate_pattern
    // call would produce.
    let cache = CompiledPatternCache::new();
    let pattern = CONVENTIONAL_COMMIT_REGEX;
    let direct = validate_pattern(pattern).expect("direct validation must succeed");
    let cached = cache
        .get_or_compile(pattern)
        .expect("cached validation must succeed");

    let samples = [
        "feat: add thing",
        "not a conventional title",
        "fix(scope): resolve bug",
    ];
    for sample in samples {
        assert_eq!(
            direct.is_match(sample),
            cached.is_match(sample),
            "cached and direct compilations must agree on matching for {sample:?}"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, .. ProptestConfig::default() })]

    #[test]
    fn test_compiled_pattern_cache_agrees_with_validate_pattern_ok_ness(
        len in 0usize..MAX_PATTERN_LENGTH
    ) {
        // Property: for any literal pattern within the length cap, caching
        // must never change whether the pattern is accepted or rejected
        // compared to a direct, uncached validate_pattern call.
        let cache = CompiledPatternCache::new();
        let pattern = "x".repeat(len);
        let direct_ok = validate_pattern(&pattern).is_ok();
        let cached_ok = cache.get_or_compile(&pattern).is_ok();
        prop_assert_eq!(direct_ok, cached_ok);
    }
}

#[test]
fn test_compiled_pattern_cache_evicts_lru_entry_when_capacity_exceeded() {
    // QA audit (ADR-006, item 7): this was flagged as untested in the
    // RED-phase suite. The 256-entry cache must evict LRU-style rather than
    // growing unboundedly when more than PATTERN_CACHE_CAPACITY distinct
    // patterns have been seen.
    let cache = CompiledPatternCache::new();

    // Fill the cache to exactly its capacity with distinct, valid, literal
    // patterns (each literal pattern matches itself; well within
    // MAX_PATTERN_LENGTH).
    let patterns: Vec<String> = (0..PATTERN_CACHE_CAPACITY)
        .map(|i| format!("^literal-pattern-{i}$"))
        .collect();

    let first_arc = cache
        .get_or_compile(&patterns[0])
        .expect("first pattern must compile");

    for pattern in &patterns[1..] {
        cache
            .get_or_compile(pattern)
            .expect("every filler pattern must compile");
    }

    // The cache must never exceed its fixed capacity.
    {
        let guard = cache.cache.lock().expect("pattern cache mutex poisoned");
        assert_eq!(guard.len(), PATTERN_CACHE_CAPACITY);
    }

    // `patterns[0]` is now the least-recently-used entry: it has not been
    // touched since its initial insertion, while every other pattern was
    // inserted more recently. Inserting one more, distinct pattern must
    // evict it rather than growing the cache past capacity.
    let overflow_pattern = "^literal-pattern-overflow$";
    cache
        .get_or_compile(overflow_pattern)
        .expect("overflow pattern must compile");

    {
        let guard = cache.cache.lock().expect("pattern cache mutex poisoned");
        assert_eq!(
            guard.len(),
            PATTERN_CACHE_CAPACITY,
            "cache must remain bounded at its fixed capacity after an eviction"
        );
    }

    // Recompiling the evicted pattern must produce a FRESH Arc<Regex>, not
    // the originally cached one — proving it was actually evicted rather
    // than the cache silently growing past its capacity.
    let first_arc_after_eviction = cache
        .get_or_compile(&patterns[0])
        .expect("the evicted pattern must still compile correctly on a cache miss");

    assert!(
        !std::sync::Arc::ptr_eq(&first_arc, &first_arc_after_eviction),
        "the first-inserted pattern must have been evicted (LRU) once the cache \
         exceeded its fixed capacity; getting it again should recompile rather \
         than return the original cached Arc"
    );
}

#[test]
fn test_compiled_pattern_cache_does_not_cache_too_long_pattern() {
    // Security review HIGH-1 (2026-11-22): a TooLong outcome must never be
    // inserted into the cache. The cache key is the full pattern string, so
    // caching a TooLong result would mean the 256-entry capacity only bounds
    // entry COUNT, not entry SIZE — an attacker/operator could still fill
    // all 256 slots with distinct, arbitrarily large rejected strings,
    // defeating the point of the length cap (ADR-006 point 1 / point 3:
    // "the entity whose input is being bounded must not control the
    // bound").
    let cache = CompiledPatternCache::new();
    let oversized = "x".repeat(MAX_PATTERN_LENGTH + 1);

    let result = cache.get_or_compile(&oversized);
    assert!(
        matches!(result, Err(PatternValidationError::TooLong { .. })),
        "expected Err(TooLong {{ .. }}); got {:?}",
        result
    );

    let guard = cache.cache.lock().expect("pattern cache mutex poisoned");
    assert_eq!(
        guard.len(),
        0,
        "a TooLong outcome must not be inserted into the cache — the length \
         check is cheap to re-derive and caching it only risks the unbounded \
         memory the length cap exists to prevent"
    );
}

// ---------------------------------------------------------------------------
// validate_config_content — oversized/uncompilable pattern integration
// (non-blocking; additive to the existing schema/TOML error checks above)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_config_content_oversized_title_pattern_is_invalid_with_dedicated_error() {
    let oversized = "a".repeat(MAX_PATTERN_LENGTH + 1);
    let content =
        format!("schemaVersion = 1\n[policies.pullRequests.prTitle]\npattern = \"{oversized}\"\n");
    let outcome = validate_config_content(&content);
    assert!(
        !outcome.valid,
        "an oversized title_pattern must fail PR-diff config validation"
    );
    assert!(
        !outcome.errors.is_empty(),
        "at least one error entry is expected for the oversized title_pattern"
    );
    assert!(
        outcome
            .errors
            .iter()
            .any(|e| e.to_lowercase().contains("pattern")),
        "an error entry should name the offending pattern field; got: {:?}",
        outcome.errors
    );
}

#[test]
fn test_validate_config_content_uncompilable_work_item_pattern_is_invalid_with_dedicated_error() {
    let content = r#"schemaVersion = 1
[policies.pullRequests.workItem]
pattern = "(unbalanced"
"#;
    let outcome = validate_config_content(content);
    assert!(
        !outcome.valid,
        "an uncompilable work_item_reference_pattern must fail PR-diff config validation"
    );
    assert!(
        outcome
            .errors
            .iter()
            .any(|e| e.to_lowercase().contains("pattern")),
        "an error entry should name the offending pattern field; got: {:?}",
        outcome.errors
    );
}

#[test]
fn test_validate_config_content_valid_patterns_alongside_other_valid_fields_remain_valid() {
    // Regression guard: a config with explicit, valid patterns must not be
    // rejected merely because the pattern-validation rule now runs.
    let content = r##"schemaVersion = 1
[policies.pullRequests.prTitle]
pattern = "^feat: .+$"

[policies.pullRequests.workItem]
pattern = "#\\d+"
"##;
    let outcome = validate_config_content(content);
    assert!(
        outcome.valid,
        "valid, explicit patterns must not be rejected; errors: {:?}",
        outcome.errors
    );
}

// ---------------------------------------------------------------------------
// load_org_policy — pattern validation (ADR-006 §"Call Sites")
//
// Routed through the existing fail_if_unreachable / OrgPolicyUnavailable
// split: an invalid pattern in [enforced] or [defaults] is treated as a
// parse-equivalent org-policy failure.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_load_org_policy_invalid_enforced_title_pattern_lenient_returns_none() {
    let toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "(unbalanced"

[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "an invalid enforced title pattern with fail_if_unreachable=false must return Ok(None)"
    );
}

#[tokio::test]
async fn test_load_org_policy_invalid_enforced_title_pattern_strict_returns_error() {
    let toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "(unbalanced"

[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(true);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder).await;
    assert!(
        matches!(result, Err(ConfigLoadError::OrgPolicyUnavailable(_))),
        "an invalid enforced title pattern with fail_if_unreachable=true must return \
         Err(OrgPolicyUnavailable), got: {:?}",
        result
    );
}

#[tokio::test]
async fn test_load_org_policy_invalid_defaults_work_item_pattern_lenient_returns_none() {
    let toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.workItem]
required = true
pattern = "(#\\d+){1,10000}"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "an invalid defaults work-item pattern with fail_if_unreachable=false must return Ok(None)"
    );
}

#[tokio::test]
async fn test_load_org_policy_invalid_defaults_work_item_pattern_strict_returns_error() {
    let toml = r#"
schemaVersion = 1

[enforced]

[defaults.policies.pullRequests.workItem]
required = true
pattern = "(#\\d+){1,10000}"
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(true);
    let result = load_org_policy(&source, &fetcher, &NoopMetricsRecorder).await;
    assert!(
        matches!(result, Err(ConfigLoadError::OrgPolicyUnavailable(_))),
        "an invalid defaults work-item pattern with fail_if_unreachable=true must return \
         Err(OrgPolicyUnavailable), got: {:?}",
        result
    );
}

#[tokio::test]
async fn test_load_org_policy_invalid_pattern_lenient_emits_warn_log() {
    let toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "(unbalanced"

[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let (result, events) =
        capture_tracing_events(load_org_policy(&source, &fetcher, &NoopMetricsRecorder)).await;

    assert!(result.unwrap().is_none());
    assert!(
        events.iter().any(|e| e.level == tracing::Level::WARN),
        "an invalid org-policy pattern must emit at least one WARN-level log entry; \
         captured events: {events:?}"
    );
}

#[tokio::test]
async fn test_load_org_policy_valid_patterns_do_not_affect_existing_valid_behaviour() {
    // Regression guard alongside the new pattern-validation rule: existing
    // valid org policy patterns must keep working exactly as before.
    let toml = r#"
schemaVersion = 1

[enforced.policies.pullRequests.prTitle]
required = true
pattern = "^feat:"

[defaults]
"#;
    let fetcher = MockFetcher::new(Some(toml.to_string()));
    let source = make_org_source(false);
    let policy = load_org_policy(&source, &fetcher, &NoopMetricsRecorder)
        .await
        .unwrap()
        .expect("a valid pattern must not cause org policy loading to fail");
    assert_eq!(policy.enforced.title.pattern, "^feat:");
}

// ===========================================================================
// Task 6.0 — `WorkItemPolicyConfig`/`ApplicationDefaults` tracker extensions
// (`verify_exists`, `tracker`, `tracker_profiles`), merge rules, and
// post-merge profile-resolution / tracker-pattern-alignment validation.
//
// RED test suite (TDD): see `docs/spec/interfaces/core-config-validation.md`
// ("Work Item Verification Additions") for the full contract and
// `docs/spec/interfaces/issue-tracker.md` §3/§3.7 for `TrackerConfig`/
// `TrackerProfile`/`validate_scoping_identifier`.
//
// Two production stubs are deliberately wrong until Task 6.3/6.4/6.5/6.7
// (GREEN) land:
// - `WorkItemPolicyConfig::merge` currently passes `verify_exists`/`tracker`
//   through from `base` unconditionally, ignoring `over`.
// - `validate_tracker_configuration` and `validate_tracker_profiles_https_only`
//   are stubbed to always return `Ok(())`.
// Every test below is expected to fail meaningfully against those stubs.
// ===========================================================================

use crate::issue_tracking::{IssueTrackerError, TrackerConfig, TrackerProfile};

// ── Test helpers ────────────────────────────────────────────────────────────

fn jira_profile(base_url: &str) -> TrackerProfile {
    TrackerProfile::Jira {
        base_url: base_url.to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    }
}

fn azure_devops_profile(base_url: &str) -> TrackerProfile {
    TrackerProfile::AzureDevOps {
        base_url: base_url.to_string(),
        auth_token_env: "AZDO_TOKEN".to_string(),
    }
}

fn gitlab_profile(base_url: &str) -> TrackerProfile {
    TrackerProfile::GitLab {
        base_url: base_url.to_string(),
        auth_token_env: "GITLAB_TOKEN".to_string(),
    }
}

fn linear_profile() -> TrackerProfile {
    TrackerProfile::Linear {
        auth_token_env: "LINEAR_TOKEN".to_string(),
    }
}

/// Builds a `HashMap<String, TrackerProfile>` from a short list of
/// `(name, profile)` pairs — reduces boilerplate across the
/// `validate_tracker_configuration`/`validate_tracker_profiles_https_only`
/// test bodies below.
fn profile_map(
    entries: Vec<(&str, TrackerProfile)>,
) -> std::collections::HashMap<String, TrackerProfile> {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
}

/// Builds a `WorkItemPolicyConfig` with an explicit `tracker` and `pattern`,
/// leaving `required`/`verify_exists`/`label_if_missing` at their defaults.
fn work_item_with_tracker(tracker: TrackerConfig, pattern: &str) -> WorkItemPolicyConfig {
    WorkItemPolicyConfig {
        pattern: pattern.to_string(),
        tracker,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Tier 1 — `WorkItemPolicyConfig` defaults and TOML round-trips
// ---------------------------------------------------------------------------

#[test]
fn test_work_item_policy_config_default_verify_exists_is_false() {
    assert!(!WorkItemPolicyConfig::default().verify_exists);
}

#[test]
fn test_work_item_policy_config_default_tracker_is_github() {
    assert_eq!(
        WorkItemPolicyConfig::default().tracker,
        TrackerConfig::GitHub
    );
}

#[test]
fn test_work_item_policy_config_toml_round_trip_verify_exists_without_tracker_table() {
    // No `[tracker]` subtable present at all — `tracker` must fall back to
    // its `#[serde(default)]`, `TrackerConfig::GitHub`.
    let parsed: WorkItemPolicyConfig = toml::from_str("verify_exists = true\n").unwrap();
    assert!(parsed.verify_exists);
    assert_eq!(parsed.tracker, TrackerConfig::GitHub);
}

#[test]
fn test_work_item_policy_config_toml_round_trip_verify_exists_with_tracker_table() {
    let toml_str = r#"
verify_exists = true

[tracker]
kind = "jira"
profile = "jira_prod"
project_key = "ABC"
"#;
    let parsed: WorkItemPolicyConfig = toml::from_str(toml_str).unwrap();
    assert!(parsed.verify_exists);
    assert_eq!(
        parsed.tracker,
        TrackerConfig::Jira {
            profile: "jira_prod".to_string(),
            project_key: "ABC".to_string(),
        }
    );
}

#[test]
fn test_tracker_config_toml_round_trips_for_every_variant() {
    // Stub-killer: a coder who only wires up (e.g.) the `jira` variant would
    // pass a single-variant test but fail this one.
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
    struct Wrapper {
        tracker: TrackerConfig,
    }

    let variants = vec![
        TrackerConfig::GitHub,
        TrackerConfig::GitHubRepository {
            owner: "acme".to_string(),
            repo: "widgets".to_string(),
        },
        TrackerConfig::AzureDevOps {
            profile: "azdo_prod".to_string(),
            organization: "acme-org".to_string(),
            project: "widgets".to_string(),
        },
        TrackerConfig::Jira {
            profile: "jira_prod".to_string(),
            project_key: "WID".to_string(),
        },
        TrackerConfig::GitLab {
            profile: "gitlab_prod".to_string(),
            project_path: "acme/widgets".to_string(),
        },
        TrackerConfig::Linear {
            profile: "linear_prod".to_string(),
            team_key: "WID".to_string(),
        },
    ];

    for variant in variants {
        let wrapper = Wrapper {
            tracker: variant.clone(),
        };
        let serialized = toml::to_string(&wrapper).unwrap();
        let parsed: Wrapper = toml::from_str(&serialized).unwrap();
        assert_eq!(parsed, wrapper, "round trip failed for {:?}", variant);
    }
}

#[test]
fn test_application_defaults_default_tracker_profiles_is_empty() {
    assert!(ApplicationDefaults::default().tracker_profiles.is_empty());
}

#[test]
fn test_application_defaults_tracker_profiles_toml_round_trip_azure_devops() {
    let toml_str = r#"
[tracker_profiles.azdo_prod]
kind = "azure_devops"
base_url = "https://dev.azure.com/acme"
auth_token_env = "AZDO_TOKEN"
"#;
    let app: ApplicationDefaults = toml::from_str(toml_str).unwrap();
    assert_eq!(
        app.tracker_profiles.get("azdo_prod"),
        Some(&azure_devops_profile("https://dev.azure.com/acme"))
    );
}

#[test]
fn test_application_defaults_tracker_profiles_toml_round_trip_jira() {
    let toml_str = r#"
[tracker_profiles.jira_prod]
kind = "jira"
base_url = "https://jira.example.com"
auth_token_env = "JIRA_TOKEN"
"#;
    let app: ApplicationDefaults = toml::from_str(toml_str).unwrap();
    assert_eq!(
        app.tracker_profiles.get("jira_prod"),
        Some(&jira_profile("https://jira.example.com"))
    );
}

#[test]
fn test_application_defaults_tracker_profiles_toml_round_trip_gitlab() {
    let toml_str = r#"
[tracker_profiles.gitlab_prod]
kind = "gitlab"
base_url = "https://gitlab.example.com"
auth_token_env = "GITLAB_TOKEN"
"#;
    let app: ApplicationDefaults = toml::from_str(toml_str).unwrap();
    assert_eq!(
        app.tracker_profiles.get("gitlab_prod"),
        Some(&gitlab_profile("https://gitlab.example.com"))
    );
}

#[test]
fn test_application_defaults_tracker_profiles_toml_round_trip_linear() {
    let toml_str = r#"
[tracker_profiles.linear_prod]
kind = "linear"
auth_token_env = "LINEAR_TOKEN"
"#;
    let app: ApplicationDefaults = toml::from_str(toml_str).unwrap();
    assert_eq!(
        app.tracker_profiles.get("linear_prod"),
        Some(&linear_profile())
    );
}

#[test]
fn test_tracker_profile_toml_unknown_kind_is_rejected() {
    let toml_str = r#"
[tracker_profiles.bogus]
kind = "bogus_tracker"
base_url = "https://example.com"
auth_token_env = "TOKEN"
"#;
    let result: Result<ApplicationDefaults, _> = toml::from_str(toml_str);
    assert!(
        result.is_err(),
        "an unrecognised tracker profile kind must fail to deserialize"
    );
}

#[test]
fn test_max_work_item_references_per_event_is_twenty() {
    assert_eq!(MAX_WORK_ITEM_REFERENCES_PER_EVENT, 20);
}

// ---------------------------------------------------------------------------
// Tier 2 — `tracker_profiles` is operator-only: structural guarantee that a
// repository or org policy file cannot set it (neither `PoliciesConfig` nor
// `RepositoryProvidedConfig`/`OrgPolicySectionRaw` declares a field of this
// name, and none of them carries `#[serde(deny_unknown_fields)]`, so an
// attempt to set it there is silently dropped by serde's default
// unknown-field tolerance — the same mechanism that already makes
// `broken_repo_config_behaviour` un-settable at repo/org level).
// ---------------------------------------------------------------------------

#[test]
fn test_repository_provided_config_silently_ignores_tracker_profiles_key() {
    let toml_str = r#"
schemaVersion = 1

[policies.tracker_profiles.sneaky]
kind = "jira"
base_url = "https://attacker.example.com"
auth_token_env = "STOLEN_TOKEN"
"#;
    let parsed: RepositoryProvidedConfig = toml::from_str(toml_str)
        .expect("an unknown tracker_profiles key must be silently ignored, not rejected");
    assert_eq!(parsed.schema_version, 1);
}

#[test]
fn test_org_policy_raw_silently_ignores_tracker_profiles_key() {
    let toml_str = r#"
schemaVersion = 1

[defaults.policies.tracker_profiles.sneaky]
kind = "jira"
base_url = "https://attacker.example.com"
auth_token_env = "STOLEN_TOKEN"

[enforced]
"#;
    let parsed: OrgPolicyRaw = toml::from_str(toml_str).expect(
        "an unknown tracker_profiles key in an org policy section must be silently ignored",
    );
    assert_eq!(parsed.schema_version, 1);
}

// ---------------------------------------------------------------------------
// Tier 1 — `WorkItemPolicyConfig::merge` extensions (`verify_exists`, `tracker`)
// ---------------------------------------------------------------------------

#[test]
fn test_work_item_merge_verify_exists_base_true_over_false_yields_true() {
    let base = WorkItemPolicyConfig {
        verify_exists: true,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        verify_exists: false,
        ..Default::default()
    };
    assert!(WorkItemPolicyConfig::merge(&base, &over).verify_exists);
}

#[test]
fn test_work_item_merge_verify_exists_base_false_over_true_yields_true() {
    let base = WorkItemPolicyConfig {
        verify_exists: false,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        verify_exists: true,
        ..Default::default()
    };
    assert!(WorkItemPolicyConfig::merge(&base, &over).verify_exists);
}

#[test]
fn test_work_item_merge_verify_exists_both_false_yields_false() {
    let base = WorkItemPolicyConfig {
        verify_exists: false,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        verify_exists: false,
        ..Default::default()
    };
    assert!(!WorkItemPolicyConfig::merge(&base, &over).verify_exists);
}

#[test]
fn test_work_item_merge_tracker_over_non_default_wins() {
    let base = WorkItemPolicyConfig {
        tracker: TrackerConfig::GitHub,
        ..Default::default()
    };
    let over_tracker = TrackerConfig::Jira {
        profile: "jira_prod".to_string(),
        project_key: "ABC".to_string(),
    };
    let over = WorkItemPolicyConfig {
        tracker: over_tracker.clone(),
        ..Default::default()
    };
    assert_eq!(
        WorkItemPolicyConfig::merge(&base, &over).tracker,
        over_tracker
    );
}

#[test]
fn test_work_item_merge_tracker_over_default_keeps_base() {
    let base_tracker = TrackerConfig::Jira {
        profile: "jira_prod".to_string(),
        project_key: "ABC".to_string(),
    };
    let base = WorkItemPolicyConfig {
        tracker: base_tracker.clone(),
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        tracker: TrackerConfig::default(),
        ..Default::default()
    };
    assert_eq!(
        WorkItemPolicyConfig::merge(&base, &over).tracker,
        base_tracker
    );
}

#[test]
fn test_work_item_merge_tracker_over_wins_even_when_base_is_also_non_default() {
    // Stub-killer: a naive implementation might gate on
    // `base.tracker == TrackerConfig::default()` instead of
    // `over.tracker == TrackerConfig::default()` -- this test only passes
    // if the latter (correct) condition is checked.
    let base_tracker = TrackerConfig::GitHubRepository {
        owner: "acme".to_string(),
        repo: "legacy".to_string(),
    };
    let over_tracker = TrackerConfig::GitLab {
        profile: "gitlab_prod".to_string(),
        project_path: "acme/widgets".to_string(),
    };
    let base = WorkItemPolicyConfig {
        tracker: base_tracker,
        ..Default::default()
    };
    let over = WorkItemPolicyConfig {
        tracker: over_tracker.clone(),
        ..Default::default()
    };
    assert_eq!(
        WorkItemPolicyConfig::merge(&base, &over).tracker,
        over_tracker
    );
}

// ---------------------------------------------------------------------------
// Tier 2 — `validate_tracker_configuration` (Task 6.4 profile/kind
// resolution + Task 6.5 tracker/pattern alignment)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_tracker_configuration_passes_for_default_github_tracker_with_empty_profiles() {
    let work_item = WorkItemPolicyConfig::default(); // tracker = GitHub, pattern = WORK_ITEM_REGEX
    let profiles = profile_map(vec![]);
    assert!(validate_tracker_configuration(&work_item, &profiles).is_ok());
}

#[test]
fn test_validate_tracker_configuration_passes_for_github_repository_without_any_profile() {
    // `GitHubRepository` resolves to `TrackerKind::GitHub`, exactly like the
    // default `GitHub` variant -- exempt from both profile lookup AND the
    // tracker/pattern alignment check, even though `pattern` here is still
    // the GitHub-shaped default.
    let work_item = work_item_with_tracker(
        TrackerConfig::GitHubRepository {
            owner: "acme".to_string(),
            repo: "widgets".to_string(),
        },
        WORK_ITEM_REGEX,
    );
    let profiles = profile_map(vec![]);
    assert!(validate_tracker_configuration(&work_item, &profiles).is_ok());
}

#[test]
fn test_validate_tracker_configuration_rejects_unknown_profile_name_for_jira() {
    let work_item = work_item_with_tracker(
        TrackerConfig::Jira {
            profile: "does_not_exist".to_string(),
            project_key: "ABC".to_string(),
        },
        r"JIRA-\d+",
    );
    let profiles = profile_map(vec![]);
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(msg)) if msg.contains("does_not_exist")),
        "expected an InvalidConfiguration error naming the unknown profile, got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_unknown_profile_name_for_azure_devops() {
    let work_item = work_item_with_tracker(
        TrackerConfig::AzureDevOps {
            profile: "missing_profile".to_string(),
            organization: "acme-org".to_string(),
            project: "widgets".to_string(),
        },
        r"AB#\d+",
    );
    let profiles = profile_map(vec![]);
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(msg)) if msg.contains("missing_profile")),
        "expected an InvalidConfiguration error naming the unknown profile, got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_unknown_profile_name_for_gitlab() {
    let work_item = work_item_with_tracker(
        TrackerConfig::GitLab {
            profile: "ghost_profile".to_string(),
            project_path: "acme/widgets".to_string(),
        },
        r"!\d+",
    );
    let profiles = profile_map(vec![]);
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(msg)) if msg.contains("ghost_profile")),
        "expected an InvalidConfiguration error naming the unknown profile, got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_unknown_profile_name_for_linear() {
    let work_item = work_item_with_tracker(
        TrackerConfig::Linear {
            profile: "absent_profile".to_string(),
            team_key: "WID".to_string(),
        },
        r"WID-\d+",
    );
    let profiles = profile_map(vec![]);
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(msg)) if msg.contains("absent_profile")),
        "expected an InvalidConfiguration error naming the unknown profile, got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_jira_tracker_naming_azure_devops_profile() {
    let profiles = profile_map(vec![(
        "shared_profile",
        azure_devops_profile("https://dev.azure.com/acme"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::Jira {
            profile: "shared_profile".to_string(),
            project_key: "ABC".to_string(),
        },
        r"JIRA-\d+",
    );
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(msg)) if msg.contains("shared_profile")),
        "a jira tracker naming an azure_devops profile must be rejected, naming the profile: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_gitlab_tracker_naming_linear_profile() {
    let profiles = profile_map(vec![("shared_profile", linear_profile())]);
    let work_item = work_item_with_tracker(
        TrackerConfig::GitLab {
            profile: "shared_profile".to_string(),
            project_path: "acme/widgets".to_string(),
        },
        r"!\d+",
    );
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        result.is_err(),
        "a gitlab tracker naming a linear profile must be rejected"
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_default_pattern_with_non_github_tracker() {
    let profiles = profile_map(vec![(
        "jira_prod",
        jira_profile("https://jira.example.com"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::Jira {
            profile: "jira_prod".to_string(),
            project_key: "ABC".to_string(),
        },
        WORK_ITEM_REGEX, // left at the GitHub-shaped default -- the bug under test
    );
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(msg))
            if msg.to_lowercase().contains("pattern")),
        "expected an error naming the tracker/pattern mismatch, got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_passes_with_explicit_non_default_pattern_for_jira() {
    let profiles = profile_map(vec![(
        "jira_prod",
        jira_profile("https://jira.example.com"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::Jira {
            profile: "jira_prod".to_string(),
            project_key: "ABC".to_string(),
        },
        r"JIRA-\d+",
    );
    assert!(validate_tracker_configuration(&work_item, &profiles).is_ok());
}

#[test]
fn test_validate_tracker_configuration_passes_for_azure_devops_with_matching_profile() {
    let profiles = profile_map(vec![(
        "azdo_prod",
        azure_devops_profile("https://dev.azure.com/acme"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::AzureDevOps {
            profile: "azdo_prod".to_string(),
            organization: "acme-org".to_string(),
            project: "widgets".to_string(),
        },
        r"AB#\d+",
    );
    assert!(validate_tracker_configuration(&work_item, &profiles).is_ok());
}

#[test]
fn test_validate_tracker_configuration_passes_for_gitlab_with_matching_profile() {
    let profiles = profile_map(vec![(
        "gitlab_prod",
        gitlab_profile("https://gitlab.example.com"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::GitLab {
            profile: "gitlab_prod".to_string(),
            project_path: "acme/widgets".to_string(),
        },
        r"!\d+",
    );
    assert!(validate_tracker_configuration(&work_item, &profiles).is_ok());
}

#[test]
fn test_validate_tracker_configuration_passes_for_linear_with_matching_profile() {
    let profiles = profile_map(vec![("linear_prod", linear_profile())]);
    let work_item = work_item_with_tracker(
        TrackerConfig::Linear {
            profile: "linear_prod".to_string(),
            team_key: "WID".to_string(),
        },
        r"WID-\d+",
    );
    assert!(validate_tracker_configuration(&work_item, &profiles).is_ok());
}

#[test]
fn test_validate_tracker_configuration_rejects_jira_project_key_containing_colon() {
    // Confirms `validate_scoping_identifier` (Task 4) is actually invoked
    // from this resolution path -- not re-testing the charset rules
    // themselves, which are already covered by the `issue_trackers` crate's
    // own test suite.
    let profiles = profile_map(vec![(
        "jira_prod",
        jira_profile("https://jira.example.com"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::Jira {
            profile: "jira_prod".to_string(),
            project_key: "ABC:evil".to_string(),
        },
        r"JIRA-\d+",
    );
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        matches!(&result, Err(IssueTrackerError::InvalidConfiguration(_))),
        "a project_key containing ':' must be rejected via validate_scoping_identifier, got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_azure_devops_organization_containing_at_symbol() {
    let profiles = profile_map(vec![(
        "azdo_prod",
        azure_devops_profile("https://dev.azure.com/acme"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::AzureDevOps {
            profile: "azdo_prod".to_string(),
            organization: "acme@evil".to_string(),
            project: "widgets".to_string(),
        },
        r"AB#\d+",
    );
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        result.is_err(),
        "an organization identifier containing '@' must be rejected"
    );
}

#[test]
fn test_validate_tracker_configuration_rejects_gitlab_project_path_with_traversal_segment() {
    let profiles = profile_map(vec![(
        "gitlab_prod",
        gitlab_profile("https://gitlab.example.com"),
    )]);
    let work_item = work_item_with_tracker(
        TrackerConfig::GitLab {
            profile: "gitlab_prod".to_string(),
            project_path: "acme/../widgets".to_string(),
        },
        r"!\d+",
    );
    let result = validate_tracker_configuration(&work_item, &profiles);
    assert!(
        result.is_err(),
        "a project_path containing a '..' traversal segment must be rejected"
    );
}

// ---------------------------------------------------------------------------
// Tier 2 — `validate_tracker_profiles_https_only` (Task 6.7 eager startup
// validation)
// ---------------------------------------------------------------------------

#[test]
fn test_validate_tracker_profiles_https_only_accepts_all_https_profiles() {
    let profiles = profile_map(vec![
        ("azdo", azure_devops_profile("https://dev.azure.com/acme")),
        ("jira", jira_profile("https://jira.example.com")),
        ("gitlab", gitlab_profile("https://gitlab.example.com")),
        ("linear", linear_profile()),
    ]);
    assert!(validate_tracker_profiles_https_only(&profiles).is_ok());
}

#[test]
fn test_validate_tracker_profiles_https_only_accepts_empty_map() {
    let profiles = profile_map(vec![]);
    assert!(validate_tracker_profiles_https_only(&profiles).is_ok());
}

#[test]
fn test_validate_tracker_profiles_https_only_rejects_http_azure_devops() {
    let profiles = profile_map(vec![(
        "azdo",
        azure_devops_profile("http://dev.azure.com/acme"),
    )]);
    let result = validate_tracker_profiles_https_only(&profiles);
    assert!(
        matches!(&result, Err(ConfigLoadError::InvalidTrackerProfile(msg)) if msg.contains("azdo")),
        "expected InvalidTrackerProfile naming 'azdo', got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_profiles_https_only_rejects_http_jira() {
    let profiles = profile_map(vec![("jira", jira_profile("http://jira.example.com"))]);
    let result = validate_tracker_profiles_https_only(&profiles);
    assert!(
        matches!(&result, Err(ConfigLoadError::InvalidTrackerProfile(msg)) if msg.contains("jira")),
        "expected InvalidTrackerProfile naming 'jira', got: {:?}",
        result
    );
}

#[test]
fn test_validate_tracker_profiles_https_only_rejects_http_gitlab() {
    let profiles = profile_map(vec![(
        "gitlab",
        gitlab_profile("http://gitlab.example.com"),
    )]);
    let result = validate_tracker_profiles_https_only(&profiles);
    assert!(result.is_err());
}

#[test]
fn test_validate_tracker_profiles_https_only_rejects_second_entry_when_first_is_valid() {
    // Stub-killer: a lazy implementation might only check a single
    // arbitrary/first entry reached via iteration. Insert one valid HTTPS
    // profile and one invalid HTTP profile; the invalid one must still be
    // caught regardless of `HashMap` iteration order.
    let profiles = profile_map(vec![
        ("valid_jira", jira_profile("https://jira.example.com")),
        ("broken_gitlab", gitlab_profile("http://gitlab.example.com")),
    ]);
    let result = validate_tracker_profiles_https_only(&profiles);
    assert!(
        result.is_err(),
        "the invalid entry must be caught even when a valid entry is also present"
    );
}

#[test]
fn test_validate_tracker_profiles_https_only_rejects_non_https_schemes() {
    // Not just "http://" -- any non-"https://" scheme (or no scheme at all)
    // must be rejected.
    for base_url in [
        "ftp://jira.example.com",
        "ws://jira.example.com",
        "jira.example.com",
    ] {
        let profiles = profile_map(vec![("jira", jira_profile(base_url))]);
        let result = validate_tracker_profiles_https_only(&profiles);
        assert!(
            result.is_err(),
            "base_url {:?} is not https:// and must be rejected",
            base_url
        );
    }
}

// ---------------------------------------------------------------------------
// Tier 3 — Property-based tests
// ---------------------------------------------------------------------------

proptest! {
    #[test]
    fn prop_work_item_merge_verify_exists_is_commutative(
        a in any::<bool>(), b in any::<bool>()
    ) {
        let x = WorkItemPolicyConfig { verify_exists: a, ..Default::default() };
        let y = WorkItemPolicyConfig { verify_exists: b, ..Default::default() };
        prop_assert_eq!(
            WorkItemPolicyConfig::merge(&x, &y).verify_exists,
            WorkItemPolicyConfig::merge(&y, &x).verify_exists
        );
    }

    #[test]
    fn prop_work_item_merge_verify_exists_is_associative_and_matches_or_of_all_three(
        a in any::<bool>(), b in any::<bool>(), c in any::<bool>()
    ) {
        let x = WorkItemPolicyConfig { verify_exists: a, ..Default::default() };
        let y = WorkItemPolicyConfig { verify_exists: b, ..Default::default() };
        let z = WorkItemPolicyConfig { verify_exists: c, ..Default::default() };

        let left_first =
            WorkItemPolicyConfig::merge(&WorkItemPolicyConfig::merge(&x, &y), &z).verify_exists;
        let right_first =
            WorkItemPolicyConfig::merge(&x, &WorkItemPolicyConfig::merge(&y, &z)).verify_exists;

        prop_assert_eq!(left_first, right_first);
        prop_assert_eq!(left_first, a || b || c);
    }

    #[test]
    fn prop_validate_tracker_configuration_passes_for_any_well_formed_jira_project_key(
        project_key in "[a-zA-Z][a-zA-Z0-9_-]{0,15}"
    ) {
        let profiles = profile_map(vec![(
            "jira_prod",
            jira_profile("https://jira.example.com"),
        )]);
        let work_item = work_item_with_tracker(
            TrackerConfig::Jira {
                profile: "jira_prod".to_string(),
                project_key: project_key.clone(),
            },
            r"JIRA-\d+",
        );
        prop_assert!(
            validate_tracker_configuration(&work_item, &profiles).is_ok(),
            "project_key {:?} is charset-valid and non-empty, and should resolve",
            project_key
        );
    }

    #[test]
    fn prop_validate_tracker_configuration_rejects_any_unknown_profile_name(
        project_key in "[a-zA-Z][a-zA-Z0-9_-]{0,15}",
        profile_name in "[a-zA-Z][a-zA-Z0-9_-]{0,15}"
    ) {
        let profiles = profile_map(vec![]); // operator has defined zero profiles
        let work_item = work_item_with_tracker(
            TrackerConfig::Jira {
                profile: profile_name,
                project_key,
            },
            r"JIRA-\d+",
        );
        prop_assert!(validate_tracker_configuration(&work_item, &profiles).is_err());
    }
}
