//! Unit tests for the validation checks module
//!
//! These tests verify the behavior of PR title and work item reference validation functions,
//! including bypass functionality and edge cases.

use merge_warden_developer_platforms::models::{PullRequest, User};
use proptest::prelude::*;

use crate::{
    checks::{
        check_pr_title, check_work_item_reference, diagnose_pr_title, extract_any_issue_reference,
        extract_closing_issue_reference, extract_work_item_references, parse_cross_project_shape,
        IssueReference, TitleDiagnosis, TitleIssue, TitleValidationResult, WorkItemOutcome,
    },
    config::{
        BypassRule, CurrentPullRequestValidationConfiguration, CONVENTIONAL_COMMIT_REGEX,
        WORK_ITEM_REGEX,
    },
    issue_tracking::{
        CrossProjectHint, IssueTrackerError, IssueTrackerProvider, TrackerConfig, TrackerKind,
        TrackerProfile, WorkItemReference, WorkItemResolution, WorkItemState,
    },
    validation_result::{BypassInfo, BypassRuleType, ValidationResult},
};

// Helper functions for creating test data

fn create_user(id: u64, login: &str) -> User {
    User {
        id,
        login: login.to_string(),
    }
}

fn create_pull_request(
    number: u64,
    title: &str,
    body: Option<&str>,
    author: Option<User>,
) -> PullRequest {
    PullRequest {
        number,
        title: title.to_string(),
        draft: false,
        body: body.map(|b| b.to_string()),
        author,
        milestone_number: None,
        head_sha: String::new(),
    }
}

fn create_bypass_rule_disabled() -> BypassRule {
    BypassRule::new(false, Vec::<String>::new())
}

fn create_bypass_rule_enabled_for_users(users: Vec<&str>) -> BypassRule {
    BypassRule::new(true, users.into_iter().map(|u| u.to_string()).collect())
}

fn create_default_config() -> CurrentPullRequestValidationConfiguration {
    CurrentPullRequestValidationConfiguration {
        enforce_title_convention: true,
        title_pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        invalid_title_label: Some("invalid-title".to_string()),
        enforce_work_item_references: true,
        work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
        missing_work_item_label: Some("missing-work-item".to_string()),
        pr_size_check: crate::config::PrSizeCheckConfig::default(),
        change_type_labels: None, // Use default behavior for tests
        bypass_rules: Default::default(),
        ..Default::default()
    }
}

fn create_config_with_invalid_title_regex() -> CurrentPullRequestValidationConfiguration {
    let mut config = create_default_config();
    config.title_pattern = r"[invalid regex(".to_string(); // Invalid regex
    config
}

fn create_config_with_invalid_work_item_regex() -> CurrentPullRequestValidationConfiguration {
    let mut config = create_default_config();
    config.work_item_reference_pattern = r"[invalid regex(".to_string(); // Invalid regex
    config
}

// Tests for check_pr_title function

#[test]
fn should_return_bypassed_when_author_can_bypass_title_validation_with_invalid_title() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(1, "invalid title format", None, Some(user.clone()));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    let bypass_info = result.bypass_info().unwrap();
    assert_eq!(bypass_info.rule_type, BypassRuleType::TitleConvention);
    assert_eq!(bypass_info.user, "bypass-user");
}

#[test]
fn should_return_bypassed_when_author_can_bypass_title_validation_with_valid_title() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(1, "feat: add new feature", None, Some(user.clone()));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    let bypass_info = result.bypass_info().unwrap();
    assert_eq!(bypass_info.rule_type, BypassRuleType::TitleConvention);
    assert_eq!(bypass_info.user, "bypass-user");
}

#[test]
fn should_return_invalid_when_author_cannot_bypass_title_validation_with_invalid_title() {
    let user = create_user(123, "regular-user");
    let pr = create_pull_request(1, "invalid title format", None, Some(user));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["different-user"]);
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_author_is_none_with_bypass_enabled() {
    let pr = create_pull_request(1, "invalid title format", None, None);
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["any-user"]);
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_bypass_is_disabled_with_invalid_title() {
    let user = create_user(123, "any-user");
    let pr = create_pull_request(1, "invalid title format", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_regex_compilation_fails() {
    let user = create_user(123, "any-user");
    let pr = create_pull_request(1, "feat: add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_invalid_title_regex();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_build_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "build: update dependency versions", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_chore_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "chore: update build scripts", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_ci_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "ci: add new pipeline step", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_docs_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "docs: update API documentation", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_feat_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add user authentication", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_feat_type_with_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat(auth): add GitHub OAuth integration",
        None,
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_feat_type_with_breaking_change() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat!: remove deprecated API endpoints",
        None,
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_feat_type_with_scope_and_breaking_change(
) {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat(api)!: change response format", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_fix_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "fix: resolve login bug", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_fix_type_with_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "fix(auth): handle expired tokens correctly",
        None,
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_perf_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "perf: optimize database queries", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_refactor_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "refactor: reorganize code structure", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_revert_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "revert: undo previous changes", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_style_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "style: fix code formatting", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_test_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "test: add missing unit tests", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_with_complex_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat(user-service): add profile management",
        None,
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_with_underscores_in_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "fix(api_client): handle connection timeout",
        None,
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_valid_when_title_matches_conventional_format_with_numbers_in_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat(v2api): implement new endpoints", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_has_incorrect_case() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "FEAT: add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_has_invalid_type() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feature: add new functionality", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_missing_colon() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_missing_space_after_colon() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat:add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_has_empty_description() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: ", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_has_uppercase_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat(AUTH): add authentication", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_has_spaces_in_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat(user auth): add authentication", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_when_title_is_completely_invalid() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "This is just a random title", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

// Tests for check_work_item_reference function

#[tokio::test]
async fn should_return_bypassed_when_author_can_bypass_work_item_validation_with_invalid_body() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("No work item reference"),
        Some(user.clone()),
    );
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    let bypass_info = result.bypass_info().unwrap();
    assert_eq!(bypass_info.rule_type, BypassRuleType::WorkItemReference);
    assert_eq!(bypass_info.user, "bypass-user");
}

#[tokio::test]
async fn should_return_bypassed_when_author_can_bypass_work_item_validation_with_no_body() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(1, "feat: add feature", None, Some(user.clone()));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    let bypass_info = result.bypass_info().unwrap();
    assert_eq!(bypass_info.rule_type, BypassRuleType::WorkItemReference);
    assert_eq!(bypass_info.user, "bypass-user");
}

#[tokio::test]
async fn should_return_bypassed_when_author_can_bypass_work_item_validation_with_valid_body() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This fixes #123"),
        Some(user.clone()),
    );
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    let bypass_info = result.bypass_info().unwrap();
    assert_eq!(bypass_info.rule_type, BypassRuleType::WorkItemReference);
    assert_eq!(bypass_info.user, "bypass-user");
}

#[tokio::test]
async fn should_return_invalid_when_author_cannot_bypass_work_item_validation_with_invalid_body() {
    let user = create_user(123, "regular-user");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("No work item reference"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["different-user"]);
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_author_is_none_with_work_item_bypass_enabled() {
    let pr = create_pull_request(1, "feat: add feature", Some("No work item reference"), None);
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["any-user"]);
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_is_none_with_bypass_disabled() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_work_item_bypass_is_disabled_with_invalid_body() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("No work item reference"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_work_item_regex_compilation_fails() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("This fixes #123"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_invalid_work_item_regex();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_fixes_with_hash_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This change fixes #123"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_fixes_with_hash_reference_case_insensitive() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This change FIXES #123"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_closes_with_hash_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("This closes #456"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_closes_with_hash_reference_case_insensitive() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("This Closes #456"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_resolves_with_hash_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This resolves #789"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_references_with_hash_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This references #101"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_relates_to_with_hash_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This relates to #202"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_fixes_with_gh_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This fixes GH-303"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_fixes_with_full_github_url() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This fixes https://github.com/owner/repo/issues/404"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_fixes_with_owner_repo_format() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This fixes owner/repo#505"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_multiple_work_item_references() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This fixes #123 and also relates to #456"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_work_item_reference_with_extra_whitespace() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This   fixes    #606"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_valid_when_body_contains_work_item_reference_with_newlines() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This is a great feature.\n\nFixes #707"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_has_no_work_item_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This is just a description"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_has_invalid_keyword() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This handles #808"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_has_keyword_without_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("This fixes something"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_has_malformed_reference() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("This fixes #abc"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_has_reference_without_keyword() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("See issue #909"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[tokio::test]
async fn should_return_invalid_when_body_is_empty_string() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some(""), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

// Tests for extract_closing_issue_reference

/// Assertion 1: simple hash reference with closing keyword.
#[test]
fn should_parse_same_repo_hash_reference() {
    let result = extract_closing_issue_reference("fixes #42");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 42 }));
}

/// Assertion 2: GH-prefixed reference with closing keyword.
#[test]
fn should_parse_same_repo_gh_prefix_reference() {
    let result = extract_closing_issue_reference("closes GH-100");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 100 }));
}

/// Assertion 3: keyword matching is case-insensitive.
#[test]
fn should_be_case_insensitive_for_closing_keyword() {
    let result = extract_closing_issue_reference("RESOLVES #7");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 7 }));
}

/// Assertion 3 variant: mixed-case keyword.
#[test]
fn should_be_case_insensitive_mixed_case_keyword() {
    let result = extract_closing_issue_reference("Fixes #3");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 3 }));
}

/// Assertion 4: cross-repo owner/repo#NNN format.
#[test]
fn should_parse_cross_repo_owner_repo_reference() {
    let result = extract_closing_issue_reference("closes owner/repo#55");
    assert_eq!(
        result,
        Some(IssueReference::CrossRepo {
            owner: "owner".to_string(),
            repo: "repo".to_string(),
            issue_number: 55,
        })
    );
}

/// Assertion 5: full GitHub URL cross-repo reference.
#[test]
fn should_parse_cross_repo_full_github_url_reference() {
    let result = extract_closing_issue_reference("closes https://github.com/owner/repo/issues/88");
    assert_eq!(
        result,
        Some(IssueReference::CrossRepo {
            owner: "owner".to_string(),
            repo: "repo".to_string(),
            issue_number: 88,
        })
    );
}

/// Assertion 6: informational 'references' keyword is excluded.
#[test]
fn should_return_none_for_references_keyword() {
    assert_eq!(extract_closing_issue_reference("references #42"), None);
}

/// Assertion 7: informational 'relates to' keyword is excluded.
#[test]
fn should_return_none_for_relates_to_keyword() {
    assert_eq!(extract_closing_issue_reference("relates to #42"), None);
}

/// Assertion 8: empty string returns None.
#[test]
fn should_return_none_for_empty_body() {
    assert_eq!(extract_closing_issue_reference(""), None);
}

/// Assertion 9: body with no issue references at all returns None.
#[test]
fn should_return_none_when_no_references_present() {
    assert_eq!(
        extract_closing_issue_reference("This PR adds a new feature"),
        None
    );
}

/// Assertion 10: when informational reference precedes a closing reference,
/// the closing reference is returned (first *closing* keyword wins).
#[test]
fn should_skip_informational_and_return_first_closing_reference() {
    let result = extract_closing_issue_reference("references #10\nfixes #20");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 20 }));
}

/// Assertion 11: when multiple closing references exist, first one wins.
#[test]
fn should_return_first_of_multiple_closing_references() {
    let result = extract_closing_issue_reference("fixes #10\nfixes #20");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 10 }));
}

/// Extra: keyword mid-sentence is still matched.
#[test]
fn should_match_closing_keyword_mid_sentence() {
    let result = extract_closing_issue_reference("This PR fixes #99 for the user.");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 99 }));
}

/// Extra: multiple spaces between keyword and reference are allowed.
#[test]
fn should_handle_multiple_spaces_between_keyword_and_reference() {
    let result = extract_closing_issue_reference("fixes   #77");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 77 }));
}

/// Extra: issue_number() accessor returns the correct number for SameRepo.
#[test]
fn issue_number_accessor_returns_correct_number_for_same_repo() {
    let reference = IssueReference::SameRepo { issue_number: 123 };
    assert_eq!(reference.issue_number(), 123);
}

/// Extra: issue_number() accessor returns the correct number for CrossRepo.
#[test]
fn issue_number_accessor_returns_correct_number_for_cross_repo() {
    let reference = IssueReference::CrossRepo {
        owner: "org".to_string(),
        repo: "project".to_string(),
        issue_number: 456,
    };
    assert_eq!(reference.issue_number(), 456);
}

// ── TitleIssue construction tests ──────────────────────────────────────────

#[test]
fn should_construct_title_issue_empty_description() {
    let issue = TitleIssue::EmptyDescription;
    assert_eq!(issue, TitleIssue::EmptyDescription);
}

#[test]
fn should_construct_title_issue_invalid_scope() {
    let issue = TitleIssue::InvalidScope {
        scope: "Auth".to_string(),
    };
    assert!(matches!(issue, TitleIssue::InvalidScope { scope } if scope == "Auth"));
}

#[test]
fn should_construct_title_issue_leading_whitespace() {
    let issue = TitleIssue::LeadingWhitespace;
    assert_eq!(issue, TitleIssue::LeadingWhitespace);
}

#[test]
fn should_construct_title_issue_missing_colon() {
    let issue = TitleIssue::MissingColon;
    assert_eq!(issue, TitleIssue::MissingColon);
}

#[test]
fn should_construct_title_issue_missing_space_after_colon() {
    let issue = TitleIssue::MissingSpaceAfterColon;
    assert_eq!(issue, TitleIssue::MissingSpaceAfterColon);
}

#[test]
fn should_construct_title_issue_no_type_prefix() {
    let issue = TitleIssue::NoTypePrefix;
    assert_eq!(issue, TitleIssue::NoTypePrefix);
}

#[test]
fn should_construct_title_issue_unrecognized_type_with_nearest_valid() {
    let issue = TitleIssue::UnrecognizedType {
        found: "feature".to_string(),
        nearest_valid: Some("feat".to_string()),
    };
    assert!(
        matches!(issue, TitleIssue::UnrecognizedType { ref found, ref nearest_valid }
            if found == "feature" && nearest_valid.as_deref() == Some("feat"))
    );
}

#[test]
fn should_construct_title_issue_unrecognized_type_without_nearest_valid() {
    let issue = TitleIssue::UnrecognizedType {
        found: "xyz".to_string(),
        nearest_valid: None,
    };
    assert!(
        matches!(issue, TitleIssue::UnrecognizedType { ref found, ref nearest_valid }
            if found == "xyz" && nearest_valid.is_none())
    );
}

// ── Tests for extract_any_issue_reference ─────────────────────────────────

/// Assertion: 'references' keyword yields a same-repo reference.
#[test]
fn any_ref_should_match_references_keyword() {
    let result = extract_any_issue_reference("references #42");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 42 }));
}

/// Assertion: 'relates to' keyword yields a same-repo reference.
#[test]
fn any_ref_should_match_relates_to_keyword() {
    let result = extract_any_issue_reference("relates to #99");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 99 }));
}

/// Assertion: closing keyword 'fixes' is also matched.
#[test]
fn any_ref_should_match_fixes_keyword() {
    let result = extract_any_issue_reference("fixes #7");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 7 }));
}

/// Assertion: closing keyword 'closes' is also matched.
#[test]
fn any_ref_should_match_closes_keyword() {
    let result = extract_any_issue_reference("closes #3");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 3 }));
}

/// Assertion: closing keyword 'resolves' is also matched.
#[test]
fn any_ref_should_match_resolves_keyword() {
    let result = extract_any_issue_reference("resolves #15");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 15 }));
}

/// Assertion: GH-prefixed reference with 'references' keyword.
#[test]
fn any_ref_should_match_gh_prefix_with_references_keyword() {
    let result = extract_any_issue_reference("references GH-200");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 200 }));
}

/// Assertion: cross-repo owner/repo#NNN with 'references' keyword.
#[test]
fn any_ref_should_match_cross_repo_with_references_keyword() {
    let result = extract_any_issue_reference("references owner/repo#55");
    assert_eq!(
        result,
        Some(IssueReference::CrossRepo {
            owner: "owner".to_string(),
            repo: "repo".to_string(),
            issue_number: 55,
        })
    );
}

/// Assertion: full GitHub URL with 'relates to' keyword.
#[test]
fn any_ref_should_match_full_url_with_relates_to_keyword() {
    let result = extract_any_issue_reference("relates to https://github.com/owner/repo/issues/88");
    assert_eq!(
        result,
        Some(IssueReference::CrossRepo {
            owner: "owner".to_string(),
            repo: "repo".to_string(),
            issue_number: 88,
        })
    );
}

/// Assertion: keyword matching is case-insensitive.
#[test]
fn any_ref_should_be_case_insensitive() {
    let result = extract_any_issue_reference("REFERENCES #10");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 10 }));
}

/// Assertion: empty string returns None.
#[test]
fn any_ref_should_return_none_for_empty_body() {
    assert_eq!(extract_any_issue_reference(""), None);
}

/// Assertion: body with no issue references returns None.
#[test]
fn any_ref_should_return_none_when_no_references_present() {
    assert_eq!(
        extract_any_issue_reference("This PR adds a new feature"),
        None
    );
}

/// Assertion: first reference is returned when multiple exist.
#[test]
fn any_ref_should_return_first_of_multiple_references() {
    let result = extract_any_issue_reference("references #10\nfixes #20");
    assert_eq!(result, Some(IssueReference::SameRepo { issue_number: 10 }));
}

#[test]
fn should_construct_title_issue_uppercase_type() {
    let issue = TitleIssue::UppercaseType {
        found: "FEAT".to_string(),
    };
    assert!(matches!(issue, TitleIssue::UppercaseType { found } if found == "FEAT"));
}

#[test]
fn should_construct_title_issue_whitespace_before_colon() {
    let issue = TitleIssue::WhitespaceBeforeColon {
        found: "feat ".to_string(),
    };
    assert!(matches!(issue, TitleIssue::WhitespaceBeforeColon { found } if found == "feat "));
}

// ── TitleDiagnosis construction tests ──────────────────────────────────────

#[test]
fn should_construct_title_diagnosis_with_single_issue_and_fix() {
    let diagnosis = TitleDiagnosis {
        issues: vec![TitleIssue::UppercaseType {
            found: "FEAT".to_string(),
        }],
        suggested_fix: Some("feat: add login".to_string()),
    };
    assert_eq!(diagnosis.issues.len(), 1);
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

#[test]
fn should_construct_title_diagnosis_with_multiple_issues_and_no_fix() {
    let diagnosis = TitleDiagnosis {
        issues: vec![TitleIssue::NoTypePrefix, TitleIssue::EmptyDescription],
        suggested_fix: None,
    };
    assert_eq!(diagnosis.issues.len(), 2);
    assert!(diagnosis.suggested_fix.is_none());
}

#[test]
fn should_construct_title_diagnosis_with_no_issues() {
    let diagnosis = TitleDiagnosis {
        issues: vec![],
        suggested_fix: None,
    };
    assert!(diagnosis.issues.is_empty());
    assert!(diagnosis.suggested_fix.is_none());
}

// ── TitleValidationResult construction and delegation tests ────────────────

#[test]
fn should_construct_title_validation_result_valid_no_diagnosis() {
    let result = TitleValidationResult {
        validation: ValidationResult::valid(),
        diagnosis: None,
    };
    assert!(result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
    assert!(result.diagnosis.is_none());
}

#[test]
fn should_construct_title_validation_result_invalid_with_diagnosis() {
    let diagnosis = TitleDiagnosis {
        issues: vec![TitleIssue::NoTypePrefix],
        suggested_fix: None,
    };
    let result = TitleValidationResult {
        validation: ValidationResult::invalid(),
        diagnosis: Some(diagnosis),
    };
    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
    assert!(result.diagnosis.is_some());
}

#[test]
fn should_construct_title_validation_result_bypassed_no_diagnosis() {
    let bypass_info = BypassInfo {
        rule_type: BypassRuleType::TitleConvention,
        user: "release-bot".to_string(),
    };
    let result = TitleValidationResult {
        validation: ValidationResult::bypassed(bypass_info.clone()),
        diagnosis: None,
    };
    assert!(result.is_valid());
    assert!(result.was_bypassed());
    assert_eq!(result.bypass_info(), Some(&bypass_info));
    assert!(result.diagnosis.is_none());
}

// ── diagnose_pr_title: 3.1 LeadingWhitespace ──────────────────────────────

#[test]
fn should_detect_leading_whitespace_and_suggest_trim() {
    let diagnosis = diagnose_pr_title(" feat: add login");
    assert!(
        diagnosis.issues.contains(&TitleIssue::LeadingWhitespace),
        "Expected LeadingWhitespace in issues: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat: add login"),
        "Expected trimmed title as suggested_fix"
    );
}

#[test]
fn should_detect_leading_whitespace_only_once_even_with_multiple_spaces() {
    let diagnosis = diagnose_pr_title("   feat: add login");
    assert_eq!(
        diagnosis
            .issues
            .iter()
            .filter(|i| **i == TitleIssue::LeadingWhitespace)
            .count(),
        1,
        "LeadingWhitespace should appear exactly once"
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

// ── diagnose_pr_title: 3.2 WhitespaceBeforeColon ──────────────────────────

#[test]
fn should_detect_whitespace_before_colon_with_no_scope() {
    let diagnosis = diagnose_pr_title("feat : add login");
    assert!(
        diagnosis
            .issues
            .iter()
            .any(|i| matches!(i, TitleIssue::WhitespaceBeforeColon { found } if found == "feat ")),
        "Expected WhitespaceBeforeColon {{ found: \"feat \" }}, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

#[test]
fn should_detect_whitespace_before_colon_with_scope() {
    let diagnosis = diagnose_pr_title("feat(auth) : add login");
    assert!(
        diagnosis.issues.iter().any(
            |i| matches!(i, TitleIssue::WhitespaceBeforeColon { found } if found == "feat(auth) ")
        ),
        "Expected WhitespaceBeforeColon {{ found: \"feat(auth) \" }}, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat(auth): add login")
    );
}

// ── diagnose_pr_title: 3.3 UppercaseType ──────────────────────────────────

#[test]
fn should_detect_fully_uppercase_type() {
    let diagnosis = diagnose_pr_title("FEAT: add login");
    assert!(
        diagnosis
            .issues
            .iter()
            .any(|i| matches!(i, TitleIssue::UppercaseType { found } if found == "FEAT")),
        "Expected UppercaseType {{ found: \"FEAT\" }}, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

#[test]
fn should_detect_mixed_case_type() {
    let diagnosis = diagnose_pr_title("Fix: bug in auth");
    assert!(
        diagnosis
            .issues
            .iter()
            .any(|i| matches!(i, TitleIssue::UppercaseType { found } if found == "Fix")),
        "Expected UppercaseType {{ found: \"Fix\" }}, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("fix: bug in auth"));
}

// ── diagnose_pr_title: 3.4 UnrecognizedType ───────────────────────────────

#[test]
fn should_detect_unrecognized_type_for_each_typo_map_entry() {
    let cases: &[(&str, &str, &str)] = &[
        ("bug: fix crash", "bug", "fix"),
        ("bugfix: fix crash", "bugfix", "fix"),
        ("dep: update packages", "dep", "chore"),
        ("dependencies: update packages", "dependencies", "chore"),
        ("enhancement: add feature", "enhancement", "feat"),
        ("feature: add login", "feature", "feat"),
        ("hotfix: urgent patch", "hotfix", "fix"),
    ];

    for (title, typo, correct) in cases {
        let diagnosis = diagnose_pr_title(title);
        assert!(
            diagnosis.issues.iter().any(|i| matches!(i,
                TitleIssue::UnrecognizedType { found, nearest_valid: Some(nv) }
                if found == typo && nv == correct
            )),
            "Title '{}': expected UnrecognizedType {{ found: {:?}, nearest_valid: Some({:?}) }}, got: {:?}",
            title, typo, correct, diagnosis.issues
        );
        // suggested_fix should replace the typo token with the correction
        let expected_fix = title.replacen(typo, correct, 1);
        assert_eq!(
            diagnosis.suggested_fix.as_deref(),
            Some(expected_fix.as_str()),
            "Title '{}': expected suggested_fix = {:?}",
            title,
            expected_fix
        );
    }
}

#[test]
fn should_detect_unrecognized_type_with_no_nearest_valid_and_no_suggested_fix() {
    let diagnosis = diagnose_pr_title("xyz: add login");
    assert!(
        diagnosis.issues.iter().any(|i| matches!(i,
            TitleIssue::UnrecognizedType { found, nearest_valid: None }
            if found == "xyz"
        )),
        "Expected UnrecognizedType {{ found: \"xyz\", nearest_valid: None }}, got: {:?}",
        diagnosis.issues
    );
    assert!(
        diagnosis.suggested_fix.is_none(),
        "Expected no suggested_fix for unknown type, got: {:?}",
        diagnosis.suggested_fix
    );
}

// ── diagnose_pr_title: 3.5 MissingColon ───────────────────────────────────

#[test]
fn should_detect_missing_colon_and_suggest_insertion() {
    let diagnosis = diagnose_pr_title("feat add login");
    assert!(
        diagnosis.issues.contains(&TitleIssue::MissingColon),
        "Expected MissingColon, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

// ── diagnose_pr_title: 3.6 MissingSpaceAfterColon ─────────────────────────

#[test]
fn should_detect_missing_space_after_colon_and_suggest_insertion() {
    let diagnosis = diagnose_pr_title("feat:add login");
    assert!(
        diagnosis
            .issues
            .contains(&TitleIssue::MissingSpaceAfterColon),
        "Expected MissingSpaceAfterColon, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

// ── diagnose_pr_title: 3.7 EmptyDescription ───────────────────────────────

#[test]
fn should_detect_empty_description_with_trailing_space() {
    let diagnosis = diagnose_pr_title("feat: ");
    assert!(
        diagnosis.issues.contains(&TitleIssue::EmptyDescription),
        "Expected EmptyDescription, got: {:?}",
        diagnosis.issues
    );
    assert!(
        diagnosis.suggested_fix.is_none(),
        "Expected no suggested_fix for EmptyDescription"
    );
}

#[test]
fn should_detect_empty_description_with_multiple_trailing_spaces() {
    let diagnosis = diagnose_pr_title("feat:  ");
    assert!(
        diagnosis.issues.contains(&TitleIssue::EmptyDescription),
        "Expected EmptyDescription, got: {:?}",
        diagnosis.issues
    );
    assert!(diagnosis.suggested_fix.is_none());
}

// ── diagnose_pr_title: 3.8 InvalidScope ───────────────────────────────────

#[test]
fn should_detect_uppercase_chars_in_scope_and_suggest_lowercase() {
    let diagnosis = diagnose_pr_title("feat(Auth): add login");
    assert!(
        diagnosis
            .issues
            .iter()
            .any(|i| matches!(i, TitleIssue::InvalidScope { scope } if scope == "Auth")),
        "Expected InvalidScope {{ scope: \"Auth\" }}, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat(auth): add login")
    );
}

#[test]
fn should_detect_space_in_scope_and_suggest_hyphen_replacement() {
    let diagnosis = diagnose_pr_title("feat(user service): add user");
    assert!(
        diagnosis
            .issues
            .iter()
            .any(|i| matches!(i, TitleIssue::InvalidScope { scope } if scope == "user service")),
        "Expected InvalidScope {{ scope: \"user service\" }}, got: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat(user-service): add user")
    );
}

// ── diagnose_pr_title: 3.9 NoTypePrefix ───────────────────────────────────

#[test]
fn should_detect_no_type_prefix_for_plain_sentence() {
    let diagnosis = diagnose_pr_title("Add login functionality");
    assert!(
        diagnosis.issues.contains(&TitleIssue::NoTypePrefix),
        "Expected NoTypePrefix for plain sentence, got: {:?}",
        diagnosis.issues
    );
    assert!(
        diagnosis.suggested_fix.is_none(),
        "Expected no suggested_fix for NoTypePrefix"
    );
}

#[test]
fn should_detect_no_type_prefix_for_empty_string() {
    let diagnosis = diagnose_pr_title("");
    assert!(
        diagnosis.issues.contains(&TitleIssue::NoTypePrefix),
        "Expected NoTypePrefix for empty string, got: {:?}",
        diagnosis.issues
    );
    assert!(diagnosis.suggested_fix.is_none());
}

#[test]
fn should_detect_no_type_prefix_for_whitespace_only_string() {
    let diagnosis = diagnose_pr_title("   ");
    assert!(
        diagnosis.issues.contains(&TitleIssue::LeadingWhitespace),
        "Expected LeadingWhitespace for whitespace-only string, got: {:?}",
        diagnosis.issues
    );
    assert!(
        diagnosis.issues.contains(&TitleIssue::NoTypePrefix),
        "Expected NoTypePrefix for whitespace-only string, got: {:?}",
        diagnosis.issues
    );
    assert!(diagnosis.suggested_fix.is_none());
}

// ── diagnose_pr_title: 3.10 Compound case ─────────────────────────────────

#[test]
fn should_detect_leading_whitespace_and_uppercase_type_together() {
    let diagnosis = diagnose_pr_title(" FEAT: add login");
    assert_eq!(
        diagnosis.issues,
        vec![
            TitleIssue::LeadingWhitespace,
            TitleIssue::UppercaseType {
                found: "FEAT".to_string()
            }
        ],
        "Expected [LeadingWhitespace, UppercaseType], got: {:?}",
        diagnosis.issues
    );
    assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
}

// ── diagnose_pr_title: 3.11 Compound UppercaseType + MissingColon ─────────
// Regression: MissingColon must be reported even when UppercaseType is also present.

#[test]
fn should_detect_uppercase_type_and_missing_colon_together() {
    let diagnosis = diagnose_pr_title("FEAT add login");
    assert_eq!(
        diagnosis.issues,
        vec![
            TitleIssue::UppercaseType {
                found: "FEAT".to_string()
            },
            TitleIssue::MissingColon,
        ],
        "Expected [UppercaseType, MissingColon], got: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat: add login"),
        "Expected suggested_fix to insert lowercase type and colon"
    );
}

// ── diagnose_pr_title: 3.12 Compound UnrecognizedType + MissingColon ──────
// Regression: MissingColon must be reported even when UnrecognizedType is also present.

#[test]
fn should_detect_unrecognized_type_and_missing_colon_together() {
    let diagnosis = diagnose_pr_title("feature add login");
    assert_eq!(
        diagnosis.issues,
        vec![
            TitleIssue::UnrecognizedType {
                found: "feature".to_string(),
                nearest_valid: Some("feat".to_string()),
            },
            TitleIssue::MissingColon,
        ],
        "Expected [UnrecognizedType, MissingColon], got: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat: add login"),
        "Expected suggested_fix to correct typo-type and insert colon"
    );
}

// ── diagnose_pr_title: 3.13 Valid title ───────────────────────────────────

#[test]
fn should_return_empty_issues_and_no_fix_for_valid_conventional_title() {
    let diagnosis = diagnose_pr_title("feat: add login");
    // diagnose_pr_title is called only for invalid titles, but a conforming title
    // should produce an empty issues list (no problems found).
    assert!(
        diagnosis.issues.is_empty(),
        "Expected no issues for valid title, got: {:?}",
        diagnosis.issues
    );
    assert!(
        diagnosis.suggested_fix.is_none(),
        "Expected no suggested_fix for valid title"
    );
}

// ── check_pr_title: 3.12 – 3.14 ───────────────────────────────────────────

#[test]
fn should_return_diagnosis_some_when_check_pr_title_with_invalid_title() {
    let pr = create_pull_request(1, "invalid title format", None, None);
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid(), "Expected invalid result for bad title");
    assert!(
        result.diagnosis.is_some(),
        "Expected Some(diagnosis) for invalid title"
    );
}

#[test]
fn should_return_diagnosis_none_when_check_pr_title_with_valid_title() {
    let pr = create_pull_request(1, "feat: add new login feature", None, None);
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid(), "Expected valid result for good title");
    assert!(
        result.diagnosis.is_none(),
        "Expected None diagnosis for valid title"
    );
}

#[test]
fn should_return_diagnosis_none_when_check_pr_title_with_bypassed_user() {
    let user = create_user(123, "release-bot");
    let pr = create_pull_request(1, "invalid title format", None, Some(user));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["release-bot"]);
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid(), "Expected bypassed result to be valid");
    assert!(result.was_bypassed(), "Expected bypass to have been used");
    assert!(
        result.diagnosis.is_none(),
        "Expected None diagnosis when bypassed"
    );
}

// ── diagnose_pr_title: 3.14 EmptyScope ────────────────────────────────────

#[test]
fn should_construct_title_issue_empty_scope() {
    let issue = TitleIssue::EmptyScope;
    assert_eq!(issue, TitleIssue::EmptyScope);
}

#[test]
fn should_display_empty_scope_message_with_guidance_to_add_or_remove_parentheses() {
    let issue = TitleIssue::EmptyScope;
    let display = format!("{issue}");
    assert!(
        display.contains("empty"),
        "Display should mention 'empty', got: {display}"
    );
    // Guidance to either add a scope name or remove the parentheses
    assert!(
        display.contains("scope") || display.contains("parentheses"),
        "Display should mention 'scope' or 'parentheses', got: {display}"
    );
}

#[test]
fn should_detect_empty_scope_and_suggest_removing_parentheses() {
    let diagnosis = diagnose_pr_title("feat(): add login");
    assert!(
        diagnosis.issues.contains(&TitleIssue::EmptyScope),
        "Expected EmptyScope in issues: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat: add login"),
        "Expected empty parentheses removed in suggested_fix"
    );
}

#[test]
fn should_detect_empty_scope_with_breaking_change_marker_and_suggest_removing_parentheses() {
    let diagnosis = diagnose_pr_title("feat()!: add login");
    assert!(
        diagnosis.issues.contains(&TitleIssue::EmptyScope),
        "Expected EmptyScope in issues for breaking change with empty scope: {:?}",
        diagnosis.issues
    );
    assert_eq!(
        diagnosis.suggested_fix.as_deref(),
        Some("feat!: add login"),
        "Expected empty parentheses removed, breaking change marker preserved"
    );
}

#[test]
fn should_return_invalid_when_title_has_empty_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat(): add login service", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(result.bypass_info().is_none());
}

#[test]
fn should_return_invalid_with_empty_scope_in_diagnosis_when_title_has_empty_scope() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat(): add login service", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(
        !result.is_valid(),
        "Expected invalid result for empty scope"
    );
    assert!(
        result.diagnosis.is_some(),
        "Expected Some(diagnosis) for empty scope"
    );
    let diagnosis = result.diagnosis.unwrap();
    assert!(
        diagnosis.issues.contains(&TitleIssue::EmptyScope),
        "Expected EmptyScope issue in diagnosis, got: {:?}",
        diagnosis.issues
    );
}

// ============================================================================
// ADR-006: check_pr_title / check_work_item_reference config-error behaviour
//
// See docs/spec/interfaces/core-config-validation.md
// #check-time-behaviour-on-patternvalidationerror
//
// These tests assert the NEW, distinct failure path: when the configured
// pattern cannot be compiled (too long, or syntactically/size-budget
// invalid), the check must report `ValidationResult::config_error(..)` —
// never the ordinary `invalid()` outcome — and `TitleValidationResult`'s
// `diagnosis` must be `None` (diagnose_pr_title must NOT run against a
// broken-pattern scenario).
// ============================================================================

const ADR006_MAX_PATTERN_LENGTH: usize = 256;

fn create_config_with_oversized_title_pattern() -> CurrentPullRequestValidationConfiguration {
    let mut config = create_default_config();
    config.title_pattern = "a".repeat(ADR006_MAX_PATTERN_LENGTH + 1);
    config
}

fn create_config_with_oversized_work_item_pattern() -> CurrentPullRequestValidationConfiguration {
    let mut config = create_default_config();
    config.work_item_reference_pattern = "a".repeat(ADR006_MAX_PATTERN_LENGTH + 1);
    config
}

// ---------------------------------------------------------------------------
// check_pr_title — config_error behaviour
// ---------------------------------------------------------------------------

#[test]
fn should_return_config_error_when_title_pattern_is_oversized() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_title_pattern();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(
        !result.is_valid(),
        "a check depending on an invalid pattern must report failure"
    );
    assert!(
        result.validation.config_error.is_some(),
        "an oversized title_pattern must populate config_error, not the ordinary invalid() path"
    );
}

#[test]
fn should_return_config_error_when_title_pattern_fails_to_compile() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_invalid_title_regex();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(!result.is_valid());
    assert!(
        result.validation.config_error.is_some(),
        "an uncompilable title_pattern must populate config_error"
    );
}

#[test]
fn should_not_run_title_diagnosis_when_title_pattern_is_broken() {
    // Per the interface contract: when the title pattern is invalid,
    // `diagnosis` must be `None` — diagnose_pr_title must never be run
    // against a broken-pattern scenario, since the title itself was never
    // actually evaluated against anything.
    let user = create_user(123, "developer");
    // Deliberately malformed title that WOULD normally produce a rich
    // diagnosis, to prove the None is not a coincidence of a clean title.
    let pr = create_pull_request(1, " FEAT:missing space", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_title_pattern();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(
        result.diagnosis.is_none(),
        "diagnosis must be None when the configured pattern itself is broken, got: {:?}",
        result.diagnosis
    );
}

#[test]
fn should_return_config_error_message_distinct_from_ordinary_title_failure_wording() {
    // [security] Compile failure must never be reported with the ordinary
    // "didn't match"/format-reminder wording — the message must name the
    // configuration problem instead.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add new feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_title_pattern();

    let result = check_pr_title(&pr, &bypass_rule, &config);
    let message = result
        .validation
        .config_error
        .expect("config_error must be populated");

    assert!(
        !message.is_empty(),
        "config_error message must not be empty"
    );
    assert!(
        message.to_lowercase().contains("pattern") || message.to_lowercase().contains("configur"),
        "config_error message should name the configuration/pattern problem; got: {message}"
    );
    assert!(
        !message.to_lowercase().contains("conventional commit"),
        "config_error message must not reuse the ordinary 'does not follow conventional \
         commit format' wording; got: {message}"
    );
}

#[test]
fn should_bypass_before_evaluating_a_broken_title_pattern() {
    // Ordering/short-circuit adversarial test: bypass evaluation must happen
    // before the pattern is even consulted, so an authorized bypass user is
    // never blocked by (and never sees) a configuration error.
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(1, "not a conventional title", None, Some(user));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_config_with_oversized_title_pattern();

    let result = check_pr_title(&pr, &bypass_rule, &config);

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    assert!(
        result.validation.config_error.is_none(),
        "a bypassed check must never populate config_error"
    );
    assert!(result.diagnosis.is_none());
}

// ---------------------------------------------------------------------------
// check_work_item_reference — config_error behaviour
// ---------------------------------------------------------------------------

#[tokio::test]
async fn should_return_config_error_when_work_item_pattern_is_oversized() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #123"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_work_item_pattern();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(
        result.validation.config_error.is_some(),
        "an oversized work_item_reference_pattern must populate config_error"
    );
}

#[tokio::test]
async fn should_return_config_error_when_work_item_pattern_fails_to_compile() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #123"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_invalid_work_item_regex();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(
        result.validation.config_error.is_some(),
        "an uncompilable work_item_reference_pattern must populate config_error"
    );
}

#[tokio::test]
async fn should_return_work_item_config_error_even_when_body_has_no_reference_shaped_text() {
    // Stub-killing: a lazy implementation might only reach the config-error
    // path when a reference-shaped match is attempted and happens to fail;
    // it must fail closed on the broken pattern regardless of body content.
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("no reference here"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_work_item_pattern();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(result.validation.config_error.is_some());
}

#[tokio::test]
async fn should_return_config_error_message_distinct_from_ordinary_work_item_failure_wording() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #123"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_work_item_pattern();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;
    let message = result
        .validation
        .config_error
        .expect("config_error must be populated");

    assert!(!message.is_empty());
    assert!(
        message.to_lowercase().contains("pattern") || message.to_lowercase().contains("configur"),
        "config_error message should name the configuration/pattern problem; got: {message}"
    );
    assert!(
        !message
            .to_lowercase()
            .contains("no work item reference found"),
        "config_error message must not reuse the ordinary 'no work item reference found' \
         wording; got: {message}"
    );
}

#[tokio::test]
async fn should_bypass_before_evaluating_a_broken_work_item_pattern() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(1, "feat: add feature", Some("no reference"), Some(user));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = create_config_with_oversized_work_item_pattern();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    assert!(
        result.validation.config_error.is_none(),
        "a bypassed check must never populate config_error"
    );
}

#[tokio::test]
async fn should_return_config_error_when_work_item_pattern_broken_and_body_is_none() {
    // The existing None-body path returns ordinary invalid(); a broken
    // pattern must still take priority and report config_error even when
    // there is no body to evaluate against.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_config_with_oversized_work_item_pattern();

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(
        result.validation.config_error.is_some(),
        "a broken work_item_reference_pattern must report config_error even when \
         pr.body is None, got: {:?}",
        result
    );
}

#[tokio::test]
async fn should_return_ordinary_invalid_not_config_error_when_body_is_none_with_valid_pattern() {
    // QA audit (ADR-006, item 4): a None body with a VALID
    // work_item_reference_pattern must still take the pre-existing
    // ValidationResult::invalid() path, not ValidationResult::config_error().
    // The existing `should_return_invalid_when_body_is_none_with_bypass_disabled`
    // test only asserts `!result.is_valid()`, which is true for BOTH
    // `invalid()` and `config_error(..)` — it does not distinguish them, so a
    // mutant that swapped the `None => ValidationResult::invalid()` arm for
    // `None => ValidationResult::config_error(..)` would survive undetected.
    // This test closes that gap by asserting `config_error` is explicitly
    // `None` on this path.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", None, Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = create_default_config(); // uses the valid WORK_ITEM_REGEX default

    let result = check_work_item_reference(&pr, &bypass_rule, &config, "owner", "repo", None).await;

    assert!(!result.is_valid());
    assert!(!result.was_bypassed());
    assert!(
        result.validation.config_error.is_none(),
        "a None body with a VALID work_item_reference_pattern must report ordinary \
         invalid(), not config_error; got: {:?}",
        result
    );
}

// ---------------------------------------------------------------------------
// Task 2.6 — check_pr_title must consult the process-wide
// CompiledPatternCache singleton, not an independent cache or a raw
// Regex::new call.
//
// check_pr_title returns a TitleValidationResult, not the resolved
// Arc<Regex>, so this cannot be proven via Arc::ptr_eq on a value returned
// directly by the check function. Instead — mirroring the timing-based
// technique `config_tests.rs` uses for CompiledPatternCache::get_or_compile's
// Err/CompileFailed path, since that path also lacks an Arc to compare —
// this test uses a pattern deliberately constructed to be slow to compile
// from scratch (a bounded repeated group, well under MAX_PATTERN_LENGTH and
// PATTERN_COMPILE_SIZE_LIMIT) but cheap to re-read from cache:
//   1. check_pr_title's FIRST call with this pattern is, by construction,
//      this pattern's first-ever appearance anywhere in the test binary, so
//      it necessarily pays the real compile cost — regardless of which
//      mechanism check_pr_title uses internally.
//   2. A batch of direct crate::config::COMPILED_PATTERN_CACHE.get_or_compile
//      calls for the IDENTICAL pattern string is then timed. If
//      check_pr_title populated the shared singleton, every one of these is
//      a cache hit and the whole batch is a small fraction of the original
//      compile. If check_pr_title used an independent cache (or no cache at
//      all), the singleton still has no entry for this pattern, so the
//      FIRST call in the batch pays the same from-scratch compile cost,
//      making the batch take roughly as long as (or longer than) the
//      original single compile — failing the assertion.
// A unique marker substring is embedded in the pattern so it cannot collide
// with CONVENTIONAL_COMMIT_REGEX, WORK_ITEM_REGEX, or any other test's
// pattern sharing this process-wide cache singleton.
// ---------------------------------------------------------------------------

#[test]
fn should_populate_and_read_the_shared_compiled_pattern_cache_via_check_pr_title() {
    const MARKER_PATTERN: &str = r"(CHECKPRTITLE26MARKER\d+){1,100}";

    let mut config = create_default_config();
    config.title_pattern = MARKER_PATTERN.to_string();
    let bypass_rule = create_bypass_rule_disabled();
    let pr = create_pull_request(1, "CHECKPRTITLE26MARKER1: add feature", None, None);

    // First call: this exact pattern string has never been seen anywhere
    // else in the test binary, so this necessarily forces a real,
    // from-scratch compile through whichever mechanism check_pr_title uses
    // internally.
    let start_first = std::time::Instant::now();
    let first = check_pr_title(&pr, &bypass_rule, &config);
    let first_duration = start_first.elapsed();
    assert!(first.is_valid(), "diagnosis: {:?}", first.diagnosis);

    // Second call through check_pr_title with the identical pattern — must
    // also succeed (sanity check; the real proof is the timing assertion
    // below, since this call's internal Arc is not observable here).
    let second = check_pr_title(&pr, &bypass_rule, &config);
    assert!(second.is_valid(), "diagnosis: {:?}", second.diagnosis);

    const REPEATS: u32 = 200;
    let start_batch = std::time::Instant::now();
    for _ in 0..REPEATS {
        let regex = crate::config::COMPILED_PATTERN_CACHE
            .get_or_compile(MARKER_PATTERN)
            .expect("the marker pattern must compile");
        assert!(regex.is_match(&pr.title));
    }
    let batch_duration = start_batch.elapsed();

    // A tenth of the original compile time, not the raw original duration
    // itself, is the threshold: if check_pr_title did NOT populate the
    // shared singleton, this pattern is still absent from it, so the first
    // of these REPEATS lookups pays the same from-scratch compile cost as
    // `first_duration` — making `batch_duration` land close to
    // `first_duration` (not reliably below it, which would make a plain
    // `batch_duration < first_duration` comparison flaky/noise-sensitive).
    // A real cache hit path clears this threshold with a huge margin (a
    // mutex lock, hashmap lookup, and Arc clone vs. a full regex compile),
    // so the threshold cleanly separates "cached" from "recompiled" without
    // being sensitive to run-to-run compile-time jitter.
    let threshold = first_duration / 10;
    assert!(
        batch_duration < threshold,
        "expected {REPEATS} direct crate::config::COMPILED_PATTERN_CACHE lookups \
         (total {:?}) to be well under a tenth of check_pr_title's single \
         original, from-scratch compile ({:?}, threshold {:?}) of the identical \
         pattern — this proves check_pr_title populated the shared singleton \
         cache rather than compiling independently of it",
        batch_duration,
        first_duration,
        threshold,
    );

    // Companion Arc-identity check (same idiom as the Task 1.4 tests in
    // config_tests.rs): now that the pattern is known to be cached, two
    // direct lookups must resolve to the same Arc<Regex> allocation.
    let direct_a = crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(MARKER_PATTERN)
        .expect("the marker pattern must compile");
    let direct_b = crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(MARKER_PATTERN)
        .expect("the marker pattern must compile");
    assert!(
        std::sync::Arc::ptr_eq(&direct_a, &direct_b),
        "two direct lookups of the now-cached marker pattern must return the \
         SAME Arc<Regex> allocation"
    );
}

// ============================================================================
// Task 10 — `verify_exists = true`: tracker resolution, multi-reference
// extraction/aggregation, and the fail-closed-before-any-network-call
// ordering (ADR-007, `docs/spec/interfaces/issue-tracker.md` §9/§10).
//
// # Aggregation semantics (Task 10 design decision, documented on
//   `check_work_item_reference`'s own doc comment)
//
// The check PASSES when AT LEAST ONE resolved reference is
// `Found { state: Open }`. Otherwise it FAILS, and the reported
// `WorkItemOutcome` reflects the FIRST non-`Open` outcome encountered, in
// extraction order — never the "worst" or "best" outcome among several.
//
// # Why most of these tests panic until Task 10.4/10.5 is implemented
//
// `check_work_item_reference`'s `verify_exists = true` branch currently
// `todo!()`s once at least one reference has been extracted and the
// pre-flight `validate_tracker_configuration` check has passed — this is
// the RED phase. Tests exercising the pre-flight short-circuit (bypass,
// `config_error`, `verify_exists = false`, unknown-profile/kind-mismatch/
// pattern-misalignment, and empty-extraction) exercise ONLY pre-existing or
// already-real logic and pass today; every other test below is written
// against the documented contract and is expected to panic until the
// resolve/aggregate loop is implemented.
// ============================================================================

use crate::config::MAX_WORK_ITEM_REFERENCES_PER_EVENT;
use std::collections::HashMap as TrackerProfileMap;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Mutex as CallLog;

/// Monotonic counter used ONLY by the Tier 3 property tests below
/// (`prop_aggregation_matches_first_non_open_rule`,
/// `prop_cap_boundary_holds_through_full_pipeline`) to mint a fresh,
/// never-repeated `(repo_owner, repo_name)` pair for every proptest-generated
/// case.
///
/// Why this is needed: `check_work_item_reference` consults the process-wide
/// `WORK_ITEM_RESOLUTION_CACHE` (correct, required production behaviour --
/// it is the same singleton-cache pattern as `COMPILED_PATTERN_CACHE`, and
/// several other tests in this file rely on its cross-call persistence
/// within one test process). `tracker_identity` for a bare
/// `TrackerConfig::GitHub` is derived from `repo_owner`/`repo_name`
/// (`tracker_provider::tracker_identity`), so if every proptest case for a
/// given property test reused the SAME fixed owner/repo strings, two
/// different generated cases that happen to construct a
/// `WorkItemReference` with the same key (trivially true for
/// `prop_cap_boundary_holds_through_full_pipeline`, whose reference keys are
/// always derived the same deterministic way) would collide in the shared
/// cache: the second case would silently observe the first case's cached
/// resolution/call-count instead of exercising its own fresh resolve() calls.
/// Minting a globally-unique repo pair per case sidesteps the collision
/// without needing to disable or bypass the cache itself.
static PROPTEST_CACHE_IDENTITY_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Returns a `(repo_owner, repo_name)` pair guaranteed to be unique across
/// every call made during this test process's lifetime -- see
/// [`PROPTEST_CACHE_IDENTITY_COUNTER`].
fn unique_prop_test_repo_identity(test_name: &str) -> (String, String) {
    let n = PROPTEST_CACHE_IDENTITY_COUNTER.fetch_add(1, AtomicOrdering::SeqCst);
    (
        format!("task10-{test_name}-owner-{n}"),
        format!("task10-{test_name}-repo-{n}"),
    )
}

/// Canned [`IssueTrackerProvider::resolve`] outcome for one
/// [`ScriptedTrackerProvider`] key. A separate, `Clone`-able enum (rather
/// than storing `Result<WorkItemResolution, IssueTrackerError>` directly) —
/// `IssueTrackerError` does not derive `Clone`.
#[derive(Clone)]
enum ScriptedOutcome {
    Open,
    Closed,
    NotFound,
    RequestFailed(String),
    AuthenticationFailed(String),
    InvalidConfiguration(String),
}

impl ScriptedOutcome {
    fn into_result(self) -> Result<WorkItemResolution, IssueTrackerError> {
        match self {
            ScriptedOutcome::Open => Ok(WorkItemResolution::Found {
                state: WorkItemState::Open,
            }),
            ScriptedOutcome::Closed => Ok(WorkItemResolution::Found {
                state: WorkItemState::Closed,
            }),
            ScriptedOutcome::NotFound => Ok(WorkItemResolution::NotFound),
            ScriptedOutcome::RequestFailed(m) => Err(IssueTrackerError::RequestFailed(m)),
            ScriptedOutcome::AuthenticationFailed(m) => {
                Err(IssueTrackerError::AuthenticationFailed(m))
            }
            ScriptedOutcome::InvalidConfiguration(m) => {
                Err(IssueTrackerError::InvalidConfiguration(m))
            }
        }
    }
}

/// A configurable, call-counting [`IssueTrackerProvider`] test double, local
/// to this file (same deliberate non-sharing precedent as
/// `tracker_provider_tests.rs`'s own `CountingProvider`).
///
/// A key with no scripted outcome (via [`Self::with_outcome`]) defaults to
/// `Ok(WorkItemResolution::NotFound)`. Every call is recorded, in order, so
/// tests can assert exact call counts (per-key or total) without inspecting
/// any cache's internal state directly.
struct ScriptedTrackerProvider {
    kind: TrackerKind,
    outcomes: TrackerProfileMap<String, ScriptedOutcome>,
    calls: CallLog<Vec<String>>,
}

impl ScriptedTrackerProvider {
    fn new(kind: TrackerKind) -> Self {
        Self {
            kind,
            outcomes: TrackerProfileMap::new(),
            calls: CallLog::new(Vec::new()),
        }
    }

    fn with_outcome(mut self, key: &str, outcome: ScriptedOutcome) -> Self {
        self.outcomes.insert(key.to_string(), outcome);
        self
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn call_count_for(&self, key: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|k| k.as_str() == key)
            .count()
    }
}

#[async_trait::async_trait]
impl IssueTrackerProvider for ScriptedTrackerProvider {
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        self.calls.lock().unwrap().push(reference.key.clone());
        self.outcomes
            .get(&reference.key)
            .cloned()
            .unwrap_or(ScriptedOutcome::NotFound)
            .into_result()
    }

    fn kind(&self) -> TrackerKind {
        self.kind
    }
}

/// Builds a `verify_exists = true` config on top of [`create_default_config`],
/// overriding only the tracker selection, pattern, and tracker-profiles map.
fn verify_exists_config(
    tracker: TrackerConfig,
    pattern: &str,
    tracker_profiles: TrackerProfileMap<String, TrackerProfile>,
) -> CurrentPullRequestValidationConfiguration {
    let mut config = create_default_config();
    config.verify_exists = true;
    config.tracker = tracker;
    config.work_item_reference_pattern = pattern.to_string();
    config.tracker_profiles = tracker_profiles;
    config
}

fn no_tracker_profiles() -> TrackerProfileMap<String, TrackerProfile> {
    TrackerProfileMap::new()
}

/// A valid, well-formed Jira `TrackerProfile` + matching `TrackerConfig`,
/// keyed under `profile_name`, with a non-default pattern (so the
/// tracker/pattern alignment check in `validate_tracker_configuration`
/// passes).
fn valid_jira_tracker(profile_name: &str, project_key: &str) -> TrackerConfig {
    TrackerConfig::Jira {
        profile: profile_name.to_string(),
        project_key: project_key.to_string(),
    }
}

fn valid_jira_profile() -> TrackerProfile {
    TrackerProfile::Jira {
        base_url: "https://task10-test.atlassian.net".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Tier 1 (specification) — verify_exists = false is an absolute no-op
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verify_exists_false_never_calls_resolve_even_with_a_provider_injected() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #123"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let mut config = create_default_config();
    config.verify_exists = false; // the default, asserted explicitly
    config.tracker = TrackerConfig::GitHub;
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub).with_outcome(
        "123",
        ScriptedOutcome::NotFound, // would FAIL the check if ever consulted
    );

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-noop-owner",
        "task10-noop-repo",
        Some(&provider),
    )
    .await;

    assert!(
        result.is_valid(),
        "verify_exists=false must use the pre-existing syntactic-only match, \
         never the injected provider's scripted NotFound outcome"
    );
    assert_eq!(
        provider.call_count(),
        0,
        "verify_exists=false must NEVER call resolve(), even when a provider is injected"
    );
    assert_eq!(result.outcome, None);
}

// ---------------------------------------------------------------------------
// Tier 1 (specification) — verify_exists = true, single-reference outcomes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verify_exists_true_open_reference_passes() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1001"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("1001", ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-open-owner",
        "task10-open-repo",
        Some(&provider),
    )
    .await;

    assert!(result.is_valid(), "an Open resolution must pass the check");
    assert_eq!(
        result.outcome, None,
        "a passing result never carries an outcome"
    );
}

#[tokio::test]
async fn verify_exists_true_closed_reference_fails_with_closed_outcome() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1002"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("1002", ScriptedOutcome::Closed);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-closed-owner",
        "task10-closed-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(result.outcome, Some(WorkItemOutcome::Closed));
}

#[tokio::test]
async fn verify_exists_true_not_found_reference_fails_with_not_found_outcome() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1003"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("1003", ScriptedOutcome::NotFound);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-notfound-owner",
        "task10-notfound-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(result.outcome, Some(WorkItemOutcome::NotFound));
}

#[tokio::test]
async fn verify_exists_true_request_failed_error_fails_with_tracker_unreachable_outcome() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1004"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub).with_outcome(
        "1004",
        ScriptedOutcome::RequestFailed("connection timed out".to_string()),
    );

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-unreachable-owner",
        "task10-unreachable-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(
        result.outcome,
        Some(WorkItemOutcome::TrackerUnreachable(
            "connection timed out".to_string()
        ))
    );
}

#[tokio::test]
async fn verify_exists_true_authentication_failed_error_fails_with_authentication_failed_outcome() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1005"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub).with_outcome(
        "1005",
        ScriptedOutcome::AuthenticationFailed("token expired".to_string()),
    );

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-authfail-owner",
        "task10-authfail-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(
        result.outcome,
        Some(WorkItemOutcome::AuthenticationFailed(
            "token expired".to_string()
        ))
    );
}

#[tokio::test]
async fn verify_exists_true_missing_github_default_provider_maps_to_authentication_failed_outcome()
{
    // `resolve_tracker_provider`'s own `InvalidConfiguration` (no GitHub
    // default injected for a GitHub-kind tracker) must map to
    // `WorkItemOutcome::AuthenticationFailed`, per this task's own binding
    // enum sketch ("Err(AuthenticationFailed) or Err(InvalidConfiguration)").
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1006"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-nodefault-owner",
        "task10-nodefault-repo",
        None, // no GitHub default provider injected
    )
    .await;

    assert!(!result.is_valid());
    assert!(matches!(
        result.outcome,
        Some(WorkItemOutcome::AuthenticationFailed(_))
    ));
}

#[tokio::test]
async fn verify_exists_true_resolve_invalid_configuration_error_maps_to_authentication_failed_outcome(
) {
    // Distinct from `resolve_tracker_provider`'s OWN `InvalidConfiguration`
    // (no GitHub default injected) -- this is the provider's `resolve()`
    // call itself returning `IssueTrackerError::InvalidConfiguration`
    // (e.g. a credential/scope problem surfaced by the tracker as a
    // configuration error rather than an authentication error). Per this
    // task's own binding enum sketch, both map to
    // `WorkItemOutcome::AuthenticationFailed`.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1008"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub).with_outcome(
        "1008",
        ScriptedOutcome::InvalidConfiguration("scope insufficient".to_string()),
    );

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-resolveinvalidconfig-owner",
        "task10-resolveinvalidconfig-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(
        result.outcome,
        Some(WorkItemOutcome::AuthenticationFailed(
            "scope insufficient".to_string()
        ))
    );
}

#[tokio::test]
async fn verify_exists_true_tracker_omitted_uses_github_this_repo() {
    // `TrackerConfig::default()` == `TrackerConfig::GitHub` — "tracker
    // omitted" and "tracker explicitly set to github" must behave
    // identically.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #1007"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::default(),
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("1007", ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-omitted-owner",
        "task10-omitted-repo",
        Some(&provider),
    )
    .await;

    assert!(result.is_valid());
    assert_eq!(
        provider.call_count(),
        1,
        "an omitted tracker must still consult the injected GitHub default"
    );
}

#[tokio::test]
async fn verify_exists_true_non_github_kind_dispatches_to_non_github_adapter_github_never_touched()
{
    // This validates the exact dispatch decision `check_work_item_reference`
    // depends on (`crate::tracker_provider::resolve_tracker_provider`)
    // directly, rather than driving a real non-GitHub adapter's HTTP call
    // through the full async check — full HTTP-level resolution behaviour
    // for each non-GitHub adapter is covered by that adapter's own
    // wiremock-based test suite (e.g. `jira_tests.rs`), and the
    // cache/factory dispatch plumbing itself is already covered by
    // `tracker_provider_tests.rs` (Task 8). What is new here is simply
    // proving the GitHub-default counting provider is never consulted when
    // a non-GitHub kind is selected.
    let mut profiles = no_tracker_profiles();
    profiles.insert("default-jira".to_string(), valid_jira_profile());
    let tracker = valid_jira_tracker("default-jira", "PROJ");
    let github_default = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let resolved = crate::tracker_provider::resolve_tracker_provider(
        &tracker,
        &profiles,
        Some(&github_default as &dyn IssueTrackerProvider),
    )
    .expect("a valid, matching Jira profile must resolve successfully");

    assert!(matches!(
        resolved,
        crate::tracker_provider::ResolvedTrackerProvider::NonGitHub(_)
    ));
    assert_eq!(
        github_default.call_count(),
        0,
        "selecting a non-GitHub kind must never consult the GitHub default provider"
    );
}

// ---------------------------------------------------------------------------
// Tier 1/2 — fail-closed BEFORE any resolution attempt
// (issue-tracker.md §9.2: "unknown-profile / kind-mismatch /
// pattern-misalignment configs never reach a partially-resolved tracker call")
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verify_exists_true_unknown_profile_fails_closed_before_any_resolution() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #2001"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    // "missing-profile" is never defined in tracker_profiles.
    let tracker = valid_jira_tracker("missing-profile", "PROJ");
    let config = verify_exists_config(tracker, r"(?i)PROJ-\d+", no_tracker_profiles());
    let github_default = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-unknownprofile-owner",
        "task10-unknownprofile-repo",
        Some(&github_default),
    )
    .await;

    assert!(!result.is_valid());
    assert!(matches!(
        result.outcome,
        Some(WorkItemOutcome::ConfigurationInvalid(_))
    ));
    assert_eq!(github_default.call_count(), 0);
}

#[tokio::test]
async fn verify_exists_true_profile_kind_mismatch_fails_closed_before_any_resolution() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #2002"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let mut profiles = no_tracker_profiles();
    // "wrong-kind" exists, but is an AzureDevOps profile, not Jira.
    profiles.insert(
        "wrong-kind".to_string(),
        TrackerProfile::AzureDevOps {
            base_url: "https://dev.azure.com/task10-test".to_string(),
            auth_token_env: "ADO_TOKEN".to_string(),
        },
    );
    let tracker = valid_jira_tracker("wrong-kind", "PROJ");
    let config = verify_exists_config(tracker, r"(?i)PROJ-\d+", profiles);
    let github_default = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-kindmismatch-owner",
        "task10-kindmismatch-repo",
        Some(&github_default),
    )
    .await;

    assert!(!result.is_valid());
    assert!(matches!(
        result.outcome,
        Some(WorkItemOutcome::ConfigurationInvalid(_))
    ));
    assert_eq!(github_default.call_count(), 0);
}

#[tokio::test]
async fn verify_exists_true_pattern_misalignment_fails_closed_before_any_resolution() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #2003"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let mut profiles = no_tracker_profiles();
    profiles.insert("default-jira".to_string(), valid_jira_profile());
    let tracker = valid_jira_tracker("default-jira", "PROJ");
    // Pattern left at the GitHub-shaped built-in default -- misaligned with
    // a Jira tracker selection.
    let config = verify_exists_config(tracker, WORK_ITEM_REGEX, profiles);
    let github_default = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-patternmisalign-owner",
        "task10-patternmisalign-repo",
        Some(&github_default),
    )
    .await;

    assert!(!result.is_valid());
    assert!(matches!(
        result.outcome,
        Some(WorkItemOutcome::ConfigurationInvalid(_))
    ));
    assert_eq!(github_default.call_count(), 0);
}

#[tokio::test]
async fn verify_exists_true_bypass_short_circuits_before_any_tracker_resolution() {
    let user = create_user(123, "bypass-user");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #2004"), Some(user));
    let bypass_rule = create_bypass_rule_enabled_for_users(vec!["bypass-user"]);
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub).with_outcome(
        "2004",
        ScriptedOutcome::NotFound, // would fail if ever consulted
    );

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-bypass-owner",
        "task10-bypass-repo",
        Some(&provider),
    )
    .await;

    assert!(result.is_valid());
    assert!(result.was_bypassed());
    assert_eq!(result.outcome, None);
    assert_eq!(
        provider.call_count(),
        0,
        "a bypass must short-circuit before ever consulting the tracker provider"
    );
}

#[tokio::test]
async fn verify_exists_true_config_error_pattern_short_circuits_before_any_tracker_resolution() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #2005"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        r"[invalid regex(",
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("2005", ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-configerror-owner",
        "task10-configerror-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert!(result.validation.config_error.is_some());
    assert_eq!(
        result.outcome, None,
        "a config_error outcome must never also carry a WorkItemOutcome"
    );
    assert_eq!(
        provider.call_count(),
        0,
        "an uncompilable pattern must short-circuit before ever consulting the tracker provider"
    );
}

#[tokio::test]
async fn verify_exists_true_empty_extraction_falls_back_to_missing_reference_outcome_none() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("no reference-shaped text here at all"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-emptyextract-owner",
        "task10-emptyextract-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(
        result.outcome, None,
        "no reference-shaped text at all must keep the pre-existing \
         missing-reference outcome (None), never a structured WorkItemOutcome"
    );
    assert_eq!(
        provider.call_count(),
        0,
        "with nothing extracted there is nothing to resolve"
    );
}

// ---------------------------------------------------------------------------
// Tier 2 (adversarial) — aggregation semantics
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verify_exists_true_any_open_reference_passes_regardless_of_position() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("Fixes #3001 and relates to #3002 and closes #3003"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("3001", ScriptedOutcome::NotFound)
        .with_outcome("3002", ScriptedOutcome::Open)
        .with_outcome("3003", ScriptedOutcome::Closed);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-anyopen-owner",
        "task10-anyopen-repo",
        Some(&provider),
    )
    .await;

    assert!(
        result.is_valid(),
        "at least one Found{{Open}} among several references must pass the check"
    );
    assert_eq!(
        result.outcome, None,
        "a passing aggregate result never carries an outcome, regardless of \
         other non-Open references present"
    );
}

#[tokio::test]
async fn verify_exists_true_failure_outcome_reflects_first_non_open_in_extraction_order_not_worst()
{
    // First reference resolves to NotFound, second to Closed. The
    // documented rule is "first encountered", not "worst" (which could
    // plausibly be interpreted as Closed being "better" than NotFound, or
    // vice versa) -- this test fails against either alternative
    // interpretation.
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("Fixes #3004 and also closes #3005"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("3004", ScriptedOutcome::NotFound)
        .with_outcome("3005", ScriptedOutcome::Closed);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-firstorder-a-owner",
        "task10-firstorder-a-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(
        result.outcome,
        Some(WorkItemOutcome::NotFound),
        "the FIRST-encountered non-Open outcome (#3004 -> NotFound) must be \
         reported, not #3005's Closed"
    );
}

#[tokio::test]
async fn verify_exists_true_failure_outcome_reflects_first_non_open_in_extraction_order_reversed() {
    // Same as the previous test with the two outcomes swapped, to prove the
    // rule really is positional (extraction order) and not an accidental
    // enum-variant-ordering artifact.
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("Fixes #3006 and also closes #3007"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("3006", ScriptedOutcome::Closed)
        .with_outcome("3007", ScriptedOutcome::NotFound);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-firstorder-b-owner",
        "task10-firstorder-b-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(
        result.outcome,
        Some(WorkItemOutcome::Closed),
        "the FIRST-encountered non-Open outcome (#3006 -> Closed) must be \
         reported, not #3007's NotFound"
    );
}

#[tokio::test]
async fn verify_exists_true_all_not_found_fails_with_not_found_outcome() {
    // Stub-killing: a hardcoded `WorkItemOutcome::Closed` return would pass
    // the earlier Closed-specific test but fail this one, and vice versa --
    // only a real aggregation reports NotFound here.
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("Fixes #3008 and relates to #3009"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("3008", ScriptedOutcome::NotFound)
        .with_outcome("3009", ScriptedOutcome::NotFound);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-allnotfound-owner",
        "task10-allnotfound-repo",
        Some(&provider),
    )
    .await;

    assert!(!result.is_valid());
    assert_eq!(result.outcome, Some(WorkItemOutcome::NotFound));
}

// ---------------------------------------------------------------------------
// Tier 2 (adversarial) — extraction: dedup and key derivation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verify_exists_true_duplicate_reference_in_body_is_resolved_only_once() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("Fixes #4001. Also, this really fixes #4001 again."),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("4001", ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-dedup-owner",
        "task10-dedup-repo",
        Some(&provider),
    )
    .await;

    assert!(result.is_valid());
    assert_eq!(
        provider.call_count_for("4001"),
        1,
        "an identical reference key appearing twice in the body must be \
         resolved exactly once, not once per textual occurrence"
    );
}

#[tokio::test]
async fn verify_exists_true_custom_group_less_pattern_uses_whole_match_as_key() {
    // Key-derivation Tier-1 test: `WORK_ITEM_REGEX`'s group(2) isolates the
    // reference identifier, but a custom operator pattern with NO capture
    // groups at all must fall back to the whole match (group 0).
    let user = create_user(123, "developer");
    let pr = create_pull_request(
        1,
        "feat: add feature",
        Some("See PROJ-42 for details"),
        Some(user),
    );
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        r"(?i)PROJ-\d+",
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("PROJ-42", ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-grouplesskey-owner",
        "task10-grouplesskey-repo",
        Some(&provider),
    )
    .await;

    assert!(result.is_valid());
    assert_eq!(
        provider.call_count_for("PROJ-42"),
        1,
        "a group-less custom pattern must use the whole match as the reference key"
    );
}

// ---------------------------------------------------------------------------
// Tier 2 (boundary) — the per-event reference-count cap
// (MAX_WORK_ITEM_REFERENCES_PER_EVENT == 20)
// ---------------------------------------------------------------------------

/// Builds a PR body containing `n` distinct `"fixes #5100{i}"`-shaped
/// references, none of which are ever scripted as `Open` -- every test
/// using this body expects the check to FAIL, so the cap boundary can be
/// read directly off `provider.call_count()`.
fn body_with_n_distinct_references(n: usize) -> String {
    (0..n)
        .map(|i| format!("fixes #51{i:03}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[tokio::test]
async fn verify_exists_true_cap_boundary_n_minus_1_resolves_every_reference() {
    let user = create_user(123, "developer");
    let body = body_with_n_distinct_references(MAX_WORK_ITEM_REFERENCES_PER_EVENT - 1);
    let pr = create_pull_request(1, "feat: add feature", Some(&body), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let _ = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cap-nminus1-owner",
        "task10-cap-nminus1-repo",
        Some(&provider),
    )
    .await;

    assert_eq!(
        provider.call_count(),
        MAX_WORK_ITEM_REFERENCES_PER_EVENT - 1
    );
}

#[tokio::test]
async fn verify_exists_true_cap_boundary_n_resolves_every_reference() {
    let user = create_user(123, "developer");
    let body = body_with_n_distinct_references(MAX_WORK_ITEM_REFERENCES_PER_EVENT);
    let pr = create_pull_request(1, "feat: add feature", Some(&body), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let _ = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cap-n-owner",
        "task10-cap-n-repo",
        Some(&provider),
    )
    .await;

    assert_eq!(provider.call_count(), MAX_WORK_ITEM_REFERENCES_PER_EVENT);
}

#[tokio::test]
async fn verify_exists_true_cap_boundary_n_plus_1_never_resolves_beyond_the_cap() {
    let user = create_user(123, "developer");
    let body = body_with_n_distinct_references(MAX_WORK_ITEM_REFERENCES_PER_EVENT + 1);
    let pr = create_pull_request(1, "feat: add feature", Some(&body), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cap-nplus1-owner",
        "task10-cap-nplus1-repo",
        Some(&provider),
    )
    .await;

    assert_eq!(
        provider.call_count(),
        MAX_WORK_ITEM_REFERENCES_PER_EVENT,
        "the 21st reference-shaped string must never reach the tracker provider"
    );
    assert!(!result.is_valid());
    assert_eq!(
        result.outcome,
        Some(WorkItemOutcome::NotFound),
        "every resolved reference (capped or not) defaults to NotFound here, \
         so the aggregate outcome must be NotFound"
    );
}

// ---------------------------------------------------------------------------
// Tier 2 (adversarial) — the process-wide resolution cache
// (issue-tracker.md §8: fixed-TTL, in-memory, per-process)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verify_exists_true_cache_hit_within_ttl_calls_resolve_at_most_once_across_two_events() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #6001"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("6001", ScriptedOutcome::Open);

    // First simulated webhook event.
    let first = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cachehit-owner",
        "task10-cachehit-repo",
        Some(&provider),
    )
    .await;
    // Second simulated webhook event for the SAME PR/reference.
    let second = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cachehit-owner",
        "task10-cachehit-repo",
        Some(&provider),
    )
    .await;

    assert!(first.is_valid());
    assert!(second.is_valid());
    assert_eq!(
        provider.call_count(),
        1,
        "a cache hit within the TTL must mean resolve() is called at most \
         once across both simulated webhook events"
    );
}

#[tokio::test]
async fn verify_exists_true_cached_err_is_never_reused() {
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #6002"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub).with_outcome(
        "6002",
        ScriptedOutcome::RequestFailed("transient 503".to_string()),
    );

    let first = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cachederr-owner",
        "task10-cachederr-repo",
        Some(&provider),
    )
    .await;
    let second = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-cachederr-owner",
        "task10-cachederr-repo",
        Some(&provider),
    )
    .await;

    assert!(!first.is_valid());
    assert!(!second.is_valid());
    assert_eq!(
        provider.call_count(),
        2,
        "a transient Err must never be cached -- every subsequent event must \
         retry the resolution"
    );
}

#[tokio::test]
async fn verify_exists_true_different_repositories_do_not_collide_in_the_shared_cache() {
    // Same reference KEY, two DIFFERENT repositories: the cache's identity
    // must be repo-scoped for a bare `TrackerConfig::GitHub` selection, or a
    // reference in one repository would silently reuse another
    // repository's cached resolution.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("Fixes #6003"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub)
        .with_outcome("6003", ScriptedOutcome::Open);

    let _ = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-repoA-owner",
        "task10-repoA-repo",
        Some(&provider),
    )
    .await;
    let _ = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task10-repoB-owner",
        "task10-repoB-repo",
        Some(&provider),
    )
    .await;

    assert_eq!(
        provider.call_count(),
        2,
        "identical reference keys in two different repositories must each \
         trigger their own resolve() call, never share a cache entry"
    );
}

// ---------------------------------------------------------------------------
// Tier 3 (property-based)
// ---------------------------------------------------------------------------

proptest! {
    /// For any sequence of up to 6 per-reference outcomes drawn from
    /// {Open, Closed, NotFound}, the aggregate pass/fail and reported
    /// `WorkItemOutcome` always equal "pass iff at least one Open; else the
    /// first non-Open outcome in extraction order" -- never panics, and
    /// never reports a "worse"/"better" outcome than the first-encountered
    /// one.
    #[test]
    fn prop_aggregation_matches_first_non_open_rule(
        outcomes in proptest::collection::vec(0u8..3, 1..=6)
    ) {
        // `prop_assert_eq!`'s `return Err(..)` targets the nearest enclosing
        // function/closure -- an `async { .. }` block counts as one, so the
        // actual assertions are made OUTSIDE the block (in this plain sync
        // fn body, which is the scope proptest's macro expects) against
        // plain data computed inside it.
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (expect_pass, expected_outcome, actual_valid, actual_outcome) = rt.block_on(async {
            let keys: Vec<String> = (0..outcomes.len())
                .map(|i| format!("#70{i:02}"))
                .collect();
            let body = keys
                .iter()
                .map(|k| format!("fixes {k}"))
                .collect::<Vec<_>>()
                .join(", ");

            let mut provider = ScriptedTrackerProvider::new(TrackerKind::GitHub);
            let mut expect_pass = false;
            let mut expected_outcome: Option<WorkItemOutcome> = None;
            for (key, code) in keys.iter().zip(outcomes.iter()) {
                let (scripted, mapped) = match code {
                    0 => (ScriptedOutcome::Open, None),
                    1 => (ScriptedOutcome::Closed, Some(WorkItemOutcome::Closed)),
                    _ => (ScriptedOutcome::NotFound, Some(WorkItemOutcome::NotFound)),
                };
                // Task 12 bug-fix: `key` retains its leading '#' for
                // generating realistic PR body text below, but the
                // extracted `WorkItemReference::key` the provider is
                // actually consulted with is the BARE numeral (the '#'
                // stripped by `parse_cross_project_shape`'s new bare-shape
                // fallback) -- the provider must be scripted on that same
                // bare key, or every lookup here misses and silently falls
                // back to the provider's own NotFound default.
                provider = provider.with_outcome(key.trim_start_matches('#'), scripted);
                if *code == 0 {
                    expect_pass = true;
                }
                if !expect_pass && expected_outcome.is_none() {
                    expected_outcome = mapped;
                }
            }
            // Once ANY Open is present, the aggregate passes and carries no
            // outcome, regardless of position.
            if expect_pass {
                expected_outcome = None;
            }

            let user = create_user(1, "developer");
            let pr = create_pull_request(1, "feat: x", Some(&body), Some(user));
            let bypass_rule = create_bypass_rule_disabled();
            let config =
                verify_exists_config(TrackerConfig::GitHub, WORK_ITEM_REGEX, no_tracker_profiles());

            // Mint a never-before-used (repo_owner, repo_name) pair for THIS
            // proptest case -- see `PROPTEST_CACHE_IDENTITY_COUNTER`'s doc
            // comment. Without this, every case would share the same
            // `tracker_identity` and could observe a prior case's cached
            // resolution for an identically-keyed reference.
            let (repo_owner, repo_name) = unique_prop_test_repo_identity("prop-aggregation");

            let result = check_work_item_reference(
                &pr,
                &bypass_rule,
                &config,
                &repo_owner,
                &repo_name,
                Some(&provider),
            )
            .await;

            (expect_pass, expected_outcome, result.is_valid(), result.outcome)
        });

        prop_assert_eq!(actual_valid, expect_pass);
        prop_assert_eq!(actual_outcome, expected_outcome);
    }

    /// For any `n` in `0..=25`, exactly `min(n, MAX_WORK_ITEM_REFERENCES_PER_EVENT)`
    /// distinct references are ever submitted to the tracker provider, and
    /// the check never panics regardless of `n`.
    #[test]
    fn prop_cap_boundary_holds_through_full_pipeline(n in 0usize..=25) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let calls = rt.block_on(async {
            let body = body_with_n_distinct_references(n);
            let user = create_user(1, "developer");
            let pr = create_pull_request(1, "feat: x", Some(&body), Some(user));
            let bypass_rule = create_bypass_rule_disabled();
            let config =
                verify_exists_config(TrackerConfig::GitHub, WORK_ITEM_REGEX, no_tracker_profiles());
            let provider = ScriptedTrackerProvider::new(TrackerKind::GitHub);

            // Mint a never-before-used (repo_owner, repo_name) pair for THIS
            // proptest case -- every case here constructs references with
            // the SAME deterministic keys (`body_with_n_distinct_references`),
            // so reusing a fixed owner/repo across cases would let a later,
            // smaller-`n` case's resolve() calls be served from an earlier,
            // larger-`n` case's cache entries instead of actually calling
            // the provider. See `PROPTEST_CACHE_IDENTITY_COUNTER`.
            let (repo_owner, repo_name) = unique_prop_test_repo_identity("prop-cap-boundary");

            let _ = check_work_item_reference(
                &pr,
                &bypass_rule,
                &config,
                &repo_owner,
                &repo_name,
                Some(&provider),
            )
            .await;

            provider.call_count()
        });

        prop_assert_eq!(calls, n.min(MAX_WORK_ITEM_REFERENCES_PER_EVENT));
    }
}

// ============================================================================
// Task 12 bug-fix — end-to-end proof through `check_work_item_reference`
// itself (not just the lower-level `extract_work_item_references`) that a
// plain `#N` reference reaches the REAL `GitHubAdapter`-shaped contract
// with a bare numeral key. This is the exact reachability gap Task 12.0's
// webhook-wiring regression tests first exposed: every PRIOR end-to-end
// test of `check_work_item_reference` used a fake `IssueTrackerProvider`
// that didn't care about key format, so the "#777".parse::<u64>() failure
// inside the REAL `GitHubAdapter::resolve` was never observable from here.
// This fake provider instead records the exact `WorkItemReference` struct
// it was called with, so the test can assert the bare-numeral contract
// directly -- the same contract `GitHubAdapter::resolve` depends on.
// ============================================================================

/// A minimal [`IssueTrackerProvider`] test double, local to this block, that
/// records the complete [`WorkItemReference`] passed to every `resolve()`
/// call (not just its `key`) -- needed to assert `cross_project` reaches
/// this boundary correctly alongside `key`, mirroring
/// `EndToEndTrackerProvider` in `lib_tests.rs` but scoped to the
/// `check_work_item_reference`-level (not full `process_pull_request`)
/// tests in this file.
struct FullReferenceRecordingProvider {
    outcome: ScriptedOutcome,
    calls: CallLog<Vec<WorkItemReference>>,
}

impl FullReferenceRecordingProvider {
    fn new(outcome: ScriptedOutcome) -> Self {
        Self {
            outcome,
            calls: CallLog::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl IssueTrackerProvider for FullReferenceRecordingProvider {
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        self.calls.lock().unwrap().push(reference.clone());
        self.outcome.clone().into_result()
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::GitHub
    }
}

#[tokio::test]
async fn check_work_item_reference_verify_exists_true_default_github_tracker_passes_bare_numeral_key_for_hash_shape(
) {
    // The exact scenario from the bug report: "fixes #123" against the
    // DEFAULT (zero-config) GitHub tracker with verify_exists = true. Prior
    // to the Task 12 fix, `extract_work_item_references` produced
    // `key: "#123"`, which `GitHubAdapter::resolve` cannot parse as a u64 --
    // this test proves `check_work_item_reference` now hands the resolved
    // provider a BARE numeral key, matching `WorkItemReference::key`'s own
    // documented contract.
    let user = create_user(123, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("fixes #123"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = FullReferenceRecordingProvider::new(ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task12-bug-owner",
        "task12-bug-repo",
        Some(&provider),
    )
    .await;

    assert!(
        result.is_valid(),
        "the scripted Open outcome must pass the check end to end, got: {:?}",
        result
    );
    assert_eq!(
        provider.calls.lock().unwrap().as_slice(),
        [WorkItemReference {
            key: "123".to_string(),
            cross_project: None,
        }]
        .as_slice(),
        "check_work_item_reference must call resolve() with the BARE \
         numeral key '123', not the verbatim matched text '#123' -- a \
         real GitHubAdapter::resolve would otherwise fail \
         '#123'.parse::<u64>() and never make an HTTP call at all"
    );
}

#[tokio::test]
async fn check_work_item_reference_verify_exists_true_default_github_tracker_passes_bare_numeral_key_for_gh_shape(
) {
    // Companion to the test above for the GH-NNN alternative, which is
    // affected by the identical bug (both the plain `#N` and `GH-N`
    // alternatives fell through `parse_cross_project_shape`'s pre-fix
    // verbatim fallback).
    let user = create_user(456, "developer");
    let pr = create_pull_request(1, "feat: add feature", Some("closes GH-321"), Some(user));
    let bypass_rule = create_bypass_rule_disabled();
    let config = verify_exists_config(
        TrackerConfig::GitHub,
        WORK_ITEM_REGEX,
        no_tracker_profiles(),
    );
    let provider = FullReferenceRecordingProvider::new(ScriptedOutcome::Open);

    let result = check_work_item_reference(
        &pr,
        &bypass_rule,
        &config,
        "task12-bug-owner",
        "task12-bug-repo",
        Some(&provider),
    )
    .await;

    assert!(result.is_valid());
    assert_eq!(
        provider.calls.lock().unwrap().as_slice(),
        [WorkItemReference {
            key: "321".to_string(),
            cross_project: None,
        }]
        .as_slice(),
        "check_work_item_reference must call resolve() with the BARE \
         numeral key '321', not the verbatim matched text 'GH-321'"
    );
}

// ============================================================================
// Task 11 — Cross-Project Reference Resolution Precedence
// (ADR-007 decision point 4: cross-project precedence is unconditional,
// never configurable; docs/spec/interfaces/issue-tracker.md §5)
//
// `extract_work_item_references`'s KNOWN GAP (pre-Task-11): it took group 2
// of the match VERBATIM as `key` for every one of `WORK_ITEM_REGEX`'s four
// alternatives, and `cross_project` was ALWAYS `None` -- never populated,
// even for an `owner/repo#N`- or full-URL-shaped reference. A
// `GitHubAdapter` fed `key: "owner/repo#42"` would try to look up a GitHub
// issue literally numbered `"owner/repo#42"` rather than issue `42` in
// `owner/repo`.
//
// The Tier 1/2 tests below call `extract_work_item_references` directly and
// are written against the FIXED contract (Task 11.2) -- they are expected
// to fail (RED) until `extract_work_item_references` is wired to call
// `parse_cross_project_shape` on its own matched group-2 text.
// `parse_cross_project_shape` itself (Task 11.1) already exists and is
// already exercised indirectly by this file's pre-existing
// `extract_closing_issue_reference` tests (left byte-for-byte unmodified
// by that refactor) plus the direct Tier 3 property tests below.
// ============================================================================

/// Compiles `WORK_ITEM_REGEX` through the SAME process-wide
/// `CompiledPatternCache` that `check_work_item_reference` itself consults
/// — deliberately not an independent `Regex::new` call, so these
/// extraction-level tests exercise the identical compiled pattern
/// production code uses.
fn work_item_regex() -> std::sync::Arc<regex::Regex> {
    crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(WORK_ITEM_REGEX)
        .expect("WORK_ITEM_REGEX must compile")
}

// ---------------------------------------------------------------------------
// Tier 1 (specification) — extraction correctness for each of
// WORK_ITEM_REGEX's 4 reference-shape alternatives
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Task 12 bug-fix correction (post-Task-11 regression discovered by Task
// 12.0's webhook-wiring tests): the two tests immediately below used to
// assert `key: "#42"`/`key: "GH-77"` -- the verbatim matched text, `#`/`GH-`
// prefix intact. That was ITSELF the bug: `WorkItemReference::key`'s own
// doc comment (`crates/issue_trackers/src/lib.rs`) mandates a BARE numeral
// for a GitHub-shaped key (e.g. `"123"`), and `GitHubAdapter::resolve`
// (`crates/issue_trackers/src/github.rs`) does `reference.key.parse::<u64>()`
// with no prefix stripping whatsoever -- so `"#42".parse::<u64>()` always
// failed, meaning `verify_exists = true` against the zero-config default
// GitHub tracker NEVER actually worked for the most common `#N`/`GH-N`
// reference shapes; every PR using them hard-failed the work-item check
// even when the referenced issue genuinely existed and was open. These
// fixtures are updated, not duplicated, to assert the CORRECT bare-numeral
// contract -- identical precedent to Task 4.0/Task 11.0's own "stale
// fixture predates a correctness fix" pattern.
// ---------------------------------------------------------------------------

#[test]
fn extract_work_item_references_hash_number_shape_has_no_cross_project() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "fixes #42");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "42".to_string(),
            cross_project: None,
        }],
        "a plain #NNN reference must strip the leading '#' and carry no \
         cross-project hint -- GitHubAdapter::resolve parses `key` as a \
         bare u64 with no prefix stripping of its own, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_gh_prefixed_shape_has_no_cross_project() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "closes GH-77");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "77".to_string(),
            cross_project: None,
        }],
        "a GH-NNN reference must strip the leading 'GH-' and carry no \
         cross-project hint -- GitHubAdapter::resolve parses `key` as a \
         bare u64 with no prefix stripping of its own, got: {:?}",
        refs
    );
}

// ---------------------------------------------------------------------------
// Task 12 bug-fix — new tests pinned to the exact numerals from the bug
// report ("fixes #777" / "GH-456"), for direct traceability to the
// originally-reported scenario.
// ---------------------------------------------------------------------------

#[test]
fn extract_work_item_references_hash_number_shape_strips_github_prefix_for_reported_bug_777() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "fixes #777");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "777".to_string(),
            cross_project: None,
        }],
        "'fixes #777' must extract key '777' (bare numeral), not '#777' \
         verbatim, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_gh_prefixed_shape_strips_github_prefix_for_reported_bug_456() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "fixes GH-456");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "456".to_string(),
            cross_project: None,
        }],
        "'fixes GH-456' must extract key '456' (bare numeral), not \
         'GH-456' verbatim, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_gh_prefixed_shape_strips_lowercase_gh_prefix() {
    // WORK_ITEM_REGEX is compiled with the `(?i)` flag, so `gh-456` (and
    // any other casing of the `GH-` literal) matches the same alternative
    // as `GH-456` -- the stripping logic must not be case-sensitive only
    // for the exact-uppercase spelling, or it would silently leave a
    // lowercase-cased match prefixed.
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "closes gh-456");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "456".to_string(),
            cross_project: None,
        }],
        "a lowercase 'gh-456' reference must still strip to bare key \
         '456', matching WORK_ITEM_REGEX's own case-insensitive matching \
         of the GH- literal, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_full_github_url_shape_extracts_bare_key_and_cross_project() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(
        &regex,
        "fixes https://github.com/other-org/other-repo/issues/99",
    );

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "99".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "other-org/other-repo".to_string(),
            }),
        }],
        "a full GitHub issue URL must extract the bare issue number as the \
         key and populate cross_project with the owner/repo portion, \
         got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_owner_repo_hash_shape_extracts_bare_key_and_cross_project() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "closes other-org/other-repo#42");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "42".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "other-org/other-repo".to_string(),
            }),
        }],
        "an owner/repo#NNN reference must extract the bare issue number as \
         the key and populate cross_project with the owner/repo portion, \
         got: {:?}",
        refs
    );
}

// ---------------------------------------------------------------------------
// Tier 2 (adversarial) — boundary/regression guards a naive or partial fix
// could miss (stub-killing: a hardcoded `project: "owner/repo"` or a fix
// that dedups on the post-strip bare key rather than the original matched
// text would fail at least one of these)
// ---------------------------------------------------------------------------

#[test]
fn extract_work_item_references_full_github_url_shape_is_case_insensitive_on_scheme_and_host() {
    // WORK_ITEM_REGEX matches the whole pattern case-insensitively ((?i)),
    // including the `https://github.com/`/`/issues/` literals -- the fix
    // must not silently narrow acceptance to lowercase-only URLs.
    let regex = work_item_regex();
    let refs = extract_work_item_references(
        &regex,
        "FIXES HTTPS://GITHUB.COM/Other-Org/Other-Repo/ISSUES/99",
    );

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "99".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "Other-Org/Other-Repo".to_string(),
            }),
        }],
        "a case-varied full GitHub issue URL must still be recognised as \
         cross-project, with owner/repo case preserved verbatim, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_mixed_same_repo_and_cross_repo_same_numeral_do_not_collide() {
    // A same-repo "#42" and a cross-repo "other-org/other-repo#42" both
    // carry the numeral 42, but after stripping the owner/repo prefix they
    // would BOTH derive the bare key "42" -- deduplication must happen on
    // the ORIGINAL matched text, never on the post-strip bare key, or these
    // two semantically distinct references would collapse into one.
    let regex = work_item_regex();
    let refs = extract_work_item_references(&regex, "fixes #42, closes other-org/other-repo#42");

    assert_eq!(
        refs.len(),
        2,
        "a same-repo #42 and a cross-repo other-org/other-repo#42 must \
         remain two DISTINCT extracted references, got: {:?}",
        refs
    );
    assert!(
        refs.contains(&WorkItemReference {
            key: "42".to_string(),
            cross_project: None,
        }),
        "the same-repo reference must be extracted with its '#' prefix \
         stripped to the bare numeral key '42' (Task 12 bug-fix), got: {:?}",
        refs
    );
    assert!(
        refs.contains(&WorkItemReference {
            key: "42".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "other-org/other-repo".to_string(),
            }),
        }),
        "the cross-repo reference must be extracted with its hint, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_duplicate_cross_project_reference_text_dedups_to_one() {
    let regex = work_item_regex();
    let refs = extract_work_item_references(
        &regex,
        "fixes other-org/other-repo#42. Also closes other-org/other-repo#42 again.",
    );

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "42".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "other-org/other-repo".to_string(),
            }),
        }],
        "an identical cross-project reference text appearing twice must \
         still dedup to exactly one extracted WorkItemReference, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_group_less_custom_pattern_still_has_no_cross_project() {
    // Regression guard for the group-less fallback path (group 0): a
    // custom operator pattern with no capture groups must still report
    // cross_project: None and use the whole match verbatim. Unlike the
    // tests above, this one already passes against the pre-fix
    // implementation too -- it guards against a future regression, not
    // the current gap.
    let regex = crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(r"(?i)PROJ-\d+")
        .expect("pattern must compile");
    let refs = extract_work_item_references(&regex, "See PROJ-42 for details");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "PROJ-42".to_string(),
            cross_project: None,
        }],
        "a group-less custom pattern must fall back to the whole match as \
         the key, with no cross-project hint, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_custom_pattern_resembling_a_github_shape_is_not_stripped() {
    // Design-scope guard: the stripping fix must be triggered by the
    // SHAPE of the already-isolated matched text (exactly `#\d+` or,
    // case-insensitively, `GH-\d+`, both anchored start-to-end), never by
    // which TrackerKind is configured. A custom operator pattern whose own
    // capture happens to look GitHub-shaped (e.g. an operator who, oddly,
    // configures `#\d+` as their OWN custom pattern for a non-GitHub
    // tracker) still gets the same bare-numeral treatment -- there is no
    // way, and no need, to distinguish "the built-in WORK_ITEM_REGEX's own
    // #N alternative" from "a custom pattern that happens to produce
    // identical captured text". This is intentional: a bare `#N`/`GH-N`
    // shaped capture is unambiguous regardless of source.
    let regex = crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(r"(?i)#\d+")
        .expect("pattern must compile");
    let refs = extract_work_item_references(&regex, "See #42 for details");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "42".to_string(),
            cross_project: None,
        }],
        "a group-less custom pattern whose own capture happens to be \
         shaped exactly like the built-in #N alternative is still \
         stripped to its bare numeral -- the fix is shape-driven, not \
         tracker-kind-driven, got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_custom_jira_shaped_pattern_is_never_stripped() {
    // Companion negative case: a genuinely Jira-shaped custom pattern
    // capture ("PROJ-789") does not start with '#' and does not start
    // with the literal "GH-" (case-insensitively), so it can never be
    // misclassified by the new bare-numeral fallback -- it keeps falling
    // through to the pre-existing group-0 verbatim fallback, unchanged.
    let regex = crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(r"(?i)PROJ-\d+")
        .expect("pattern must compile");
    let refs = extract_work_item_references(&regex, "See PROJ-789 for details");

    assert_eq!(
        refs,
        vec![WorkItemReference {
            key: "PROJ-789".to_string(),
            cross_project: None,
        }],
        "a Jira-native-shaped custom pattern capture must never be \
         stripped -- it does not match either bare-numeral shape, \
         got: {:?}",
        refs
    );
}

#[test]
fn extract_work_item_references_all_four_work_item_regex_shapes_in_one_body_are_each_correctly_keyed(
) {
    // Strong regression guard for task item 2: exercises all FOUR
    // WORK_ITEM_REGEX alternatives in a single PR body and asserts each
    // one's derived key/cross_project pair independently -- a partial fix
    // that only handles the bare #N/GH-N shapes (or that accidentally
    // regresses the two already-fixed cross-project shapes) would fail at
    // least one of these four assertions.
    let regex = work_item_regex();
    let body = "fixes #1, closes GH-2, references https://github.com/org-a/repo-a/issues/3, relates to org-b/repo-b#4";
    let refs = extract_work_item_references(&regex, body);

    assert_eq!(
        refs.len(),
        4,
        "expected exactly 4 distinct references, got: {:?}",
        refs
    );

    assert!(
        refs.contains(&WorkItemReference {
            key: "1".to_string(),
            cross_project: None,
        }),
        "the bare #1 shape must extract key '1' with no cross-project hint, got: {:?}",
        refs
    );
    assert!(
        refs.contains(&WorkItemReference {
            key: "2".to_string(),
            cross_project: None,
        }),
        "the GH-2 shape must extract key '2' with no cross-project hint, got: {:?}",
        refs
    );
    assert!(
        refs.contains(&WorkItemReference {
            key: "3".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "org-a/repo-a".to_string(),
            }),
        }),
        "the full GitHub URL shape must extract key '3' with cross_project \
         'org-a/repo-a', got: {:?}",
        refs
    );
    assert!(
        refs.contains(&WorkItemReference {
            key: "4".to_string(),
            cross_project: Some(CrossProjectHint {
                project: "org-b/repo-b".to_string(),
            }),
        }),
        "the owner/repo#N shape must extract key '4' with cross_project \
         'org-b/repo-b', got: {:?}",
        refs
    );
}

// ---------------------------------------------------------------------------
// Task 12 bug-fix — adversarial boundary tests directly on
// `parse_cross_project_shape`'s new bare-numeral fallback (the third
// branch, reached only when neither the full-GitHub-URL nor the
// owner/repo#N shape matched). These are stub-killers against a naive fix
// that strips ANY leading '#'/'GH-' regardless of what follows, or that
// fails to anchor the match to the WHOLE input text.
// ---------------------------------------------------------------------------

#[test]
fn parse_cross_project_shape_strips_bare_hash_number_shape_to_bare_numeral() {
    let (hint, bare_key) = parse_cross_project_shape("#777");

    assert_eq!(
        hint, None,
        "a bare #N shape must never produce a cross-project hint"
    );
    assert_eq!(
        bare_key, "777",
        "a bare #N shape must strip the leading '#', leaving only the digits"
    );
}

#[test]
fn parse_cross_project_shape_strips_bare_gh_prefixed_shape_to_bare_numeral() {
    let (hint, bare_key) = parse_cross_project_shape("GH-456");

    assert_eq!(
        hint, None,
        "a bare GH-N shape must never produce a cross-project hint"
    );
    assert_eq!(
        bare_key, "456",
        "a bare GH-N shape must strip the leading 'GH-', leaving only the digits"
    );
}

#[test]
fn parse_cross_project_shape_strips_bare_gh_prefixed_shape_case_insensitively() {
    // Mirrors WORK_ITEM_REGEX's own `(?i)` flag: "gh-", "Gh-", "gH-" must
    // all be recognised, not just the exact-uppercase "GH-" spelling.
    for variant in ["gh-456", "Gh-456", "gH-456", "GH-456"] {
        let (hint, bare_key) = parse_cross_project_shape(variant);
        assert_eq!(
            hint, None,
            "case variant {variant:?} of the GH- prefix must never produce a cross-project hint"
        );
        assert_eq!(
            bare_key, "456",
            "case variant {variant:?} of the GH- prefix must still strip to the bare numeral"
        );
    }
}

#[test]
fn parse_cross_project_shape_rejects_hash_shape_with_non_digit_suffix() {
    // Stub-killer: a naive `text.strip_prefix('#')` with no further
    // validation would wrongly strip "#12a" to "12a" -- but "#12a" is not
    // one of WORK_ITEM_REGEX's shapes at all (its #\d+ alternative cannot
    // match a trailing non-digit), so this must fall through to the
    // verbatim fallback unchanged.
    let text = "#12a";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "a '#' followed by a non-all-digit suffix must be returned \
         verbatim, not partially stripped, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_gh_prefix_shape_with_non_digit_suffix() {
    let text = "GH-12x";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "a 'GH-' followed by a non-all-digit suffix must be returned \
         verbatim, not partially stripped, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_bare_hash_with_no_digits() {
    let text = "#";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "a lone '#' with no digits at all must be returned verbatim, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_gh_prefix_with_no_digits() {
    let text = "GH-";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "a lone 'GH-' with no digits at all must be returned verbatim, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_near_miss_gh_prefix_with_extra_leading_character() {
    // Anchoring guard: the GH- shape match must require the WHOLE text to
    // start with exactly "GH-" (case-insensitively) -- a near-miss like
    // "XGH-456" (an extra leading character) must not be mistaken for it.
    let text = "XGH-456";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "text with an extra leading character before 'GH-' must never be \
         treated as the bare GH-N shape, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_does_not_strip_an_arbitrarily_large_numeral_text() {
    // This function operates purely on text shape, not numeric range --
    // whether the resulting bare key later parses as a valid u64 is
    // GitHubAdapter::resolve's own concern (Err(RequestFailed) on
    // overflow), not this function's. An oversized numeral must still be
    // stripped of its '#' prefix.
    let text = "#99999999999999999999999999";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(bare_key, "99999999999999999999999999");
}

#[test]
fn parse_cross_project_shape_never_panics_on_multibyte_text_immediately_after_gh_prefix_candidate()
{
    // Stub-killer for a byte-slicing implementation hazard: a naive
    // `&text[..3]` (direct index slicing, mirroring the UTF-8-unsafe
    // mistake `parse_full_github_url_shape` already defends against with
    // `text.get(..PREFIX.len())?`) would PANIC here, because byte index 3
    // lands inside the 4-byte UTF-8 encoding of the emoji, not on a char
    // boundary. Must return a value, never panic.
    let text = "GH\u{1F600}42"; // "GH" + U+1F600 (4 bytes) + "42"
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "non-ASCII text immediately after a 'GH' prefix candidate must \
         fall through to the verbatim fallback, never panic, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_never_panics_on_non_ascii_digits_after_hash() {
    // Stub-killer: a naive digit check using a locale-aware or
    // Unicode-digit predicate (e.g. `char::is_numeric()` instead of
    // `char::is_ascii_digit()`) would wrongly accept non-ASCII numerals
    // (e.g. Arabic-Indic digits) as a valid bare-numeral shape. The result
    // must never panic regardless, and must not be misclassified as a
    // valid bare-numeral shape unless every character is an ASCII digit.
    let text = "#\u{0664}\u{0665}"; // '#' followed by Arabic-Indic digits 4, 5
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(hint, None);
    assert_eq!(
        bare_key, text,
        "non-ASCII numeral characters after '#' must never be treated as \
         the bare #N shape, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_regression_owner_repo_hash_shape_still_produces_hint_after_fix() {
    // Regression guard (task item 2): the pre-existing owner/repo#N
    // cross-project shape must still produce its hint + bare key exactly
    // as before -- the new bare-numeral fallback is reached ONLY when
    // both `parse_full_github_url_shape` and `parse_owner_repo_hash_shape`
    // already returned `None`, so it must never shadow this shape.
    let (hint, bare_key) = parse_cross_project_shape("other-org/other-repo#42");

    assert_eq!(
        hint,
        Some(CrossProjectHint {
            project: "other-org/other-repo".to_string(),
        })
    );
    assert_eq!(bare_key, "42");
}

#[test]
fn parse_cross_project_shape_regression_full_github_url_shape_still_produces_hint_after_fix() {
    // Regression guard (task item 2), full-URL variant of the test above.
    let (hint, bare_key) =
        parse_cross_project_shape("https://github.com/other-org/other-repo/issues/42");

    assert_eq!(
        hint,
        Some(CrossProjectHint {
            project: "other-org/other-repo".to_string(),
        })
    );
    assert_eq!(bare_key, "42");
}

// ---------------------------------------------------------------------------
// Tier 2 continued — `build_cross_project_hint` validation-boundary gaps
// (mutation-audit kills, Task 11.0 QA pass)
//
// `build_cross_project_hint`'s guard is
// `if owner.is_empty() || repo.is_empty() || repo.contains('/') { return None; }`.
// `cargo-mutants` found both `||` operators in that guard survive with
// `&&` substituted, because the property test at
// `prop_any_produced_hint_satisfies_the_owner_repo_and_digit_key_invariant`
// below relies on an unconstrained `".{0,80}"` generator that is
// vanishingly unlikely to ever randomly construct the exact
// empty-owner-but-valid-repo or extra-slash-in-repo shapes needed to
// trigger the gap. These four tests pin down concrete, deterministic
// inputs for each boundary — the same class of bug Task 4.0's
// `project_path` validator had (empty-segment / embedded-slash escaping
// validation).
// ---------------------------------------------------------------------------

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_empty_owner() {
    // Kills: `replace || with && in build_cross_project_hint` at the FIRST
    // `||` (between `owner.is_empty()` and `repo.is_empty()`). With `&&`
    // substituted, `owner.is_empty() && repo.is_empty()` is false whenever
    // only owner is empty, so the mutant would wrongly accept this shape
    // and build `CrossProjectHint { project: "/goodrepo" }`.
    let text = "/goodrepo#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token with an EMPTY owner segment must \
         never produce a cross-project hint, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_full_github_url_shape_with_empty_owner() {
    // Same boundary as above, exercised through the full-GitHub-URL
    // caller of `build_cross_project_hint` rather than the short
    // owner/repo#N caller, since the mutant lives in the shared helper
    // both delegate to.
    let text = "https://github.com//goodrepo/issues/5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "a full GitHub issue URL with an EMPTY owner segment (a doubled \
         slash after the host) must never produce a cross-project hint, \
         got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_extra_slash_in_repo() {
    // Kills: `replace || with && in build_cross_project_hint` at the
    // SECOND `||` (between `repo.is_empty()` and `repo.contains('/')`).
    // With `&&` substituted, `repo.is_empty() && repo.contains('/')` is
    // false whenever repo is non-empty (which it always is if it contains
    // a '/'), collapsing the guard to just `owner.is_empty()` -- so the
    // mutant would wrongly accept a repo segment carrying a second `/` and
    // build a `CrossProjectHint` whose `project` string embeds two
    // slashes instead of exactly one.
    let text = "owner/sub/repo#9";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token whose repo segment itself contains \
         an embedded '/' must never produce a cross-project hint (the \
         shape is ambiguous), got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_full_github_url_shape_with_extra_slash_in_repo() {
    // Same boundary as above, exercised through the full-GitHub-URL
    // caller rather than the short owner/repo#N caller.
    let text = "https://github.com/owner/sub/repo/issues/9";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "a full GitHub issue URL whose repo segment contains an embedded \
         '/' must never produce a cross-project hint (the shape is \
         ambiguous), got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

// ---------------------------------------------------------------------------
// Tier 3 (property-based) — invariants over `parse_cross_project_shape`,
// the shared helper underlying both `extract_closing_issue_reference`
// (already shipped) and `extract_work_item_references` (Task 11.2's fix)
// ---------------------------------------------------------------------------

proptest! {
    /// Never panics, for any input whatsoever (including non-ASCII text and
    /// strings that happen to contain stray `#`/`/` characters in odd
    /// positions) -- the only property that genuinely must hold
    /// unconditionally for a function consuming attacker/operator-influenced
    /// PR body text.
    #[test]
    fn prop_parse_cross_project_shape_never_panics(text in ".*") {
        let _ = parse_cross_project_shape(&text);
    }

    /// Any text containing no `#` at all can never classify as a
    /// cross-project shape (both recognised shapes require a `#` --
    /// `owner/repo#N` directly, and the full-URL shape only via its
    /// `/issues/{n}` suffix, which also requires digits reachable only
    /// through the URL branch, itself unreachable without the literal
    /// `https://github.com/` prefix). Restricting the alphabet keeps this
    /// property from being swamped by the (irrelevant, covered separately)
    /// full-GitHub-URL shape.
    #[test]
    fn prop_no_hash_character_never_produces_a_cross_project_hint(
        text in "[a-zA-Z0-9_./-]{0,40}"
    ) {
        prop_assume!(!text.contains('#'));
        let (hint, bare_key) = parse_cross_project_shape(&text);
        prop_assert_eq!(hint, None);
        prop_assert_eq!(bare_key, text.as_str());
    }

    /// Whenever a `#`-containing token does NOT have a `/` before the first
    /// `#`, no cross-project hint is ever produced (it cannot possibly be
    /// `owner/repo#N`-shaped, and is too short/different to be the
    /// full-URL shape either, which this restricted alphabet excludes by
    /// construction since it has no `:`). `before` is constrained
    /// non-empty here -- Task 12 bug-fix carve-out: when `before` is EMPTY,
    /// `text` is exactly the bare `#N` shape (`"#" + digits`), which the
    /// Task 12 fix now DOES strip (`bare_key` becomes `digits`, not the
    /// verbatim `text`) -- that exact case is covered on its own by
    /// `prop_bare_hash_number_shape_always_strips_to_digits` below, so it
    /// is deliberately excluded from this property rather than silently
    /// weakening this one's assertion.
    #[test]
    fn prop_hash_without_preceding_slash_never_produces_a_cross_project_hint(
        before in "[a-zA-Z0-9_-]{1,20}",
        digits in "[0-9]{1,10}"
    ) {
        let text = format!("{before}#{digits}");
        let (hint, bare_key) = parse_cross_project_shape(&text);
        prop_assert_eq!(hint, None);
        prop_assert_eq!(bare_key, text.as_str());
    }

    /// Task 12 bug-fix invariant: for ANY run of 1+ digits, the bare `#N`
    /// shape (exactly `"#" + digits`, nothing else) always strips to the
    /// bare digit string, with no cross-project hint -- the fix must hold
    /// across the full digit-length range, not just the specific numerals
    /// pinned by the unit tests above.
    #[test]
    fn prop_bare_hash_number_shape_always_strips_to_digits(digits in "[0-9]{1,18}") {
        let text = format!("#{digits}");
        let (hint, bare_key) = parse_cross_project_shape(&text);
        prop_assert_eq!(hint, None);
        prop_assert_eq!(bare_key, digits.as_str());
    }

    /// Task 12 bug-fix invariant, `GH-N` variant: holds across the full
    /// digit-length range AND across every ASCII casing of the `GH-`
    /// literal, mirroring WORK_ITEM_REGEX's own `(?i)` flag.
    #[test]
    fn prop_bare_gh_prefixed_shape_always_strips_to_digits_case_insensitively(
        digits in "[0-9]{1,18}",
        use_lowercase_g in proptest::bool::ANY,
        use_lowercase_h in proptest::bool::ANY,
    ) {
        let g = if use_lowercase_g { 'g' } else { 'G' };
        let h = if use_lowercase_h { 'h' } else { 'H' };
        let text = format!("{g}{h}-{digits}");
        let (hint, bare_key) = parse_cross_project_shape(&text);
        prop_assert_eq!(hint, None);
        prop_assert_eq!(bare_key, digits.as_str());
    }

    /// Whenever `owner/repo#N`-shaped text IS recognised (both `owner` and
    /// `repo` restricted to a non-empty, slash-free alphabet, `N` one or
    /// more digits), the returned hint's `project` is always exactly
    /// `"owner/repo"` and the returned bare key is always exactly `"N"` --
    /// the shape is never misclassified, truncated, or rearranged.
    #[test]
    fn prop_owner_repo_hash_shape_always_round_trips_exactly(
        owner in "[a-zA-Z0-9_-]{1,15}",
        repo in "[a-zA-Z0-9_-]{1,15}",
        digits in "[0-9]{1,10}"
    ) {
        let text = format!("{owner}/{repo}#{digits}");
        let (hint, bare_key) = parse_cross_project_shape(&text);

        prop_assert_eq!(
            hint,
            Some(CrossProjectHint {
                project: format!("{owner}/{repo}"),
            })
        );
        prop_assert_eq!(bare_key, digits.as_str());
    }

    /// Whenever a hint IS produced (for any input whatsoever, not just the
    /// constructed-to-match generators above), its invariants always hold:
    /// `project` contains exactly one `/` separating two non-empty
    /// segments, and the paired bare key is non-empty and all-ASCII-digit.
    /// This is the cross-cutting invariant `GitHubAdapter::split_owner_repo`
    /// and `reference.key.parse::<u64>()` both depend on downstream.
    #[test]
    fn prop_any_produced_hint_satisfies_the_owner_repo_and_digit_key_invariant(text in ".{0,80}") {
        let (hint, bare_key) = parse_cross_project_shape(&text);
        if let Some(hint) = hint {
            let slash_count = hint.project.matches('/').count();
            prop_assert_eq!(slash_count, 1, "project {:?} must contain exactly one '/'", hint.project);
            let (owner, repo) = hint.project.split_once('/').unwrap();
            prop_assert!(!owner.is_empty(), "owner segment must be non-empty in {:?}", hint.project);
            prop_assert!(!repo.is_empty(), "repo segment must be non-empty in {:?}", hint.project);
            prop_assert!(!bare_key.is_empty(), "bare key must be non-empty whenever a hint is produced");
            prop_assert!(
                bare_key.chars().all(|c| c.is_ascii_digit()),
                "bare key {:?} must be all ASCII digits whenever a hint is produced",
                bare_key
            );
        }
    }
}

// ===========================================================================
// Security Reviewer finding (Task 11.0 audit) — confused-deputy /
// in-host request-redirection via a `.`/`..` dot-segment used as a WHOLE
// `owner`/`repo` segment in a cross-project reference.
//
// `build_cross_project_hint`'s guard is exactly:
// `if owner.is_empty() || repo.is_empty() || repo.contains('/') { return None; }`
// It never rejects a segment that is EXACTLY `.` or `..` — only emptiness
// and an embedded `/` are checked. A PR body containing
// `"fixes https://github.com/../../issues/5"` (full-URL shape) or
// `"fixes ../..#5"` (owner/repo#N shape) therefore currently produces a
// non-`None` `CrossProjectHint { project: "../.." }`, which flows unchanged
// into `GitHubAdapter::resolve` -> `split_owner_repo` ->
// `github_bot_sdk`'s `issues().get(owner, repo, n)` ->
// `format!("/repos/{}/{}/issues/{}", owner, repo, n)` ->
// `InstallationClient::prepare_request`'s `format!("{}/{}", base, path)` ->
// a fresh `reqwest::Url::parse` call that RFC3986-normalises the resulting
// string, consuming BOTH the literal `repos` segment and the `../..`
// components — empirically confirmed to normalise to
// `https://api.github.com/issues/5` — redirecting the bot's own
// authenticated GitHub App installation-token request to a different API
// endpoint than `/repos/{owner}/{repo}/issues/{n}`, driven entirely by
// untrusted PR-body text from any contributor who can open a PR.
//
// These tests pin the CURRENT, vulnerable behaviour down to RED assertions
// expecting the FIXED (rejecting) contract. They follow the exact "no hint
// produced -> `(None, original_text)`" signal shape `build_cross_project_hint`'s
// own existing empty-segment/extra-slash rejections already use (see the
// `parse_cross_project_shape_rejects_*` tests above) — a malformed
// cross-project shape falls back to treating the whole matched text as a
// plain, non-cross-project key rather than ever being misclassified as a
// valid (but malicious) `CrossProjectHint`.
//
// They currently FAIL against the vulnerable implementation, which instead
// produces `Some(CrossProjectHint { project: "../.." })` (or similar) and a
// stripped bare key.
// ===========================================================================

#[test]
fn parse_cross_project_shape_rejects_full_github_url_shape_with_double_dot_owner_and_repo() {
    // Kills the exact confirmed exploit chain: `../../issues/5` after the
    // `https://github.com/` prefix currently parses as owner=".." repo=".."
    // with no rejection anywhere in `build_cross_project_hint`.
    let text = "https://github.com/../../issues/5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "a full GitHub issue URL whose owner AND repo segments are both the \
         dot-segment '..' must never produce a cross-project hint -- \
         accepting it lets attacker-controlled PR body text redirect the \
         bot's own authenticated GitHub API request via RFC3986 \
         dot-segment normalisation (confused-deputy vulnerability), got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_double_dot_owner_and_repo() {
    let text = "../..#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token whose owner AND repo segments are both \
         the dot-segment '..' must never produce a cross-project hint, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_trailing_double_dot_repo() {
    // Trailing `..`: a legitimate-looking owner paired with a dot-segment repo.
    let text = "group/..#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token whose repo segment alone is the \
         dot-segment '..' must never produce a cross-project hint, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_leading_double_dot_owner() {
    // Leading `..`: a dot-segment owner paired with a legitimate-looking repo.
    let text = "../group#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token whose owner segment alone is the \
         dot-segment '..' must never produce a cross-project hint, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_single_dot_owner_segment() {
    // The single-dot form `.` is the other half of the Security Reviewer's
    // finding ("does NOT reject a segment that is exactly `.` or `..`") --
    // a fix that special-cases only `..` and forgets the single-dot form
    // would still pass the four tests above while remaining exploitable
    // (RFC3986 normalisation collapses a bare `.` segment too).
    let text = "./group#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token whose owner segment alone is the \
         dot-segment '.' must never produce a cross-project hint, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_rejects_owner_repo_hash_shape_with_single_dot_repo_segment() {
    let text = "group/.#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint, None,
        "an owner/repo#N-shaped token whose repo segment alone is the \
         dot-segment '.' must never produce a cross-project hint, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, text,
        "when no hint is produced, the verbatim input text must be \
         returned unmodified as the fallback key, got: {:?}",
        bare_key
    );
}

#[test]
fn parse_cross_project_shape_accepts_literal_dot_within_segment_not_whole_segment() {
    // Don't overcorrect: a literal '.' used WITHIN a segment name (not as
    // the entire segment) is a legitimate, pre-existing owner/repo naming
    // convention (e.g. "my.org", "my.repo") already exercised by
    // `test_parse_cross_project_reference_matches_checks_rs_charset_dot_and_dash`
    // in the issue_trackers crate, and must still be accepted by the fix.
    let text = "my.org/my.repo#5";
    let (hint, bare_key) = parse_cross_project_shape(text);

    assert_eq!(
        hint,
        Some(CrossProjectHint {
            project: "my.org/my.repo".to_string(),
        }),
        "a literal '.' used WITHIN a segment name, as opposed to being the \
         WHOLE segment, must still be accepted as a valid cross-project \
         hint -- the dot-segment-traversal fix must reject '.'/'..' only \
         when they constitute an ENTIRE owner or repo segment, got: {:?}",
        hint
    );
    assert_eq!(
        bare_key, "5",
        "the bare issue-number key must still be extracted correctly for \
         a legitimately-dotted owner/repo pair, got: {:?}",
        bare_key
    );
}
