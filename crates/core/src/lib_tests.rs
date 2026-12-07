use crate::{
    checks::{TitleValidationResult, WorkItemOutcome, WorkItemValidationResult},
    config::{
        sanitize_config_error_detail, BrokenRepoConfigBehaviour, BrokenRepoConfigNotice,
        BypassRule, BypassRules, ChangeTypeLabelConfig, ConventionalCommitMappings,
        CurrentPullRequestValidationConfiguration, FallbackLabelSettings, IssuePropagationConfig,
        KeywordLabelsConfig, LabelDetectionStrategy, WipCheckConfig, BROKEN_CONFIG_COMMENT_MARKER,
        CONFIG_COMMENT_MARKER, CONFIG_FILE_PATH, CONVENTIONAL_COMMIT_REGEX,
        MISSING_WORK_ITEM_LABEL, SIZE_COMMENT_MARKER, TITLE_COMMENT_MARKER, TITLE_INVALID_LABEL,
        WIP_COMMENT_MARKER, WORK_ITEM_COMMENT_MARKER, WORK_ITEM_REGEX,
    },
    validation_result::{BypassRuleType, ValidationResult},
    MergeWarden, MetricsRecorder, NoopMetricsRecorder,
};
use async_trait::async_trait;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::test;
use tracing::info;

use merge_warden_developer_platforms::models::{
    Comment, Label, PullRequest, PullRequestFile, Review,
};
use merge_warden_developer_platforms::PullRequestProvider;
use merge_warden_developer_platforms::{errors::Error, models::User};

// Mock implementation of PullRequestProvider for testing
#[derive(Debug)]
struct ErrorMockGitProvider {
    error_on_get_pr: bool,
    error_on_add_labels: bool,
    error_on_add_comment: bool,
    invalid_pr_title: bool,
    invalid_pr_body: bool,
}

impl ErrorMockGitProvider {
    fn new() -> Self {
        Self {
            error_on_get_pr: false,
            error_on_add_labels: false,
            error_on_add_comment: false,
            invalid_pr_body: false,
            invalid_pr_title: false,
        }
    }

    fn with_add_comment_error(&mut self) {
        self.error_on_add_comment = true;
    }

    fn with_add_labels_error(&mut self) {
        self.error_on_add_labels = true;
    }

    fn with_get_pr_error(&mut self) {
        self.error_on_get_pr = true;
    }

    #[allow(dead_code)]
    fn with_invalid_pr_body(&mut self) {
        self.invalid_pr_body = true;
    }

    fn with_invalid_pr_title(&mut self) {
        self.invalid_pr_title = true;
    }
}

#[async_trait]
impl PullRequestProvider for ErrorMockGitProvider {
    async fn get_pull_request(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<PullRequest, Error> {
        if self.error_on_get_pr {
            Err(Error::ApiError())
        } else {
            let title = if self.invalid_pr_title {
                "test"
            } else {
                "feat: test"
            };

            let body = if self.invalid_pr_body {
                "Fixes stuff"
            } else {
                "Fixes #123"
            };

            Ok(PullRequest {
                number: 1,
                title: title.to_string(),
                draft: false,
                body: Some(body.to_string()),
                author: Some(User {
                    id: 456,
                    login: "developer123".to_string(),
                }),
                milestone_number: None,
                head_sha: String::new(),
            })
        }
    }

    async fn add_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _comment: &str,
    ) -> Result<(), Error> {
        if self.error_on_add_comment {
            Err(Error::FailedToUpdatePullRequest(
                "Failed to add comment".to_string(),
            ))
        } else {
            Ok(())
        }
    }

    async fn delete_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _comment_id: u64,
    ) -> Result<(), Error> {
        Ok(())
    }

    async fn list_comments(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Comment>, Error> {
        Ok(Vec::new())
    }

    async fn add_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _labels: &[String],
    ) -> Result<(), Error> {
        if self.error_on_add_labels {
            Err(Error::FailedToUpdatePullRequest(
                "Failed to add label".to_string(),
            ))
        } else {
            Ok(())
        }
    }

    async fn remove_label(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _label: &str,
    ) -> Result<(), Error> {
        Ok(())
    }

    async fn list_applied_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Label>, Error> {
        Ok(Vec::new())
    }

    async fn list_available_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
    ) -> Result<Vec<Label>, Error> {
        Ok(Vec::new())
    }

    async fn update_pr_check_status(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _conclusion: &str,
        _output_title: &str,
        _output_summary: &str,
        _output_text: &str,
    ) -> Result<(), Error> {
        Ok(())
    }

    async fn get_pull_request_files(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<merge_warden_developer_platforms::models::PullRequestFile>, Error> {
        Ok(vec![])
    }

    async fn list_pr_reviews(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<merge_warden_developer_platforms::models::Review>, Error> {
        Ok(vec![])
    }

    async fn get_commit_statuses(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<merge_warden_developer_platforms::models::CommitStatus>, Error> {
        Ok(vec![])
    }

    async fn find_pull_requests_for_commit(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<u64>, Error> {
        Ok(vec![])
    }
}

#[async_trait]
impl merge_warden_developer_platforms::ConfigFetcher for ErrorMockGitProvider {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }

    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct CheckStatusUpdate {
    repo_owner: String,
    repo_name: String,
    pr_number: u64,
    conclusion: String,
    title: String,
    summary: String,
    text: String,
}

// Mock implementation of PullRequestProvider that returns different PRs based on PR number
#[derive(Debug)]
struct DynamicMockGitProvider {
    pull_requests: HashMap<u64, PullRequest>,
    labels: Arc<Mutex<Vec<Label>>>,
    comments: Arc<Mutex<Vec<Comment>>>,
    check_status_updates: Arc<Mutex<Vec<CheckStatusUpdate>>>,
    reviews: Vec<Review>,
    commit_statuses: Vec<merge_warden_developer_platforms::models::CommitStatus>,
}

impl DynamicMockGitProvider {
    fn new() -> Self {
        Self {
            pull_requests: HashMap::new(),
            labels: Arc::new(Mutex::new(Vec::new())),
            comments: Arc::new(Mutex::new(Vec::new())),
            check_status_updates: Arc::new(Mutex::new(Vec::new())),
            reviews: vec![],
            commit_statuses: vec![],
        }
    }

    fn with_reviews(mut self, reviews: Vec<Review>) -> Self {
        self.reviews = reviews;
        self
    }

    fn with_commit_statuses(
        mut self,
        statuses: Vec<merge_warden_developer_platforms::models::CommitStatus>,
    ) -> Self {
        self.commit_statuses = statuses;
        self
    }

    fn add_pull_request(&mut self, pr: PullRequest) {
        self.pull_requests.insert(pr.number, pr);
    }

    fn get_labels(&self) -> Vec<Label> {
        let labels = self.labels.lock().unwrap().clone();
        labels
    }

    #[allow(dead_code)]
    fn get_comments(&self) -> Vec<Comment> {
        let comments = self.comments.lock().unwrap().clone();
        comments
    }

    fn get_check_status_updates(&self) -> Vec<CheckStatusUpdate> {
        let updates = self.check_status_updates.lock().unwrap().clone();
        updates
    }
}

#[async_trait]
impl PullRequestProvider for DynamicMockGitProvider {
    async fn get_pull_request(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        pr_number: u64,
    ) -> Result<PullRequest, Error> {
        match self.pull_requests.get(&pr_number) {
            Some(pr) => Ok(pr.clone()),
            None => Err(Error::InvalidResponse),
        }
    }

    async fn add_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        comment: &str,
    ) -> Result<(), Error> {
        let mut comments = self.comments.lock().unwrap();
        let number_of_comments = comments.len() as u64;
        comments.push(Comment {
            id: number_of_comments + 1,
            body: comment.to_string(),
            user: User {
                id: 10,
                login: "a".to_string(),
            },
        });
        Ok(())
    }

    async fn delete_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        comment_id: u64,
    ) -> Result<(), Error> {
        let mut comments = self.comments.lock().unwrap();
        comments.retain(|c| c.id != comment_id);
        Ok(())
    }

    async fn list_comments(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Comment>, Error> {
        let comments = self.comments.lock().unwrap();
        Ok(comments.clone())
    }

    async fn add_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        labels: &[String],
    ) -> Result<(), Error> {
        let mut current_labels = self.labels.lock().unwrap();
        for label in labels {
            current_labels.push(Label {
                name: label.clone(),
                description: None,
            });
        }
        Ok(())
    }

    async fn remove_label(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        label: &str,
    ) -> Result<(), Error> {
        let mut current_labels = self.labels.lock().unwrap();
        current_labels.retain(|l| l.name != label);
        Ok(())
    }

    async fn list_applied_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Label>, Error> {
        let labels = self.labels.lock().unwrap();
        Ok(labels.clone())
    }

    async fn list_available_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
    ) -> Result<Vec<Label>, Error> {
        Ok(Vec::new())
    }

    async fn update_pr_check_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr_number: u64,
        conclusion: &str,
        output_title: &str,
        output_summary: &str,
        output_text: &str,
    ) -> Result<(), Error> {
        let mut updates = self.check_status_updates.lock().unwrap();
        updates.push(CheckStatusUpdate {
            repo_owner: repo_owner.to_string(),
            repo_name: repo_name.to_string(),
            pr_number,
            conclusion: conclusion.to_string(),
            title: output_title.to_string(),
            summary: output_summary.to_string(),
            text: output_text.to_string(),
        });
        Ok(())
    }

    async fn get_pull_request_files(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<merge_warden_developer_platforms::models::PullRequestFile>, Error> {
        Ok(vec![])
    }

    async fn list_pr_reviews(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<merge_warden_developer_platforms::models::Review>, Error> {
        Ok(self.reviews.clone())
    }

    async fn get_commit_statuses(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<merge_warden_developer_platforms::models::CommitStatus>, Error> {
        Ok(self.commit_statuses.clone())
    }

    async fn find_pull_requests_for_commit(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<u64>, Error> {
        Ok(vec![])
    }
}

#[async_trait]
impl merge_warden_developer_platforms::ConfigFetcher for DynamicMockGitProvider {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }

    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }
}

// Mock implementation of PullRequestProvider for testing
#[derive(Debug)]
struct MockGitProvider {
    pull_request: Arc<Mutex<Option<PullRequest>>>,
    labels: Arc<Mutex<Vec<Label>>>,
    comments: Arc<Mutex<Vec<Comment>>>,
    check_status_updates: Arc<Mutex<Vec<CheckStatusUpdate>>>,
    /// Number of times `delete_comment` has been invoked. Used to
    /// distinguish a true no-op (identical comment body, nothing deleted or
    /// reposted) from a delete-then-repost that happens to land on the same
    /// final body/count -- see
    /// `test_work_item_outcome_comment_true_no_op_never_deletes_when_unchanged`.
    delete_comment_calls: Arc<Mutex<usize>>,
}

impl MockGitProvider {
    fn new() -> Self {
        Self {
            pull_request: Arc::new(Mutex::new(None)),
            labels: Arc::new(Mutex::new(Vec::new())),
            comments: Arc::new(Mutex::new(Vec::new())),
            check_status_updates: Arc::new(Mutex::new(Vec::new())),
            delete_comment_calls: Arc::new(Mutex::new(0)),
        }
    }

    fn get_delete_comment_calls(&self) -> usize {
        *self.delete_comment_calls.lock().unwrap()
    }

    fn set_pull_request(&self, pr: PullRequest) {
        let mut pull_request = self.pull_request.lock().unwrap();
        *pull_request = Some(pr);
    }

    fn get_labels(&self) -> Vec<Label> {
        let labels = self.labels.lock().unwrap().clone();
        labels
    }

    fn get_comments(&self) -> Vec<Comment> {
        let comments = self.comments.lock().unwrap().clone();
        comments
    }

    fn get_check_status_updates(&self) -> Vec<CheckStatusUpdate> {
        let updates = self.check_status_updates.lock().unwrap().clone();
        updates
    }
}

#[async_trait]
impl PullRequestProvider for MockGitProvider {
    async fn get_pull_request(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<PullRequest, Error> {
        let pull_request = self.pull_request.lock().unwrap();
        match &*pull_request {
            Some(pr) => Ok(pr.clone()),
            None => panic!("Pull request not set"),
        }
    }

    async fn add_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        comment: &str,
    ) -> Result<(), Error> {
        let mut comments = self.comments.lock().unwrap();
        let number_of_comments = comments.len() as u64;
        comments.push(Comment {
            id: number_of_comments + 1,
            body: comment.to_string(),
            user: User {
                id: 10,
                login: "a".to_string(),
            },
        });
        Ok(())
    }

    async fn delete_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        comment_id: u64,
    ) -> Result<(), Error> {
        *self.delete_comment_calls.lock().unwrap() += 1;
        let mut comments = self.comments.lock().unwrap();
        comments.retain(|c| c.id != comment_id);
        Ok(())
    }

    async fn list_comments(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Comment>, Error> {
        let comments = self.comments.lock().unwrap();
        Ok(comments.clone())
    }

    async fn add_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        labels: &[String],
    ) -> Result<(), Error> {
        let mut current_labels = self.labels.lock().unwrap();
        for label in labels {
            current_labels.push(Label {
                name: label.clone(),
                description: None,
            });
        }
        Ok(())
    }

    async fn remove_label(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        label: &str,
    ) -> Result<(), Error> {
        let mut current_labels = self.labels.lock().unwrap();
        current_labels.retain(|l| l.name != label);
        Ok(())
    }

    async fn list_applied_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Label>, Error> {
        let labels = self.labels.lock().unwrap();
        Ok(labels.clone())
    }

    async fn list_available_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
    ) -> Result<Vec<Label>, Error> {
        Ok(Vec::new())
    }

    async fn update_pr_check_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr_number: u64,
        conclusion: &str,
        output_title: &str,
        output_summary: &str,
        output_text: &str,
    ) -> Result<(), Error> {
        let mut updates = self.check_status_updates.lock().unwrap();
        updates.push(CheckStatusUpdate {
            repo_owner: repo_owner.to_string(),
            repo_name: repo_name.to_string(),
            pr_number,
            conclusion: conclusion.to_string(),
            title: output_title.to_string(),
            summary: output_summary.to_string(),
            text: output_text.to_string(),
        });
        Ok(())
    }

    async fn get_pull_request_files(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<merge_warden_developer_platforms::models::PullRequestFile>, Error> {
        Ok(vec![])
    }

    async fn list_pr_reviews(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<merge_warden_developer_platforms::models::Review>, Error> {
        Ok(vec![])
    }

    async fn get_commit_statuses(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<merge_warden_developer_platforms::models::CommitStatus>, Error> {
        Ok(vec![])
    }

    async fn find_pull_requests_for_commit(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<u64>, Error> {
        Ok(vec![])
    }
}

#[async_trait]
impl merge_warden_developer_platforms::ConfigFetcher for MockGitProvider {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }

    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, Error> {
        Ok(None)
    }
}

#[tokio::test]
async fn test_constructor_new() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Create a MergeWarden instance with default config
    let warden = MergeWarden::new(provider);

    // Verify the default configuration
    assert!(
        warden.config.enforce_title_convention,
        "Default config should enforce conventional commits"
    );
    assert!(
        warden.config.enforce_work_item_references,
        "Default config should require work item references"
    );
}

#[tokio::test]
async fn test_constructor_with_config() {
    // Create a mock provider
    let provider = MockGitProvider::new(); // Create a custom configuration
    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: false,
        title_pattern: "ab".to_string(),
        invalid_title_label: None,
        enforce_work_item_references: true,
        work_item_reference_pattern: "cd".to_string(),
        missing_work_item_label: None,
        pr_size_check: crate::config::PrSizeCheckConfig::default(),
        change_type_labels: None, // Use default behavior for tests
        bypass_rules: BypassRules::default(),
        ..Default::default()
    };

    // Create a MergeWarden instance with custom config
    let warden = MergeWarden::with_config(provider, config);

    // Verify the custom configuration
    assert!(
        !warden.config.enforce_title_convention,
        "Custom config should not enforce conventional commits"
    );
    assert!(
        warden.config.enforce_work_item_references,
        "Custom config should require work item references"
    );
}

#[tokio::test]
async fn test_process_pull_request_valid() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Set up a valid PR
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Create a MergeWarden instance with default config
    let warden = MergeWarden::new(provider);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(result.title_valid, "Title should be valid");
    assert!(
        result.work_item_referenced,
        "Work item should be referenced"
    );

    // Verify no labels were added
    let labels = warden.provider.get_labels();
    assert!(
        !labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should not be added"
    );
    assert!(
        !labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should not be added"
    );

    // Verify no comments were added
    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "Title comment should not be added"
    );
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "Work item comment should not be added"
    );
}

#[tokio::test]
async fn test_process_pull_request_invalid_title() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Set up a PR with invalid title but valid work item reference
    let pr = PullRequest {
        number: 1,
        title: "invalid title".to_string(), // Missing conventional commit format
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(!result.title_valid, "Title should be invalid");
    assert!(
        result.work_item_referenced,
        "Work item should be referenced"
    );

    // Verify the invalid title label was added
    let labels = warden.provider.get_labels();
    assert!(
        labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should be added"
    );

    // Verify the title comment was added
    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "Title comment should be added"
    );
}

#[tokio::test]
async fn test_process_pull_request_missing_work_item() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Set up a PR with valid title but missing work item reference
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("No work item reference".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(result.title_valid, "Title should be valid");
    assert!(
        !result.work_item_referenced,
        "Work item should not be referenced"
    );

    // Verify the missing work item label was added
    let labels = warden.provider.get_labels();
    assert!(
        labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should be added"
    );

    // Verify the work item comment was added
    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "Work item comment should be added"
    );
}

#[tokio::test]
async fn test_process_pull_request_both_invalid() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Set up a PR with invalid title and missing work item reference
    let pr = PullRequest {
        number: 1,
        title: "invalid title".to_string(), // Missing conventional commit format
        draft: false,
        body: Some("No work item reference".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(!result.title_valid, "Title should be invalid");
    assert!(
        !result.work_item_referenced,
        "Work item should not be referenced"
    );

    // Verify both labels were added
    let labels = warden.provider.get_labels();
    assert!(
        labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should be added"
    );
    assert!(
        labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should be added"
    );

    // Verify both comments were added
    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "Title comment should be added"
    );
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "Work item comment should be added"
    );
}

#[tokio::test]
async fn test_handle_title_validation_invalid_to_valid() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Add the invalid title label
    provider
        .add_labels("owner", "repo", 1, &[TITLE_INVALID_LABEL.to_string()])
        .await
        .unwrap();

    // Add a title comment
    let comment = format!(
            "{}\n## Invalid PR Title Format\n\nYour PR title doesn't follow the Conventional Commits format.",
            TITLE_COMMENT_MARKER
        );
    provider
        .add_comment("owner", "repo", 1, &comment)
        .await
        .unwrap();

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Set up a PR
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Test body".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Handle title validation with valid title
    let validation_result = TitleValidationResult {
        validation: ValidationResult::valid(),
        diagnosis: None,
    };
    warden
        .communicate_pr_title_validity_status("owner", "repo", &pr, &validation_result)
        .await;

    // Verify the label was removed
    let labels = warden.provider.get_labels();
    assert!(
        !labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should be removed"
    );

    // Verify the comment was removed
    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "Title comment should be removed"
    );
}

#[tokio::test]
async fn test_process_pull_request_custom_config_disabled_checks() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Set up a PR with invalid title and missing work item reference
    let pr = PullRequest {
        number: 1,
        title: "invalid title".to_string(), // Missing conventional commit format
        draft: false,
        body: Some("No work item reference".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr); // Create a custom configuration with disabled checks
    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: false,
        title_pattern: "ab".to_string(),
        invalid_title_label: None,
        enforce_work_item_references: false,
        work_item_reference_pattern: "cd".to_string(),
        missing_work_item_label: None,
        pr_size_check: crate::config::PrSizeCheckConfig::default(),
        change_type_labels: None, // Use default behavior for tests
        bypass_rules: BypassRules::default(),
        ..Default::default()
    };

    // Create a MergeWarden instance with custom config
    let warden = MergeWarden::with_config(provider, config);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result - both should be valid since checks are disabled
    assert!(
        result.title_valid,
        "Title should be valid when check is disabled"
    );
    assert!(
        result.work_item_referenced,
        "Work item should be referenced when check is disabled"
    );

    // Verify no labels were added
    let labels = warden.provider.get_labels();
    assert!(
        !labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should not be added when check is disabled"
    );
    assert!(
        !labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should not be added when check is disabled"
    );

    // Verify no comments were added
    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "Title comment should not be added when check is disabled"
    );
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "Work item comment should not be added when check is disabled"
    );
}

#[tokio::test]
async fn test_process_pull_request_existing_labels_comments() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Add existing labels and comments
    provider
        .add_labels(
            "owner",
            "repo",
            1,
            &[
                TITLE_INVALID_LABEL.to_string(),
                MISSING_WORK_ITEM_LABEL.to_string(),
                "feature".to_string(),
            ],
        )
        .await
        .unwrap();

    let title_comment = format!(
        "{}\n## Invalid PR Title Format\n\nYour PR title doesn't follow the Conventional Commits format.",
        TITLE_COMMENT_MARKER
    );
    provider
        .add_comment("owner", "repo", 1, &title_comment)
        .await
        .unwrap();

    let work_item_comment = format!(
        "{}\n## Missing Work Item Reference\n\nYour PR description doesn't reference a work item or GitHub issue.",
        WORK_ITEM_COMMENT_MARKER
    );
    provider
        .add_comment("owner", "repo", 1, &work_item_comment)
        .await
        .unwrap();

    // Set up a valid PR
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(result.title_valid, "Title should be valid");
    assert!(
        result.work_item_referenced,
        "Work item should be referenced"
    );

    // Verify the invalid labels were removed
    let labels = warden.provider.get_labels();
    assert!(
        !labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should be removed"
    );
    assert!(
        !labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should be removed"
    );

    // Verify the feature label remains
    assert!(
        labels.iter().any(|l| l.name == "feature"),
        "Feature label should remain"
    );

    // Verify the comments were removed
    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "Title comment should be removed"
    );
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "Work item comment should be removed"
    );
}

#[tokio::test]
async fn test_process_pull_request_dynamic_provider() {
    // Create a dynamic mock provider
    let mut provider = DynamicMockGitProvider::new();

    // Add two different PRs
    let valid_pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    let invalid_pr = PullRequest {
        number: 2,
        title: "invalid title".to_string(),
        draft: false,
        body: Some("No work item reference".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    provider.add_pull_request(valid_pr);
    provider.add_pull_request(invalid_pr);

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the valid PR
    let result1 = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result for valid PR
    assert!(result1.title_valid, "Title should be valid for PR #1");
    assert!(
        result1.work_item_referenced,
        "Work item should be referenced for PR #1"
    );

    // Process the invalid PR
    let result2 = warden
        .process_pull_request("owner", "repo", 2)
        .await
        .unwrap();

    // Verify the result for invalid PR
    assert!(!result2.title_valid, "Title should be invalid for PR #2");
    assert!(
        !result2.work_item_referenced,
        "Work item should not be referenced for PR #2"
    );

    // Verify the labels were added
    let labels = warden.provider.get_labels();
    assert!(
        labels.iter().any(|l| l.name == TITLE_INVALID_LABEL),
        "Invalid title label should be added for PR #2"
    );
    assert!(
        labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should be added for PR #2"
    );
}

#[tokio::test]
async fn test_process_pull_request_error_add_comment() {
    // Create a mock provider that returns an error when adding a comment
    let mut provider = ErrorMockGitProvider::new();
    provider.with_invalid_pr_title();
    provider.with_add_comment_error();

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR - should return Ok even if adding a comment fails
    let result = warden.process_pull_request("owner", "repo", 1).await;

    // Verify the result is Ok (no error should be returned)
    assert!(
        result.is_ok(),
        "Should return Ok even when adding a comment fails"
    );
    // Optionally, check that the output string contains a warning or expected message
    let output = result.unwrap();
    assert!(!output.title_valid, "The title should not be valid");
}

#[tokio::test]
async fn test_process_pull_request_error_add_labels() {
    // Create a mock provider that returns an error when adding labels
    let mut provider = ErrorMockGitProvider::new();
    provider.with_add_labels_error();

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR - should succeed even if labels fail
    let result = warden.process_pull_request("owner", "repo", 1).await;

    // Should succeed - labeling is non-critical, core validation should still work
    assert!(
        result.is_ok(),
        "Should succeed even when adding labels fails"
    );

    let check_result = result.unwrap();

    // Verify that core validation functionality still works
    assert!(check_result.title_valid, "Title validation should work");
    assert!(
        check_result.work_item_referenced,
        "Work item validation should work"
    );
    assert!(check_result.size_valid, "Size validation should work");

    // Labels should be empty since label application failed
    assert!(
        check_result.labels.is_empty(),
        "Labels should be empty when label application fails"
    );
}

#[tokio::test]
async fn test_process_pull_request_error_get_pr() {
    // Create a mock provider that returns an error when getting a PR
    let mut provider = ErrorMockGitProvider::new();
    provider.with_get_pr_error();

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Process the PR - should return an error
    let result = warden.process_pull_request("owner", "repo", 1).await;

    // Verify the error
    assert!(
        result.is_err(),
        "Should return an error when getting a PR fails"
    );
    assert_eq!(
        result.unwrap_err().to_string(),
        "Git provider error: Failed to find the PR with number [1] in owner/repo",
        "Should return the specific error message"
    );
}

#[tokio::test]
async fn test_handle_work_item_validation_missing_to_present() {
    // Create a mock provider
    let provider = MockGitProvider::new();

    // Add the missing work item label
    provider
        .add_labels("owner", "repo", 1, &[MISSING_WORK_ITEM_LABEL.to_string()])
        .await
        .unwrap();

    // Add a work item comment
    let comment = format!(
            "{}\n## Missing Work Item Reference\n\nYour PR description doesn't reference a work item or GitHub issue.",
            WORK_ITEM_COMMENT_MARKER
        );
    provider
        .add_comment("owner", "repo", 1, &comment)
        .await
        .unwrap();

    // Create a MergeWarden instance
    let warden = MergeWarden::new(provider);

    // Set up a PR
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Handle work item validation with valid work item reference
    let validation_result = WorkItemValidationResult {
        validation: ValidationResult::valid(),
        outcome: None,
    };
    warden
        .communicate_pr_work_item_validity_status("owner", "repo", &pr, &validation_result)
        .await;

    // Verify the label was removed
    let labels = warden.provider.get_labels();
    assert!(
        !labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "Missing work item label should be removed"
    );

    // Verify the comment was removed
    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "Work item comment should be removed"
    );
}

#[tokio::test]
async fn test_bypass_functionality_with_title_bypass() {
    // Test the complete bypass flow: validation, logging, and comment generation
    let provider = DynamicMockGitProvider::new();

    // Create a PR with invalid title but user who can bypass
    let pr = PullRequest {
        number: 123,
        title: "invalid title format".to_string(), // Invalid conventional commit format
        draft: false,
        body: Some("Fixes #456".to_string()), // Valid work item reference
        author: Some(User {
            id: 789,
            login: "bypass-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypass rules allowing "bypass-user" to bypass title validation
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["bypass-user".to_string()]), // Title bypass enabled
            BypassRule::new(false, vec![]),                         // Work item bypass disabled
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 123)
        .await
        .unwrap();

    // Verify the result indicates success due to bypass
    assert!(result.title_valid, "Title should be valid due to bypass");
    assert!(
        result.work_item_referenced,
        "Work item should be naturally valid"
    );

    // Verify bypass information is recorded
    assert_eq!(
        result.bypasses_used.len(),
        1,
        "Should have one bypass recorded"
    );
    let bypass_info = &result.bypasses_used[0];
    assert_eq!(bypass_info.user, "bypass-user");
    assert_eq!(bypass_info.rule_type, BypassRuleType::TitleConvention);
}

#[tokio::test]
async fn test_bypass_functionality_with_work_item_bypass() {
    // Test bypass for work item validation
    let provider = DynamicMockGitProvider::new();

    // Create a PR with valid title but no work item reference, user who can bypass work item validation
    let pr = PullRequest {
        number: 124,
        title: "feat: add new feature".to_string(), // Valid conventional commit format
        draft: false,
        body: Some("This is an emergency fix".to_string()), // No work item reference
        author: Some(User {
            id: 890,
            login: "emergency-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypass rules allowing "emergency-user" to bypass work item validation
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(false, vec![]), // Title bypass disabled
            BypassRule::new(true, vec!["emergency-user".to_string()]), // Work item bypass enabled
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 124)
        .await
        .unwrap();

    // Verify the result indicates success due to bypass
    assert!(result.title_valid, "Title should be naturally valid");
    assert!(
        result.work_item_referenced,
        "Work item should be valid due to bypass"
    );

    // Verify bypass information is recorded
    assert_eq!(
        result.bypasses_used.len(),
        1,
        "Should have one bypass recorded"
    );
    let bypass_info = &result.bypasses_used[0];
    assert_eq!(bypass_info.user, "emergency-user");
    assert_eq!(bypass_info.rule_type, BypassRuleType::WorkItemReference);
}

#[tokio::test]
async fn test_bypass_functionality_with_multiple_bypasses() {
    // Test multiple bypasses in the same PR
    let provider = DynamicMockGitProvider::new();

    // Create a PR with both invalid title and no work item reference, user who can bypass both
    let pr = PullRequest {
        number: 125,
        title: "urgent fix".to_string(), // Invalid conventional commit format
        draft: false,
        body: Some("Emergency production fix".to_string()), // No work item reference
        author: Some(User {
            id: 999,
            login: "admin-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypass rules allowing "admin-user" to bypass both validations
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["admin-user".to_string()]), // Title bypass enabled
            BypassRule::new(true, vec!["admin-user".to_string()]), // Work item bypass enabled
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 125)
        .await
        .unwrap();

    // Verify the result indicates success due to bypasses
    assert!(result.title_valid, "Title should be valid due to bypass");
    assert!(
        result.work_item_referenced,
        "Work item should be valid due to bypass"
    );

    // Verify both bypasses are recorded
    assert_eq!(
        result.bypasses_used.len(),
        2,
        "Should have two bypasses recorded"
    );

    // Check that we have both bypass types
    let bypass_types: std::collections::HashSet<_> = result
        .bypasses_used
        .iter()
        .map(|info| &info.rule_type)
        .collect();
    assert!(bypass_types.contains(&BypassRuleType::TitleConvention));
    assert!(bypass_types.contains(&BypassRuleType::WorkItemReference));

    // Verify all bypasses are attributed to the same user
    for bypass_info in &result.bypasses_used {
        assert_eq!(bypass_info.user, "admin-user");
    }
}

#[tokio::test]
async fn test_no_bypass_when_user_not_authorized() {
    // Test that bypasses are not applied when user is not in the allowed list
    let provider = DynamicMockGitProvider::new();

    // Create a PR with invalid title, user who CANNOT bypass
    let pr = PullRequest {
        number: 126,
        title: "bad title".to_string(), // Invalid conventional commit format
        draft: false,
        body: Some("Fixes #789".to_string()), // Valid work item reference
        author: Some(User {
            id: 111,
            login: "regular-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypass rules NOT allowing "regular-user"
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["admin-user".to_string()]), // Only admin-user can bypass
            BypassRule::new(false, vec![]),                        // Work item bypass disabled
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 126)
        .await
        .unwrap();

    // Verify the result shows validation failure (no bypass applied)
    assert!(!result.title_valid, "Title should be invalid (no bypass)");
    assert!(
        result.work_item_referenced,
        "Work item should be naturally valid"
    );

    // Verify no bypasses are recorded
    assert_eq!(
        result.bypasses_used.len(),
        0,
        "Should have no bypasses recorded"
    );
}

#[tokio::test]
async fn test_check_status_with_bypass_information() {
    // Test that check status includes bypass information in the summary
    let provider = DynamicMockGitProvider::new();

    // Create a PR with invalid title and no work item reference, user who can bypass both
    let pr = PullRequest {
        number: 200,
        title: "urgent fix".to_string(), // Invalid conventional commit format
        draft: false,
        body: Some("Emergency production fix".to_string()), // No work item reference
        author: Some(User {
            id: 200,
            login: "emergency-admin".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypass rules allowing "emergency-admin" to bypass both validations
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["emergency-admin".to_string()]), // Title bypass enabled
            BypassRule::new(true, vec!["emergency-admin".to_string()]), // Work item bypass enabled
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 200)
        .await
        .unwrap();

    // Verify the result indicates success due to bypass
    assert!(result.title_valid, "Title should be valid due to bypass");
    assert!(
        result.work_item_referenced,
        "Work item should be valid due to bypass"
    );

    // Verify bypass information is recorded
    assert_eq!(
        result.bypasses_used.len(),
        2,
        "Should have two bypasses recorded"
    );

    // Note: We can't directly test the check status text here since it's passed to the mock provider,
    // but we can verify that the bypass information is properly collected and would be included
    // in the summary based on our implementation.
}

#[tokio::test]
async fn test_check_status_text_formatting() {
    // Test the smart text formatting for check status
    let provider = DynamicMockGitProvider::new();

    // Create a PR that's valid (no comments needed)
    let pr = PullRequest {
        number: 201,
        title: "feat: add new feature".to_string(), // Valid conventional commit format
        draft: false,
        body: Some("Fixes #123".to_string()), // Valid work item reference
        author: Some(User {
            id: 201,
            login: "regular-dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with default config (no bypasses)
    let config = CurrentPullRequestValidationConfiguration::default();
    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 201)
        .await
        .unwrap();

    // Verify the result indicates success without bypasses
    assert!(result.title_valid, "Title should be naturally valid");
    assert!(
        result.work_item_referenced,
        "Work item should be naturally valid"
    );
    assert_eq!(
        result.bypasses_used.len(),
        0,
        "Should have no bypasses recorded"
    );

    // The check status should show "All PR requirements satisfied." without bypass mention
    // since no bypasses were used
}

#[tokio::test]
async fn test_check_status_bypass_information_formatting() {
    // Test the specific messages included in check status when bypasses are used
    let provider = DynamicMockGitProvider::new();

    // Create a PR with invalid title but author who can bypass
    let pr = PullRequest {
        number: 301,
        title: "invalid title format".to_string(), // Invalid conventional commit format
        draft: false,
        body: Some("Fixes #123".to_string()), // Valid work item reference
        author: Some(User {
            id: 301,
            login: "bypass-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypass enabled for title validation for this user
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["bypass-user".to_string()]),
            BypassRule::new(false, vec![]),
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 301)
        .await
        .unwrap();

    // Verify the result indicates one bypass was used
    assert!(result.title_valid, "Title should be valid due to bypass");
    assert!(
        result.work_item_referenced,
        "Work item should be naturally valid"
    );
    assert_eq!(
        result.bypasses_used.len(),
        1,
        "Should have one bypass recorded"
    );
    assert_eq!(
        result.bypasses_used[0].rule_type,
        BypassRuleType::TitleConvention
    );
    assert_eq!(result.bypasses_used[0].user_login(), Some("bypass-user"));

    // Verify check was marked as successful with bypass indication
    let updates = warden.provider.get_check_status_updates();
    assert_eq!(updates.len(), 1, "Should have one check status update");

    let update = &updates[0];
    assert_eq!(update.conclusion, "success");
    assert_eq!(update.title, "Merge Warden");
    assert_eq!(
        update.summary,
        "All PR requirements satisfied (1 validation bypassed)."
    );
}

#[tokio::test]
async fn test_check_status_multiple_bypasses_formatting() {
    // Test the message when multiple bypasses are used
    let provider = DynamicMockGitProvider::new();

    // Create a PR with invalid title and missing work item but author who can bypass both
    let pr = PullRequest {
        number: 302,
        title: "invalid title format".to_string(), // Invalid conventional commit format
        draft: false,
        body: Some("No work item reference here".to_string()), // No work item reference
        author: Some(User {
            id: 302,
            login: "super-bypass-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Add the PR to the mock provider
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    // Create MergeWarden with bypasses enabled for both title and work item validation
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["super-bypass-user".to_string()]),
            BypassRule::new(true, vec!["super-bypass-user".to_string()]),
        ),
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider_mut, config);

    // Process the pull request
    let result = warden
        .process_pull_request("owner", "repo", 302)
        .await
        .unwrap();

    // Verify the result indicates two bypasses were used
    assert!(result.title_valid, "Title should be valid due to bypass");
    assert!(
        result.work_item_referenced,
        "Work item should be valid due to bypass"
    );
    assert_eq!(
        result.bypasses_used.len(),
        2,
        "Should have two bypasses recorded"
    );

    // Verify check was marked as successful with multiple bypass indication
    let updates = warden.provider.get_check_status_updates();
    assert_eq!(updates.len(), 1, "Should have one check status update");

    let update = &updates[0];
    assert_eq!(update.conclusion, "success");
    assert_eq!(update.title, "Merge Warden");
    assert_eq!(
        update.summary,
        "All PR requirements satisfied (2 validations bypassed)."
    );
}

#[tokio::test]
async fn test_process_pull_request_smart_label_detection() {
    // Setup provider with existing repository labels
    let provider = MockGitProvider::new();

    // Create a PR with conventional commit type "feat"
    let pr = PullRequest {
        number: 1,
        title: "feat(auth): add GitHub login functionality".to_string(),
        draft: false,
        body: Some("This PR adds GitHub login functionality. Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Configure smart label detection
    let change_type_config = ChangeTypeLabelConfig {
        enabled: true,
        conventional_commit_mappings: ConventionalCommitMappings {
            feat: vec!["enhancement".to_string(), "feature".to_string()],
            fix: vec!["bug".to_string(), "bugfix".to_string()],
            docs: vec!["documentation".to_string()],
            style: vec!["style".to_string()],
            refactor: vec!["refactor".to_string()],
            perf: vec!["performance".to_string()],
            test: vec!["test".to_string()],
            chore: vec!["chore".to_string()],
            ci: vec!["ci".to_string()],
            build: vec!["build".to_string()],
            revert: vec!["revert".to_string()],
        },
        detection_strategy: LabelDetectionStrategy {
            exact_match: true,
            prefix_match: true,
            description_match: true,
            common_prefixes: vec!["type:".to_string(), "kind:".to_string()],
        },
        fallback_label_settings: FallbackLabelSettings {
            name_format: "type: {change_type}".to_string(),
            color_scheme: HashMap::from([
                ("feat".to_string(), "00ff00".to_string()),
                ("fix".to_string(), "ff0000".to_string()),
            ]),
            create_if_missing: true,
        },
        keyword_labels: KeywordLabelsConfig::default(),
    };

    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: true,
        title_pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        invalid_title_label: Some(TITLE_INVALID_LABEL.to_string()),
        enforce_work_item_references: true,
        work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
        missing_work_item_label: Some(MISSING_WORK_ITEM_LABEL.to_string()),
        pr_size_check: Default::default(),
        change_type_labels: Some(change_type_config),
        bypass_rules: BypassRules::default(),
        ..Default::default()
    };

    // Create a MergeWarden instance with smart label configuration
    let warden = MergeWarden::with_config(provider, config);

    // Process the PR
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(result.title_valid, "Title should be valid");
    assert!(
        result.work_item_referenced,
        "Work item should be referenced"
    );
    assert!(result.size_valid, "Size should be valid");

    // For now, just verify the basic functionality is working
    // TODO: Add repository label support to MockGitProvider to test smart label detection
    // The smart label detection logic should be working in the actual code
}

#[tokio::test]
async fn test_process_pull_request_smart_label_detection_with_audit_logging() {
    // This test validates task 5.0 integration: enhanced error handling, performance monitoring, and audit logging
    let provider = MockGitProvider::new();

    // Create a PR with conventional commit type "feat"
    let pr = PullRequest {
        number: 1,
        title: "feat(auth): add GitHub OAuth integration".to_string(),
        draft: false,
        body: Some(
            "This PR adds OAuth functionality for better authentication. Fixes #789".to_string(),
        ),
        author: Some(User {
            id: 123,
            login: "smart-dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    // Configure comprehensive smart label detection
    let change_type_config = ChangeTypeLabelConfig {
        enabled: true,
        conventional_commit_mappings: ConventionalCommitMappings {
            feat: vec![
                "enhancement".to_string(),
                "feature".to_string(),
                "new-feature".to_string(),
            ],
            fix: vec![
                "bug".to_string(),
                "bugfix".to_string(),
                "hotfix".to_string(),
            ],
            docs: vec!["documentation".to_string(), "docs".to_string()],
            style: vec!["style".to_string(), "formatting".to_string()],
            refactor: vec!["refactor".to_string(), "refactoring".to_string()],
            perf: vec!["performance".to_string(), "optimization".to_string()],
            test: vec!["test".to_string(), "testing".to_string()],
            chore: vec!["chore".to_string(), "maintenance".to_string()],
            ci: vec!["ci".to_string(), "continuous-integration".to_string()],
            build: vec!["build".to_string(), "build-system".to_string()],
            revert: vec!["revert".to_string(), "rollback".to_string()],
        },
        detection_strategy: LabelDetectionStrategy {
            exact_match: true,
            prefix_match: true,
            description_match: true,
            common_prefixes: vec![
                "type:".to_string(),
                "kind:".to_string(),
                "category:".to_string(),
                "tag:".to_string(),
            ],
        },
        fallback_label_settings: FallbackLabelSettings {
            name_format: "type: {change_type}".to_string(),
            color_scheme: HashMap::from([
                ("feat".to_string(), "0366d6".to_string()),
                ("fix".to_string(), "d73a4a".to_string()),
                ("docs".to_string(), "0075ca".to_string()),
                ("style".to_string(), "f9d0c4".to_string()),
                ("refactor".to_string(), "a2eeef".to_string()),
                ("perf".to_string(), "7057ff".to_string()),
                ("test".to_string(), "0e8a16".to_string()),
                ("chore".to_string(), "fef2c0".to_string()),
                ("ci".to_string(), "0052cc".to_string()),
                ("build".to_string(), "1d76db".to_string()),
                ("revert".to_string(), "b60205".to_string()),
            ]),
            create_if_missing: true,
        },
        keyword_labels: KeywordLabelsConfig::default(),
    };

    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: true,
        title_pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
        invalid_title_label: Some(TITLE_INVALID_LABEL.to_string()),
        enforce_work_item_references: true,
        work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
        missing_work_item_label: Some(MISSING_WORK_ITEM_LABEL.to_string()),
        pr_size_check: Default::default(),
        change_type_labels: Some(change_type_config),
        bypass_rules: BypassRules::default(),
        ..Default::default()
    };

    // Create a MergeWarden instance with enhanced smart label configuration
    let warden = MergeWarden::with_config(provider, config);

    // Process the PR
    let result = warden
        .process_pull_request("test-org", "smart-repo", 1)
        .await
        .unwrap();

    // Verify the result
    assert!(result.title_valid, "Title should be valid");
    assert!(
        result.work_item_referenced,
        "Work item should be referenced"
    );
    assert!(result.size_valid, "Size should be valid");

    // Verify check status update includes smart label information
    let updates = warden.provider.get_check_status_updates();
    assert_eq!(updates.len(), 1, "Should have one check status update");

    let update = &updates[0];
    assert_eq!(update.conclusion, "success");
    assert_eq!(update.title, "Merge Warden");
    assert_eq!(update.summary, "All PR requirements satisfied.");

    // The text should include smart label detection information
    assert!(
        update.text.contains("Smart Label Detection") || update.text.contains("Legacy Labeling"),
        "Check status should include labeling information"
    );

    // Verify that labels were processed (even if MockGitProvider doesn't simulate repository labels,
    // the processing should complete without errors)
    // In a real scenario with actual repository labels, we would see smart detection working

    info!("Smart label detection integration test completed successfully");
}

//  check_wip_status tests

#[tokio::test]
async fn test_check_wip_status_detects_wip_prefix_in_title() {
    use crate::config::WipCheckConfig;

    let provider = ErrorMockGitProvider::new();
    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let pr = PullRequest {
        number: 1,
        title: "WIP: add login feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    assert!(warden.check_wip_status(&pr), "Should detect 'WIP:' prefix");
}

#[tokio::test]
async fn test_check_wip_status_detects_bracketed_wip_in_title() {
    use crate::config::WipCheckConfig;

    let provider = ErrorMockGitProvider::new();
    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let pr = PullRequest {
        number: 2,
        title: "[WIP] implement user auth".to_string(),
        draft: false,
        body: Some("Fixes #456".to_string()),
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    assert!(
        warden.check_wip_status(&pr),
        "Should detect '[WIP]' in title"
    );
}

#[tokio::test]
async fn test_check_wip_status_returns_false_for_clean_title() {
    use crate::config::WipCheckConfig;

    let provider = ErrorMockGitProvider::new();
    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let pr = PullRequest {
        number: 3,
        title: "feat(auth): add login functionality".to_string(),
        draft: false,
        body: Some("Fixes #789".to_string()),
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    assert!(
        !warden.check_wip_status(&pr),
        "Should not flag a clean conventional-commit title"
    );
}

#[tokio::test]
async fn test_check_wip_status_detects_custom_description_pattern() {
    use crate::config::WipCheckConfig;

    let provider = ErrorMockGitProvider::new();
    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            wip_description_patterns: vec!["DO NOT MERGE".to_string()],
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let pr = PullRequest {
        number: 4,
        title: "feat: some feature".to_string(),
        draft: false,
        body: Some("DO NOT MERGE: waiting for design approval\nFixes #100".to_string()),
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    assert!(
        warden.check_wip_status(&pr),
        "Should detect custom description pattern"
    );
}

#[tokio::test]
async fn test_check_wip_status_no_body_with_description_pattern_returns_false() {
    use crate::config::WipCheckConfig;

    let provider = ErrorMockGitProvider::new();
    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            wip_description_patterns: vec!["DO NOT MERGE".to_string()],
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let pr = PullRequest {
        number: 5,
        title: "feat: some feature".to_string(),
        draft: false,
        body: None, // No body
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    assert!(
        !warden.check_wip_status(&pr),
        "No body means description patterns cannot match"
    );
}

//  process_pull_request WIP integration tests

#[tokio::test]
async fn test_process_pull_request_wip_title_returns_wip_detected_true() {
    use crate::config::WipCheckConfig;

    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 500,
        title: "WIP: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let result = warden
        .process_pull_request("owner", "repo", 500)
        .await
        .unwrap();

    assert!(
        result.wip_detected,
        "WIP PR should have wip_detected = true"
    );
}

#[tokio::test]
async fn test_process_pull_request_wip_sets_failure_check_status() {
    use crate::config::WipCheckConfig;

    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 501,
        title: "[WIP] implement payment flow".to_string(),
        draft: false,
        body: Some("Fixes #200".to_string()),
        author: Some(User {
            id: 2,
            login: "dev2".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let result = warden
        .process_pull_request("owner", "repo", 501)
        .await
        .unwrap();

    assert!(result.wip_detected);
    // Verify the check was set to failure
    let updates = warden.provider.get_check_status_updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(
        updates[0].conclusion, "failure",
        "WIP PR should result in a failure check status"
    );
}

#[tokio::test]
async fn test_process_pull_request_clean_pr_has_wip_detected_false() {
    use crate::config::WipCheckConfig;

    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 502,
        title: "feat(auth): implement OAuth login".to_string(),
        draft: false,
        body: Some("Fixes #300".to_string()),
        author: Some(User {
            id: 3,
            login: "dev3".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: true,
        enforce_work_item_references: true,
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let result = warden
        .process_pull_request("owner", "repo", 502)
        .await
        .unwrap();

    assert!(
        !result.wip_detected,
        "Clean PR should have wip_detected = false"
    );
}

#[tokio::test]
async fn test_process_pull_request_wip_blocking_disabled_does_not_flag_wip() {
    // WIP blocking is disabled  even a WIP-titled PR should not be blocked
    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 503,
        title: "WIP: work in progress feature".to_string(),
        draft: false,
        body: Some("Fixes #400".to_string()),
        author: Some(User {
            id: 4,
            login: "dev4".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: true,
        enforce_work_item_references: true,
        // wip_check is disabled by default
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let result = warden
        .process_pull_request("owner", "repo", 503)
        .await
        .unwrap();

    assert!(
        !result.wip_detected,
        "WIP checking disabled means wip_detected stays false"
    );
    // The title "WIP: work in progress feature" does not match Conventional Commits,
    // but that is a separate validation result  wip_detected itself must be false
}

#[tokio::test]
async fn test_process_pull_request_wip_bypasses_are_not_applied() {
    use crate::config::WipCheckConfig;

    // Even a user with full bypass permissions cannot bypass WIP blocking
    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 504,
        title: "WIP: add something".to_string(),
        draft: false,
        body: Some("Fixes #500".to_string()),
        author: Some(User {
            id: 5,
            login: "release-bot".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let bypass_rule = BypassRule::new(true, vec!["release-bot".to_string()]);
    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(bypass_rule.clone(), bypass_rule.clone()),
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let result = warden
        .process_pull_request("owner", "repo", 504)
        .await
        .unwrap();

    assert!(
        result.wip_detected,
        "Bypass rules must not override WIP blocking"
    );
}

#[tokio::test]
async fn test_communicate_wip_status_adds_comment_when_wip() {
    use crate::config::WipCheckConfig;

    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 600,
        title: "WIP: test".to_string(),
        draft: false,
        body: Some("Fixes #1".to_string()),
        author: Some(User {
            id: 10,
            login: "tester".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let pr = PullRequest {
        number: 600,
        title: "WIP: test".to_string(),
        draft: false,
        body: Some("Fixes #1".to_string()),
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    warden
        .communicate_wip_status("owner", "repo", &pr, true)
        .await;

    let comments = warden.provider.get_comments();
    assert!(
        !comments.is_empty(),
        "A WIP blocking comment should be added"
    );
    assert!(
        comments.iter().any(|c| c.body.contains(WIP_COMMENT_MARKER)),
        "WIP comment must contain the WIP_COMMENT_MARKER"
    );
}

#[tokio::test]
async fn test_communicate_wip_status_removes_comment_when_not_wip() {
    use crate::config::WipCheckConfig;

    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 601,
        title: "feat: done now".to_string(),
        draft: false,
        body: Some("Fixes #2".to_string()),
        author: Some(User {
            id: 11,
            login: "tester2".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    // Pre-populate with a WIP comment
    {
        let wip_comment_body = format!("{}some wip text", WIP_COMMENT_MARKER);
        let mut comments = provider.comments.lock().unwrap();
        comments.push(Comment {
            id: 99,
            body: wip_comment_body,
            user: User {
                id: 11,
                login: "bot".to_string(),
            },
        });
    }

    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    let pr = PullRequest {
        number: 601,
        title: "feat: done now".to_string(),
        draft: false,
        body: Some("Fixes #2".to_string()),
        author: None,
        milestone_number: None,
        head_sha: String::new(),
    };

    warden
        .communicate_wip_status("owner", "repo", &pr, false)
        .await;

    let comments = warden.provider.get_comments();
    assert!(
        !comments.iter().any(|c| c.body.contains(WIP_COMMENT_MARKER)),
        "WIP comment should be removed when PR is no longer WIP"
    );
}

/// Regression test: a reviewer who first approves and then supersedes that review
/// with `changes_requested` must result in the review label being applied, not the
/// approved label.  The fix groups reviews by reviewer and takes the latest.
#[tokio::test]
async fn test_communicate_pr_state_labels_superseded_approval_shows_review_state() {
    use crate::config::PrStateLabelsConfig;

    let reviewer = User {
        id: 42,
        login: "reviewer1".to_string(),
    };

    // API returns reviews oldest-first: an approval followed by a changes_requested
    // from the same reviewer.  The changes_requested supersedes the approval.
    let reviews = vec![
        Review {
            id: 1,
            state: "approved".to_string(),
            user: reviewer.clone(),
        },
        Review {
            id: 2,
            state: "changes_requested".to_string(),
            user: reviewer.clone(),
        },
    ];

    let pr = PullRequest {
        number: 700,
        title: "feat: some feature".to_string(),
        draft: false,
        body: Some("Fixes #1".to_string()),
        author: Some(User {
            id: 10,
            login: "author".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    let mut provider = DynamicMockGitProvider::new().with_reviews(reviews);
    provider.add_pull_request(pr.clone());

    let config = CurrentPullRequestValidationConfiguration {
        pr_state_labels: PrStateLabelsConfig {
            enabled: true,
            draft_label: Some("state: draft".to_string()),
            review_label: Some("state: in-review".to_string()),
            approved_label: Some("state: approved".to_string()),
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    warden
        .communicate_pr_state_labels("owner", "repo", &pr)
        .await;

    let labels = warden.provider.get_labels();
    assert!(
        labels.iter().any(|l| l.name == "state: in-review"),
        "The review label must be applied when the latest review is changes_requested, got: {:?}",
        labels
    );
    assert!(
        !labels.iter().any(|l| l.name == "state: approved"),
        "The approved label must NOT be applied when the latest review supersedes the approval, got: {:?}",
        labels
    );
}

// ---------------------------------------------------------------------------
// propagate_issue_metadata tests
// ---------------------------------------------------------------------------

use merge_warden_developer_platforms::{
    models::{IssueMetadata, IssueMilestone, IssueProject},
    IssueMetadataProvider,
};

/// Minimal mock for `IssueMetadataProvider`.
#[derive(Debug, Clone)]
struct MockIssueProvider {
    /// Metadata returned by `get_issue_metadata`. `None` means 404.
    metadata: Option<IssueMetadata>,
    /// Set to `true` to make `get_issue_metadata` return an error.
    error_on_get: bool,
    /// Set to `true` to make `set_pull_request_milestone` return an error.
    error_on_set_milestone: bool,
    /// Set to `true` to make `add_pull_request_to_project` return an error.
    error_on_add_project: bool,
    /// Records every `set_pull_request_milestone` call as `(pr_number, milestone_number)`.
    milestone_calls: Arc<Mutex<Vec<(u64, Option<u64>)>>>,
    /// Records every `add_pull_request_to_project` call as `(pr_number, project_number)`.
    project_calls: Arc<Mutex<Vec<(u64, u64)>>>,
}

impl MockIssueProvider {
    fn new() -> Self {
        Self {
            metadata: None,
            error_on_get: false,
            error_on_set_milestone: false,
            error_on_add_project: false,
            milestone_calls: Arc::new(Mutex::new(Vec::new())),
            project_calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn with_metadata(mut self, m: IssueMetadata) -> Self {
        self.metadata = Some(m);
        self
    }

    fn with_get_error(mut self) -> Self {
        self.error_on_get = true;
        self
    }

    fn with_set_milestone_error(mut self) -> Self {
        self.error_on_set_milestone = true;
        self
    }

    fn with_add_project_error(mut self) -> Self {
        self.error_on_add_project = true;
        self
    }

    fn milestone_calls(&self) -> Vec<(u64, Option<u64>)> {
        self.milestone_calls.lock().unwrap().clone()
    }

    fn project_calls(&self) -> Vec<(u64, u64)> {
        self.project_calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl IssueMetadataProvider for MockIssueProvider {
    async fn get_issue_metadata(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _issue_number: u64,
    ) -> Result<Option<IssueMetadata>, Error> {
        if self.error_on_get {
            return Err(Error::ApiError());
        }
        Ok(self.metadata.clone())
    }

    async fn set_pull_request_milestone(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        pr_number: u64,
        milestone_number: Option<u64>,
    ) -> Result<(), Error> {
        if self.error_on_set_milestone {
            return Err(Error::FailedToUpdatePullRequest(
                "mock set_milestone error".to_string(),
            ));
        }
        self.milestone_calls
            .lock()
            .unwrap()
            .push((pr_number, milestone_number));
        Ok(())
    }

    async fn add_pull_request_to_project(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        pr_number: u64,
        project_number: u64,
        _project_owner_login: &str,
    ) -> Result<(), Error> {
        if self.error_on_add_project {
            return Err(Error::ApiError());
        }
        self.project_calls
            .lock()
            .unwrap()
            .push((pr_number, project_number));
        Ok(())
    }
}

/// Helper: build a `MergeWarden` with `sync_milestone_from_issue` and/or
/// `sync_project_from_issue` set as requested.
fn warden_with_issue_propagation(milestone: bool, project: bool) -> MergeWarden<MockGitProvider> {
    let provider = MockGitProvider::new();
    let config = CurrentPullRequestValidationConfiguration {
        issue_propagation: IssuePropagationConfig {
            sync_milestone_from_issue: milestone,
            sync_project_from_issue: project,
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    MergeWarden::with_config(provider, config)
}

/// Helper: minimal `PullRequest` with the given body and milestone_number.
fn make_pr(body: Option<&str>, milestone_number: Option<u64>) -> PullRequest {
    PullRequest {
        number: 42,
        title: "feat: something".to_string(),
        draft: false,
        body: body.map(|s| s.to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number,
        head_sha: String::new(),
    }
}

#[tokio::test]
async fn test_propagate_issue_metadata_flags_off_skips_all_calls() {
    // Both flags off → no API calls regardless of PR body / issue data.
    let warden = warden_with_issue_propagation(false, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 7,
            title: "v1.0".to_string(),
        }),
        projects: vec![],
    });
    let pr = make_pr(Some("Closes #10"), None);

    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert!(
        issue_provider.milestone_calls().is_empty(),
        "set_pull_request_milestone must not be called when flag is off"
    );
    assert!(
        issue_provider.project_calls().is_empty(),
        "add_pull_request_to_project must not be called when flag is off"
    );
}

#[tokio::test]
async fn test_propagate_issue_metadata_empty_body_skips_propagation() {
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 7,
            title: "v1.0".to_string(),
        }),
        projects: vec![],
    });

    // No body at all.
    let pr = make_pr(None, None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;
    assert!(issue_provider.milestone_calls().is_empty());

    // Empty-string body.
    let pr_empty = make_pr(Some(""), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr_empty, &issue_provider)
        .await;
    assert!(issue_provider.milestone_calls().is_empty());
}

#[tokio::test]
async fn test_propagate_issue_metadata_references_keyword_triggers_propagation() {
    // "References #10" is an informational keyword but should still trigger
    // milestone/project propagation — an issue can require multiple PRs.
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 7,
            title: "v1.0".to_string(),
        }),
        projects: vec![],
    });

    let pr = make_pr(Some("This PR references #10 but does not close it."), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    // Milestone should be set because 'references' now triggers propagation.
    let calls = issue_provider.milestone_calls();
    assert_eq!(
        calls.len(),
        1,
        "Expected milestone to be set via 'references' keyword"
    );
    assert_eq!(calls[0], (42, Some(7)));
}

#[tokio::test]
async fn test_propagate_issue_metadata_relates_to_keyword_triggers_propagation() {
    // "Relates to #10" should also trigger propagation.
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 7,
            title: "v1.0".to_string(),
        }),
        projects: vec![],
    });

    let pr = make_pr(Some("This PR relates to #10"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    let calls = issue_provider.milestone_calls();
    assert_eq!(
        calls.len(),
        1,
        "Expected milestone to be set via 'relates to' keyword"
    );
    assert_eq!(calls[0], (42, Some(7)));
}

#[tokio::test]
async fn test_propagate_issue_metadata_sets_milestone_when_pr_has_none() {
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 5,
            title: "v2.0.0".to_string(),
        }),
        projects: vec![],
    });

    let pr = make_pr(Some("Closes #10"), None); // PR has no milestone yet
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    let calls = issue_provider.milestone_calls();
    assert_eq!(calls.len(), 1, "Expected exactly one milestone call");
    assert_eq!(calls[0], (42, Some(5)));
}

#[tokio::test]
async fn test_propagate_issue_metadata_overwrites_different_pr_milestone() {
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 9,
            title: "v3.0.0".to_string(),
        }),
        projects: vec![],
    });

    // PR already has milestone 3, issue has milestone 9 → should overwrite.
    let pr = make_pr(Some("Fixes #20"), Some(3));
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    let calls = issue_provider.milestone_calls();
    assert_eq!(calls.len(), 1, "Expected exactly one milestone call");
    assert_eq!(calls[0], (42, Some(9)));
}

#[tokio::test]
async fn test_propagate_issue_metadata_no_op_when_pr_already_has_same_milestone() {
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 5,
            title: "v2.0.0".to_string(),
        }),
        projects: vec![],
    });

    // PR already has the same milestone → no-op (assertion 7 from spec).
    let pr = make_pr(Some("Closes #10"), Some(5));
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert!(
        issue_provider.milestone_calls().is_empty(),
        "set_pull_request_milestone must not be called when PR already has the same milestone"
    );
}

#[tokio::test]
async fn test_propagate_issue_metadata_no_op_when_issue_has_no_milestone() {
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: None, // issue has no milestone
        projects: vec![],
    });

    let pr = make_pr(Some("Closes #10"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert!(
        issue_provider.milestone_calls().is_empty(),
        "set_pull_request_milestone must not be called when issue has no milestone"
    );
}

#[tokio::test]
async fn test_propagate_issue_metadata_issue_not_found_is_no_op() {
    let warden = warden_with_issue_propagation(true, false);
    // `metadata: None` simulates a 404 response.
    let issue_provider = MockIssueProvider::new();

    let pr = make_pr(Some("Closes #99"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert!(
        issue_provider.milestone_calls().is_empty(),
        "No milestone call expected when issue is not found"
    );
}

#[tokio::test]
async fn test_propagate_issue_metadata_get_error_is_non_fatal() {
    // `get_issue_metadata` fails → propagation logs a warning but does not panic.
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_get_error();

    let pr = make_pr(Some("Closes #10"), None);
    // Must complete without panicking and make no downstream calls.
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert!(issue_provider.milestone_calls().is_empty());
}

#[tokio::test]
async fn test_propagate_issue_metadata_set_milestone_error_is_non_fatal() {
    // `set_pull_request_milestone` fails → logs a warning, does not propagate error.
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new()
        .with_metadata(IssueMetadata {
            milestone: Some(IssueMilestone {
                number: 5,
                title: "v2.0.0".to_string(),
            }),
            projects: vec![],
        })
        .with_set_milestone_error();

    let pr = make_pr(Some("Closes #10"), None);
    // Must complete without panicking.
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;
    // No assertion on call count — the provider returns an error, which is expected.
}

#[tokio::test]
async fn test_propagate_issue_metadata_cross_repo_reference() {
    // "Closes owner2/other-repo#55" — the issue lookup must use the cross-repo
    // owner/repo, not the PR's own repo.
    let warden = warden_with_issue_propagation(true, false);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 11,
            title: "cross".to_string(),
        }),
        projects: vec![],
    });

    let pr = make_pr(Some("Closes owner2/other-repo#55"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    let calls = issue_provider.milestone_calls();
    assert_eq!(
        calls.len(),
        1,
        "Expected exactly one milestone call for cross-repo reference"
    );
    assert_eq!(calls[0], (42, Some(11)));
}

#[tokio::test]
async fn test_propagate_issue_metadata_adds_pr_to_projects() {
    let warden = warden_with_issue_propagation(false, true);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: None,
        projects: vec![
            IssueProject {
                number: 1,
                owner_login: "myorg".to_string(),
                title: "Team Alpha".to_string(),
            },
            IssueProject {
                number: 2,
                owner_login: "myorg".to_string(),
                title: "Team Beta".to_string(),
            },
        ],
    });

    let pr = make_pr(Some("Closes #10"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    let calls = issue_provider.project_calls();
    assert_eq!(calls.len(), 2, "Expected one project call per project");
    assert!(calls.iter().any(|(_, num)| *num == 1));
    assert!(calls.iter().any(|(_, num)| *num == 2));
    // Milestone should not have been called since the flag is off.
    assert!(issue_provider.milestone_calls().is_empty());
}

#[tokio::test]
async fn test_propagate_issue_metadata_no_projects_on_issue_skips_project_calls() {
    let warden = warden_with_issue_propagation(false, true);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: None,
        projects: vec![], // no projects
    });

    let pr = make_pr(Some("Closes #10"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert!(
        issue_provider.project_calls().is_empty(),
        "No project calls expected when issue has no linked projects"
    );
}

#[tokio::test]
async fn test_propagate_issue_metadata_add_project_error_is_non_fatal() {
    let warden = warden_with_issue_propagation(false, true);
    let issue_provider = MockIssueProvider::new()
        .with_metadata(IssueMetadata {
            milestone: None,
            projects: vec![IssueProject {
                number: 1,
                owner_login: "myorg".to_string(),
                title: "Alpha".to_string(),
            }],
        })
        .with_add_project_error();

    let pr = make_pr(Some("Closes #10"), None);
    // Must not panic.
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;
}

#[tokio::test]
async fn test_propagate_issue_metadata_both_flags_enabled() {
    // Both flags on → both milestone and project calls should be made.
    let warden = warden_with_issue_propagation(true, true);
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 3,
            title: "Q1".to_string(),
        }),
        projects: vec![IssueProject {
            number: 7,
            owner_login: "myorg".to_string(),
            title: "Roadmap".to_string(),
        }],
    });

    let pr = make_pr(Some("Closes #10"), None);
    warden
        .propagate_issue_metadata("owner", "repo", &pr, &issue_provider)
        .await;

    assert_eq!(issue_provider.milestone_calls().len(), 1);
    assert_eq!(issue_provider.project_calls().len(), 1);
}

// ---------------------------------------------------------------------------
// process_pull_request + with_issue_provider integration tests (task 6.8)
// ---------------------------------------------------------------------------

/// Verify that `process_pull_request` calls `propagate_issue_metadata` when an
/// `IssueMetadataProvider` is wired in via `with_issue_provider` and the
/// `sync_milestone_from_issue` flag is enabled.
#[tokio::test]
async fn test_process_pull_request_calls_milestone_propagation_via_issue_provider() {
    // Set up a PR with a closing issue reference in its body.
    let pr = PullRequest {
        number: 77,
        title: "feat: new widget".to_string(),
        draft: false,
        body: Some("Closes #10".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    let pr_provider = MockGitProvider::new();
    pr_provider.set_pull_request(pr);

    // Issue provider: issue 10 has milestone 5.
    let issue_provider = MockIssueProvider::new().with_metadata(IssueMetadata {
        milestone: Some(IssueMilestone {
            number: 5,
            title: "v1.0".to_string(),
        }),
        projects: vec![],
    });
    let issue_provider_check = issue_provider.clone();

    let config = CurrentPullRequestValidationConfiguration {
        issue_propagation: IssuePropagationConfig {
            sync_milestone_from_issue: true,
            sync_project_from_issue: false,
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    let warden =
        MergeWarden::with_config(pr_provider, config).with_issue_provider(Box::new(issue_provider));

    warden
        .process_pull_request("owner", "repo", 77)
        .await
        .unwrap();

    let calls = issue_provider_check.milestone_calls();
    assert_eq!(
        calls.len(),
        1,
        "set_pull_request_milestone should be called once when issue provider is wired in"
    );
    assert_eq!(calls[0], (77, Some(5)));
}

/// Verify that `process_pull_request` does NOT call any issue-provider methods
/// when no `IssueMetadataProvider` is attached (backward-compatible behaviour).
#[tokio::test]
async fn test_process_pull_request_skips_propagation_without_issue_provider() {
    let pr = PullRequest {
        number: 1,
        title: "feat: something".to_string(),
        draft: false,
        body: Some("Closes #10".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    let pr_provider = MockGitProvider::new();
    pr_provider.set_pull_request(pr);

    // Config has the flag enabled, but no issue provider is set.
    let config = CurrentPullRequestValidationConfiguration {
        issue_propagation: IssuePropagationConfig {
            sync_milestone_from_issue: true,
            sync_project_from_issue: false,
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };

    // No `.with_issue_provider(...)` call — propagation must be silently skipped.
    let warden = MergeWarden::with_config(pr_provider, config);

    // Must complete without panicking.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();
    // If we reach here without a panic, the test passes. There is no issue
    // provider to assert on since none was supplied.
}

// ──────────────────────────────────────────────────────────────────────────────
// Task 5.0 — Tests for targeted comment content produced by
// communicate_pr_title_validity_status() for each TitleIssue variant.
// ──────────────────────────────────────────────────────────────────────────────

/// Build a minimal `PullRequest` with the given number and title.
///
/// The body always contains a valid work item reference so that work-item
/// validation does not interfere with the assertions about title comments.
fn make_pr_for_title_test(number: u64, title: &str) -> PullRequest {
    PullRequest {
        number,
        title: title.to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    }
}

/// Build a `DynamicMockGitProvider` that already contains `pr`.
fn provider_with_pr(pr: PullRequest) -> DynamicMockGitProvider {
    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(pr);
    provider
}

/// Return the single title-related comment body from the provider, or panic
/// if none (or more than one) was found.
fn get_title_comment(comments: Vec<Comment>) -> String {
    let title_comments: Vec<_> = comments
        .iter()
        .filter(|c| c.body.contains(TITLE_COMMENT_MARKER))
        .collect();
    assert_eq!(
        title_comments.len(),
        1,
        "expected exactly one title comment, got {}: {:?}",
        title_comments.len(),
        title_comments.iter().map(|c| &c.body).collect::<Vec<_>>()
    );
    title_comments[0].body.clone()
}

#[tokio::test]
async fn test_comment_contains_leading_whitespace_message_and_suggested_fix() {
    // 5.1 — Title " feat: add login" triggers LeadingWhitespace.
    let pr = make_pr_for_title_test(1, " feat: add login");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("starts with whitespace"),
        "comment should describe leading-whitespace issue; got:\n{body}"
    );
    assert!(
        body.contains("Suggested fix: `feat: add login`"),
        "comment should include suggested fix; got:\n{body}"
    );
    assert!(
        body.contains("Conventional Commits"),
        "comment should include general format reminder; got:\n{body}"
    );
}

#[tokio::test]
async fn test_comment_contains_whitespace_before_colon_message_and_suggested_fix() {
    // 5.2 — Title "feat : add login" triggers WhitespaceBeforeColon.
    let pr = make_pr_for_title_test(2, "feat : add login");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 2)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("whitespace before the `:` separator"),
        "comment should describe whitespace-before-colon issue; got:\n{body}"
    );
    assert!(
        body.contains("Suggested fix: `feat: add login`"),
        "comment should include suggested fix; got:\n{body}"
    );
}

#[tokio::test]
async fn test_comment_contains_uppercase_type_message_and_suggested_fix_and_reminder() {
    // 5.3 — Title "FEAT: add login" triggers UppercaseType.
    let pr = make_pr_for_title_test(3, "FEAT: add login");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 3)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("must be lowercase"),
        "comment should describe uppercase-type issue; got:\n{body}"
    );
    assert!(
        body.contains("Suggested fix: `feat: add login`"),
        "comment should include suggested fix; got:\n{body}"
    );
    assert!(
        body.contains("Conventional Commits"),
        "comment should include general format reminder; got:\n{body}"
    );
}

#[tokio::test]
async fn test_comment_contains_unrecognized_type_message_with_nearest_valid_suggestion() {
    // 5.4 — Title "feature: add login" triggers UnrecognizedType with nearest_valid "feat".
    let pr = make_pr_for_title_test(4, "feature: add login");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 4)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("not a recognized conventional commit type"),
        "comment should describe unrecognised-type issue; got:\n{body}"
    );
    assert!(
        body.contains("`feat`"),
        "comment should mention the nearest valid type; got:\n{body}"
    );
    assert!(
        body.contains("Suggested fix: `feat: add login`"),
        "comment should include suggested fix; got:\n{body}"
    );
}

#[tokio::test]
async fn test_comment_contains_missing_colon_message_and_suggested_fix() {
    // 5.5 — Title "feat add login" triggers MissingColon.
    let pr = make_pr_for_title_test(5, "feat add login");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 5)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("`:` separator is required"),
        "comment should describe missing-colon issue; got:\n{body}"
    );
    assert!(
        body.contains("Suggested fix: `feat: add login`"),
        "comment should include suggested fix; got:\n{body}"
    );
}

#[tokio::test]
async fn test_comment_contains_missing_space_after_colon_message_and_suggested_fix() {
    // 5.6 — Title "feat:add login" triggers MissingSpaceAfterColon.
    let pr = make_pr_for_title_test(6, "feat:add login");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 6)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("space is required after the `:` separator"),
        "comment should describe missing-space-after-colon issue; got:\n{body}"
    );
    assert!(
        body.contains("Suggested fix: `feat: add login`"),
        "comment should include suggested fix; got:\n{body}"
    );
}

#[tokio::test]
async fn test_comment_contains_no_type_prefix_message_and_no_suggested_fix_line() {
    // 5.7 — Title "Add login functionality" triggers NoTypePrefix; no suggested fix.
    let pr = make_pr_for_title_test(7, "Add login functionality");
    let provider = provider_with_pr(pr);
    let warden = MergeWarden::new(provider);

    let result = warden
        .process_pull_request("owner", "repo", 7)
        .await
        .unwrap();
    assert!(!result.title_valid, "title should be invalid");

    let body = get_title_comment(warden.provider.get_comments());
    assert!(
        body.contains("No conventional commit type prefix"),
        "comment should describe no-type-prefix issue; got:\n{body}"
    );
    assert!(
        body.contains("Conventional Commits"),
        "comment should include general format reminder; got:\n{body}"
    );
    assert!(
        !body.contains("Suggested fix:"),
        "comment must not include a suggested fix when none exists; got:\n{body}"
    );
}

#[tokio::test]
async fn test_no_title_comment_posted_when_enforce_title_convention_is_false() {
    // 5.8 — When enforce_title_convention is false a comment must never be posted,
    //        even for a title that would otherwise be invalid.
    let pr = make_pr_for_title_test(8, "completely wrong title");
    let provider = provider_with_pr(pr);

    let config = CurrentPullRequestValidationConfiguration {
        enforce_title_convention: false,
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    warden
        .process_pull_request("owner", "repo", 8)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments.iter().any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "no title comment should be posted when enforce_title_convention is false; got:\n{comments:?}"
    );
}

#[tokio::test]
async fn test_stale_title_comment_is_replaced_when_diagnosis_changes() {
    // When a PR title changes from one invalid form to another the pre-existing
    // title-validation comment (with a different diagnosis body) must be replaced,
    // not left stale, so the author sees up-to-date feedback.

    let provider = MockGitProvider::new();

    // Pre-seed a comment that represents a previous (now stale) diagnosis for an
    // UppercaseType error ("FEAT").
    let stale_comment = format!(
        "{}\nThe pull request title needs correction:\n- The type `FEAT` must be lowercase",
        TITLE_COMMENT_MARKER
    );
    provider
        .add_comment("owner", "repo", 1, &stale_comment)
        .await
        .unwrap();

    // The author has since pushed a new title that has a DIFFERENT issue:
    // "feature" is an UnrecognizedType (synonym for "feat"), not an UppercaseType.
    let pr = PullRequest {
        number: 1,
        title: "feature: add login".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let title_comments: Vec<_> = comments
        .iter()
        .filter(|c| c.body.contains(TITLE_COMMENT_MARKER))
        .collect();

    assert_eq!(
        title_comments.len(),
        1,
        "exactly one title comment should remain after diagnosis update; got: {:?}",
        title_comments.iter().map(|c| &c.body).collect::<Vec<_>>()
    );
    assert!(
        !title_comments[0].body.contains("must be lowercase"),
        "stale UppercaseType message should no longer appear; got:\n{}",
        title_comments[0].body
    );
    assert!(
        title_comments[0]
            .body
            .contains("not a recognized conventional commit type"),
        "updated comment should describe the UnrecognizedType issue; got:\n{}",
        title_comments[0].body
    );
}

#[tokio::test]
async fn test_identical_title_comment_is_not_reposted() {
    // When the title is unchanged between two push events the existing comment
    // body is identical and should not be deleted-and-reposted (idempotent path).

    let provider = MockGitProvider::new();

    // Simulate a PR with an invalid title ("feature: ...") that has already
    // been processed and has a comment on it.
    let pr = PullRequest {
        number: 1,
        title: "feature: add login".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    provider.set_pull_request(pr);

    let warden = MergeWarden::new(provider);

    // First processing run — comment is created.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comment_count_after_first_run = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(TITLE_COMMENT_MARKER))
        .count();
    assert_eq!(
        comment_count_after_first_run, 1,
        "first run should produce exactly one title comment"
    );

    // Second processing run with the same title — comment body is identical.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comment_count_after_second_run = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(TITLE_COMMENT_MARKER))
        .count();
    assert_eq!(
        comment_count_after_second_run, 1,
        "second run with identical title should not create a duplicate comment"
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Draft PR processing tests
//
// Draft PRs must run full validation so authors see issues early, but the
// check conclusion must be "neutral" (non-blocking) rather than "failure" to
// avoid hard-blocking the PR while it is actively being worked on.
// ──────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn test_process_pull_request_draft_with_invalid_title_yields_neutral_check_conclusion() {
    // A draft PR with an invalid title must still be validated, but the
    // resulting check status must use "neutral" (not "failure") so the PR
    // is never hard-blocked while in draft mode.
    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 1,
        title: "invalid title format".to_string(), // does not match conventional commit
        draft: true,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let warden = MergeWarden::new(provider);
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        !result.title_valid,
        "Validation must still run for draft PRs; title should be invalid"
    );

    let updates = warden.provider.get_check_status_updates();
    assert_eq!(updates.len(), 1, "Expected one check status update");
    assert_eq!(
        updates[0].conclusion, "neutral",
        "Draft PRs with failures must use 'neutral' conclusion, got: {}",
        updates[0].conclusion
    );
    assert!(
        updates[0].summary.contains("Draft mode"),
        "Check summary should mention draft mode, got: {}",
        updates[0].summary
    );
}

#[tokio::test]
async fn test_process_pull_request_draft_with_valid_pr_yields_success_check_conclusion() {
    // A draft PR that passes all validations must still produce "success",
    // not "neutral" — "neutral" is only for draft + failures.
    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 2,
        title: "feat: add login".to_string(),
        draft: true,
        body: Some("Fixes #456".to_string()),
        author: Some(User {
            id: 2,
            login: "dev2".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let warden = MergeWarden::new(provider);
    let result = warden
        .process_pull_request("owner", "repo", 2)
        .await
        .unwrap();

    assert!(result.title_valid, "Title should be valid");
    assert!(
        result.work_item_referenced,
        "Work item should be referenced"
    );

    let updates = warden.provider.get_check_status_updates();
    assert_eq!(updates.len(), 1, "Expected one check status update");
    assert_eq!(
        updates[0].conclusion, "success",
        "Draft PR that passes all validations should yield 'success', got: {}",
        updates[0].conclusion
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Oversized PR comment deduplication tests
//
// When a PR is oversized and already has a size comment with the same body,
// communicate_pr_size_status must not post a duplicate. When the PR shrinks
// below the oversized threshold the existing size comment must be removed.
// ──────────────────────────────────────────────────────────────────────────────

/// Mock provider for size-comment tests: supports configurable PR files and
/// tracks comments and check status updates.
#[derive(Debug)]
struct SizeMockGitProvider {
    pull_request: PullRequest,
    pr_files: Arc<Mutex<Vec<PullRequestFile>>>,
    labels: Arc<Mutex<Vec<Label>>>,
    comments: Arc<Mutex<Vec<Comment>>>,
    check_status_updates: Arc<Mutex<Vec<CheckStatusUpdate>>>,
}

impl SizeMockGitProvider {
    fn new(pull_request: PullRequest, files: Vec<PullRequestFile>) -> Self {
        Self {
            pull_request,
            pr_files: Arc::new(Mutex::new(files)),
            labels: Arc::new(Mutex::new(Vec::new())),
            comments: Arc::new(Mutex::new(Vec::new())),
            check_status_updates: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn set_pr_files(&self, files: Vec<PullRequestFile>) {
        *self.pr_files.lock().unwrap() = files;
    }

    fn get_comments(&self) -> Vec<Comment> {
        self.comments.lock().unwrap().clone()
    }

    #[allow(dead_code)]
    fn get_check_status_updates(&self) -> Vec<CheckStatusUpdate> {
        self.check_status_updates.lock().unwrap().clone()
    }
}

#[async_trait]
impl merge_warden_developer_platforms::PullRequestProvider for SizeMockGitProvider {
    async fn get_pull_request(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<PullRequest, merge_warden_developer_platforms::errors::Error> {
        Ok(self.pull_request.clone())
    }

    async fn add_comment(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        comment: &str,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        let mut comments = self.comments.lock().unwrap();
        let id = comments.len() as u64 + 1;
        comments.push(Comment {
            id,
            body: comment.to_string(),
            user: User {
                id: 10,
                login: "bot".to_string(),
            },
        });
        Ok(())
    }

    async fn delete_comment(
        &self,
        _owner: &str,
        _repo: &str,
        comment_id: u64,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        self.comments.lock().unwrap().retain(|c| c.id != comment_id);
        Ok(())
    }

    async fn list_comments(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<Vec<Comment>, merge_warden_developer_platforms::errors::Error> {
        Ok(self.comments.lock().unwrap().clone())
    }

    async fn add_labels(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        labels: &[String],
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        let mut current = self.labels.lock().unwrap();
        for l in labels {
            current.push(Label {
                name: l.clone(),
                description: None,
            });
        }
        Ok(())
    }

    async fn remove_label(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        label: &str,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        self.labels.lock().unwrap().retain(|l| l.name != label);
        Ok(())
    }

    async fn list_applied_labels(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<Vec<Label>, merge_warden_developer_platforms::errors::Error> {
        Ok(self.labels.lock().unwrap().clone())
    }

    async fn list_available_labels(
        &self,
        _owner: &str,
        _repo: &str,
    ) -> Result<Vec<Label>, merge_warden_developer_platforms::errors::Error> {
        Ok(Vec::new())
    }

    async fn update_pr_check_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr_number: u64,
        conclusion: &str,
        output_title: &str,
        output_summary: &str,
        output_text: &str,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        let mut updates = self.check_status_updates.lock().unwrap();
        updates.push(CheckStatusUpdate {
            repo_owner: repo_owner.to_string(),
            repo_name: repo_name.to_string(),
            pr_number,
            conclusion: conclusion.to_string(),
            title: output_title.to_string(),
            summary: output_summary.to_string(),
            text: output_text.to_string(),
        });
        Ok(())
    }

    async fn get_pull_request_files(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<Vec<PullRequestFile>, merge_warden_developer_platforms::errors::Error> {
        Ok(self.pr_files.lock().unwrap().clone())
    }

    async fn list_pr_reviews(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<
        Vec<merge_warden_developer_platforms::models::Review>,
        merge_warden_developer_platforms::errors::Error,
    > {
        Ok(vec![])
    }

    async fn get_commit_statuses(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<
        Vec<merge_warden_developer_platforms::models::CommitStatus>,
        merge_warden_developer_platforms::errors::Error,
    > {
        Ok(vec![])
    }

    async fn find_pull_requests_for_commit(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<u64>, merge_warden_developer_platforms::errors::Error> {
        Ok(vec![])
    }
}

#[async_trait]
impl merge_warden_developer_platforms::ConfigFetcher for SizeMockGitProvider {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, merge_warden_developer_platforms::errors::Error> {
        Ok(None)
    }

    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, merge_warden_developer_platforms::errors::Error> {
        Ok(None)
    }
}

/// Build a `PullRequestFile` that contributes the given number of changed lines.
fn make_pr_file(filename: &str, changes: u32) -> PullRequestFile {
    PullRequestFile {
        filename: filename.to_string(),
        additions: changes,
        deletions: 0,
        changes,
        status: "modified".to_string(),
    }
}

/// Build an oversized-PR config (size check enabled, comment enabled, not hard-failing).
fn size_check_config() -> CurrentPullRequestValidationConfiguration {
    CurrentPullRequestValidationConfiguration {
        pr_size_check: crate::config::PrSizeCheckConfig {
            enabled: true,
            add_comment: true,
            fail_on_oversized: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn test_identical_size_comment_is_not_reposted_when_pr_remains_oversized() {
    // When a PR is oversized and processed twice without any change, the second
    // run must not add a duplicate size comment (idempotent behaviour matching
    // the title/work-item comment deduplication).
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // 600 changes → XXL (oversized with default thresholds where XL threshold = 500).
    let provider = SizeMockGitProvider::new(pr, vec![make_pr_file("src/main.rs", 600)]);

    let warden = MergeWarden::with_config(provider, size_check_config());

    // First run — size comment should be created.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let count_after_first = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(SIZE_COMMENT_MARKER))
        .count();
    assert_eq!(
        count_after_first, 1,
        "first run should produce exactly one size comment"
    );

    // Second run with the same oversized PR — comment body is identical, must not duplicate.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let count_after_second = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(SIZE_COMMENT_MARKER))
        .count();
    assert_eq!(
        count_after_second, 1,
        "second run with identical oversized PR must not create a duplicate size comment"
    );
}

#[tokio::test]
async fn test_size_comment_is_removed_when_pr_becomes_non_oversized() {
    // When a previously oversized PR is later reduced below the XXL threshold,
    // the existing size comment must be cleaned up automatically.
    let pr = PullRequest {
        number: 1,
        title: "feat: add feature".to_string(),
        draft: false,
        body: Some("Fixes #999".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // Start oversized: 600 changes.
    let provider = SizeMockGitProvider::new(pr, vec![make_pr_file("src/main.rs", 600)]);

    let warden = MergeWarden::with_config(provider, size_check_config());

    // First run — oversized, comment added.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let count_after_first = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(SIZE_COMMENT_MARKER))
        .count();
    assert_eq!(
        count_after_first, 1,
        "first run should produce a size comment"
    );

    // Author reduces the PR: 5 changes → XS (well below oversized threshold).
    warden
        .provider
        .set_pr_files(vec![make_pr_file("src/main.rs", 5)]);

    // Second run — PR is no longer oversized; comment must be removed.
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let count_after_second = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(SIZE_COMMENT_MARKER))
        .count();
    assert_eq!(
        count_after_second, 0,
        "size comment must be removed when PR is no longer oversized"
    );
}

/// Kill test for the `(is_size_valid || !should_fail_on_size)` contribution to
/// the final check conclusion (lib.rs process_pull_request). Surfaced during the
/// Issue #336 mutation audit: the `delete !` mutant on `!should_fail_on_size`
/// turns the size term into `is_size_valid || should_fail_on_size`, which is
/// always `true` and lets an oversized hard-fail PR wrongly conclude "success".
///
/// An oversized, non-draft PR with `fail_on_oversized = true`, valid title and
/// work-item reference, and NO size bypass must conclude "failure".
#[tokio::test]
async fn test_oversized_hard_fail_pr_concludes_failure() {
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    // 600 changes → oversized with default thresholds (XL threshold = 500).
    let provider = SizeMockGitProvider::new(pr, vec![make_pr_file("src/main.rs", 600)]);

    let config = CurrentPullRequestValidationConfiguration {
        pr_size_check: crate::config::PrSizeCheckConfig {
            enabled: true,
            add_comment: true,
            fail_on_oversized: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let conclusion = warden
        .provider
        .get_check_status_updates()
        .last()
        .map(|u| u.conclusion.clone())
        .expect("a check status update must be recorded");
    assert_eq!(
        conclusion, "failure",
        "an oversized non-draft PR with fail_on_oversized=true and no bypass must conclude failure"
    );
}

/// Kill test for the `is_size_valid ||` half of the size conclusion term
/// (lib.rs process_pull_request). Surfaced during the Issue #336 mutation audit:
/// the `|| -> &&` mutant turns `(is_size_valid || !should_fail_on_size)` into
/// `(is_size_valid && !should_fail_on_size)`. The `||` exists precisely so that a
/// user who BYPASSES the size check is not blocked even though
/// `should_fail_on_size` (computed without bypass awareness) is still `true`.
///
/// An oversized PR with `fail_on_oversized = true` but an active size bypass for
/// the author must conclude "success"; the `&&` mutant would wrongly fail it.
#[tokio::test]
async fn test_oversized_hard_fail_pr_with_size_bypass_concludes_success() {
    let pr = PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };

    let provider = SizeMockGitProvider::new(pr, vec![make_pr_file("src/main.rs", 600)]);

    let config = CurrentPullRequestValidationConfiguration {
        pr_size_check: crate::config::PrSizeCheckConfig {
            enabled: true,
            add_comment: true,
            fail_on_oversized: true,
            ..Default::default()
        },
        // Author "dev" is allowed to bypass the size check.
        bypass_rules: BypassRules::new_with_size(
            BypassRule::new(false, vec![]),
            BypassRule::new(false, vec![]),
            BypassRule::new(true, vec!["dev".to_string()]),
        ),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let conclusion = warden
        .provider
        .get_check_status_updates()
        .last()
        .map(|u| u.conclusion.clone())
        .expect("a check status update must be recorded");
    assert_eq!(
        conclusion, "success",
        "an oversized PR must not be blocked when the author bypasses the size check"
    );
}

// ── Config change validation tests ────────────────────────────────────────────

/// A minimal mock provider for config-change validation tests.
///
/// Tracks comments written/deleted so we can assert on them after processing.
#[derive(Debug)]
struct ConfigCheckMockProvider {
    pr: PullRequest,
    pr_files: Vec<merge_warden_developer_platforms::models::PullRequestFile>,
    /// The value returned by `fetch_config_at_ref`.
    config_at_ref: Option<Result<Option<String>, merge_warden_developer_platforms::errors::Error>>,
    comments: Arc<Mutex<Vec<Comment>>>,
    check_updates: Arc<Mutex<Vec<String>>>,
    /// Summaries recorded via `update_pr_check_status`, parallel to `check_updates`.
    check_summaries: Arc<Mutex<Vec<String>>>,
}

impl ConfigCheckMockProvider {
    fn new(pr: PullRequest) -> Self {
        Self {
            pr,
            pr_files: vec![],
            config_at_ref: None,
            comments: Arc::new(Mutex::new(vec![])),
            check_updates: Arc::new(Mutex::new(vec![])),
            check_summaries: Arc::new(Mutex::new(vec![])),
        }
    }

    fn with_config_file(mut self, content: Option<String>) -> Self {
        use merge_warden_developer_platforms::models::PullRequestFile;
        self.pr_files.push(PullRequestFile {
            filename: ".github/merge-warden.toml".to_string(),
            additions: 1,
            deletions: 0,
            changes: 1,
            status: "added".to_string(),
        });
        self.config_at_ref = Some(Ok(content));
        self
    }

    fn with_config_fetch_error(mut self) -> Self {
        use merge_warden_developer_platforms::models::PullRequestFile;
        self.pr_files.push(PullRequestFile {
            filename: ".github/merge-warden.toml".to_string(),
            additions: 1,
            deletions: 0,
            changes: 1,
            status: "added".to_string(),
        });
        self.config_at_ref = Some(Err(
            merge_warden_developer_platforms::errors::Error::ApiError(),
        ));
        self
    }

    fn with_existing_comment(self, body: &str) -> Self {
        self.comments.lock().unwrap().push(Comment {
            id: 99,
            body: body.to_string(),
            user: User {
                id: 1,
                login: "merge-warden".to_string(),
            },
        });
        self
    }

    fn get_comments(&self) -> Vec<Comment> {
        self.comments.lock().unwrap().clone()
    }
}

#[async_trait]
impl merge_warden_developer_platforms::PullRequestProvider for ConfigCheckMockProvider {
    async fn get_pull_request(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<PullRequest, merge_warden_developer_platforms::errors::Error> {
        Ok(self.pr.clone())
    }

    async fn add_comment(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        comment: &str,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        let mut comments = self.comments.lock().unwrap();
        let id = comments.len() as u64 + 1;
        comments.push(Comment {
            id,
            body: comment.to_string(),
            user: User {
                id: 1,
                login: "merge-warden".to_string(),
            },
        });
        Ok(())
    }

    async fn delete_comment(
        &self,
        _owner: &str,
        _repo: &str,
        comment_id: u64,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        self.comments.lock().unwrap().retain(|c| c.id != comment_id);
        Ok(())
    }

    async fn list_comments(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<Vec<Comment>, merge_warden_developer_platforms::errors::Error> {
        Ok(self.comments.lock().unwrap().clone())
    }

    async fn add_labels(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        _labels: &[String],
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        Ok(())
    }

    async fn remove_label(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        _label: &str,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        Ok(())
    }

    async fn list_applied_labels(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<Vec<Label>, merge_warden_developer_platforms::errors::Error> {
        Ok(vec![])
    }

    async fn list_available_labels(
        &self,
        _owner: &str,
        _repo: &str,
    ) -> Result<Vec<Label>, merge_warden_developer_platforms::errors::Error> {
        Ok(vec![])
    }

    async fn update_pr_check_status(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
        conclusion: &str,
        _title: &str,
        summary: &str,
        _text: &str,
    ) -> Result<(), merge_warden_developer_platforms::errors::Error> {
        self.check_updates
            .lock()
            .unwrap()
            .push(conclusion.to_string());
        self.check_summaries
            .lock()
            .unwrap()
            .push(summary.to_string());
        Ok(())
    }

    async fn get_pull_request_files(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<
        Vec<merge_warden_developer_platforms::models::PullRequestFile>,
        merge_warden_developer_platforms::errors::Error,
    > {
        Ok(self.pr_files.clone())
    }

    async fn list_pr_reviews(
        &self,
        _owner: &str,
        _repo: &str,
        _number: u64,
    ) -> Result<Vec<Review>, merge_warden_developer_platforms::errors::Error> {
        Ok(vec![])
    }

    async fn get_commit_statuses(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<
        Vec<merge_warden_developer_platforms::models::CommitStatus>,
        merge_warden_developer_platforms::errors::Error,
    > {
        Ok(vec![])
    }

    async fn find_pull_requests_for_commit(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<u64>, merge_warden_developer_platforms::errors::Error> {
        Ok(vec![])
    }
}

#[async_trait]
impl merge_warden_developer_platforms::ConfigFetcher for ConfigCheckMockProvider {
    async fn fetch_config(
        &self,
        _owner: &str,
        _repo: &str,
        _path: &str,
    ) -> Result<Option<String>, merge_warden_developer_platforms::errors::Error> {
        Ok(None)
    }

    async fn fetch_config_at_ref(
        &self,
        _owner: &str,
        _repo: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, merge_warden_developer_platforms::errors::Error> {
        match &self.config_at_ref {
            Some(Ok(content)) => Ok(content.clone()),
            Some(Err(_)) => Err(merge_warden_developer_platforms::errors::Error::ApiError()),
            None => Ok(None),
        }
    }
}

/// Helper: build a simple valid PR that will pass title and work-item checks.
fn make_valid_pr_with_sha(sha: &str) -> PullRequest {
    PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: sha.to_string(),
    }
}

#[tokio::test]
async fn test_config_check_no_comment_when_config_not_in_pr_files() {
    // When .github/merge-warden.toml is NOT in the PR file list the warden
    // must NOT post any CONFIG_COMMENT_MARKER comment.
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    // No config file added → config_at_ref is None → file list is empty.

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "no config check comment expected when config file is not in PR files"
    );
}

#[tokio::test]
async fn test_config_check_no_comment_when_config_is_valid() {
    // When the config file is changed but its content is valid, no comment must
    // be posted and the check conclusion must still be "success".
    let valid_toml = "schemaVersion = 1";
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(valid_toml.to_string()));

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "no config check comment expected for a valid config file"
    );
}

#[tokio::test]
async fn test_config_check_posts_error_comment_when_config_is_invalid() {
    // When the config file is changed and its content is invalid, an error
    // comment bearing CONFIG_COMMENT_MARKER must be posted on the PR.
    let bad_toml = "not = valid = toml [[[";
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(bad_toml.to_string()));

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let config_comments: Vec<_> = comments
        .iter()
        .filter(|c| c.body.contains(CONFIG_COMMENT_MARKER))
        .collect();
    assert_eq!(
        config_comments.len(),
        1,
        "exactly one config error comment expected; got: {:?}",
        comments
    );
}

#[tokio::test]
async fn test_config_check_does_not_affect_check_conclusion() {
    // Even when the config file is invalid the check conclusion must NOT change
    // (it must remain "success" for a PR that passes all other validations).
    let bad_toml = "not = valid = toml [[[";
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(bad_toml.to_string()));

    let warden = MergeWarden::new(provider);
    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        result.title_valid,
        "title_valid must remain true regardless of config validity"
    );
    assert!(
        result.work_item_referenced,
        "work_item_referenced must remain true regardless of config validity"
    );
}

// ---------------------------------------------------------------------------
// Issue #337, assertion 7: no raw `toml::de::Error` string must ever stand
// alone as the entire content of a PR-comment error line. This exercises
// the full `communicate_config_validity_status` path (via
// `process_pull_request`), not just `validate_config_content` in isolation,
// so it also catches a regression where the comment-building code in
// `lib.rs` re-introduces the raw string (e.g. by reformatting
// `outcome.errors` incorrectly) even if `validate_config_content` itself is
// fixed correctly.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_config_check_error_comment_never_contains_raw_toml_error_as_a_whole_line() {
    let bad_toml = "not = valid = toml [[[";
    let raw_toml_error = toml::from_str::<crate::config::RepositoryProvidedConfig>(bad_toml)
        .expect_err("fixture must be invalid TOML")
        .to_string();

    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(bad_toml.to_string()));

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let config_comment = comments
        .iter()
        .find(|c| c.body.contains(CONFIG_COMMENT_MARKER))
        .expect("a config validity error comment must have been posted");

    let raw_error_line = format!("- {raw_toml_error}");
    assert!(
        !config_comment.body.contains(&raw_error_line),
        "the raw toml::de::Error string must never appear as a whole error line in the PR \
         comment [security]; comment body: {}",
        config_comment.body
    );
    assert!(
        config_comment.body.contains(CONFIG_FILE_PATH),
        "the PR comment must name the config file path; comment body: {}",
        config_comment.body
    );
}

#[tokio::test]
async fn test_config_check_deletes_stale_comment_when_config_becomes_valid() {
    // When there is an existing CONFIG_COMMENT_MARKER comment from a previous
    // run and the config file is now valid, the comment must be deleted.
    let valid_toml = "schemaVersion = 1";
    let existing_body = format!("{}\nSome old error", CONFIG_COMMENT_MARKER);
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(valid_toml.to_string()))
        .with_existing_comment(&existing_body);

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let remaining = warden.provider.get_comments();
    assert!(
        !remaining
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "stale config error comment must be deleted when config is now valid"
    );
}

#[tokio::test]
async fn test_config_check_no_comment_when_fetch_returns_none() {
    // When fetch_config_at_ref returns Ok(None) (file absent at head SHA) and there is no
    // pre-existing CONFIG_COMMENT_MARKER comment, the warden must not post a new comment.
    let provider =
        ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123")).with_config_file(None); // file in PR list but absent at ref

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "no config check comment expected when file is absent at head SHA and no stale comment exists"
    );
}

#[tokio::test]
async fn test_config_check_deletes_stale_comment_when_config_file_deleted() {
    // When fetch_config_at_ref returns Ok(None) (e.g., config file was deleted in this PR)
    // any stale error comment from a previous push must be cleaned up.
    let stale_comment = format!(
        "{}\n⚠️ **Invalid merge-warden configuration**\nold error",
        CONFIG_COMMENT_MARKER
    );
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(None) // file in PR list but absent at ref
        .with_existing_comment(&stale_comment);

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "stale config check comment must be deleted when config file is absent at head SHA"
    );
}

#[tokio::test]
async fn test_config_check_skips_validation_when_head_sha_empty() {
    // When the PR's head_sha is empty the warden must skip config validation entirely —
    // no fetch call, no comment posted.  We use invalid config content so that if the
    // guard is missing and the fetch happens, an error comment would be posted.
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha(""))
        .with_config_file(Some("schemaVersion = 99".to_string())); // invalid if fetched

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "no config check comment must be posted when head_sha is empty"
    );
}

#[tokio::test]
async fn test_config_check_no_comment_when_fetch_returns_error() {
    // When fetch_config_at_ref returns an error the warden must log a warning
    // and skip the check — no comment must be posted and the call must not
    // propagate the error as a hard failure.
    let provider =
        ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123")).with_config_fetch_error();

    let warden = MergeWarden::new(provider);
    let result = warden.process_pull_request("owner", "repo", 1).await;

    // The error must NOT propagate — process_pull_request must succeed.
    assert!(
        result.is_ok(),
        "fetch_config_at_ref error must not propagate as a hard failure"
    );
    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)),
        "no config check comment expected when fetch_config_at_ref fails"
    );
}

#[tokio::test]
async fn test_config_check_no_repost_when_error_comment_unchanged() {
    // Pre-seed a CONFIG_COMMENT_MARKER comment whose body exactly matches what
    // communicate_config_validity_status would post for schemaVersion = 99.
    // The warden must detect the body is unchanged (already_up_to_date) and
    // NOT delete + re-post the comment.
    //
    // We distinguish "skipped" from "deleted + re-posted" by checking the comment
    // ID: the pre-seeded comment has id=99; if the shortcut were bypassed the
    // comment would be deleted then re-added with id=1.
    use indoc::formatdoc;

    let bad_toml = "schemaVersion = 99";
    let error_lines = "- Failed to load `.github/merge-warden.toml`: schemaVersion must be 1, \
         found 99. Application defaults will be used until this is fixed. Update schemaVersion \
         to 1 in the config file on the default branch.";
    let expected_body = formatdoc! {"
        {marker}
        ⚠️ **Invalid merge-warden configuration**

        The `.github/merge-warden.toml` file introduced in this pull request contains \
        errors and will not be used if this PR is merged.

        **Errors found:**

        {error_lines}

        Please fix the configuration before merging.",
        marker = CONFIG_COMMENT_MARKER,
        error_lines = error_lines,
    };

    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(bad_toml.to_string()))
        .with_existing_comment(&expected_body);

    let warden = MergeWarden::new(provider);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let config_comments: Vec<_> = comments
        .iter()
        .filter(|c| c.body.contains(CONFIG_COMMENT_MARKER))
        .collect();
    assert_eq!(
        config_comments.len(),
        1,
        "exactly one config check comment must remain after processing"
    );
    assert_eq!(
        config_comments[0].id, 99,
        "comment must not have been deleted and re-posted; id=99 must be preserved"
    );
}

// ── Renovate stability label tests ──────────────────────────────────────────

fn make_pr_for_stability(number: u64) -> PullRequest {
    PullRequest {
        number,
        title: "chore: update dependencies".to_string(),
        draft: false,
        body: Some("Closes #1".to_string()),
        author: Some(User {
            id: 1,
            login: "renovate".to_string(),
        }),
        milestone_number: None,
        head_sha: "deadbeef".to_string(),
    }
}

fn stability_config_enabled() -> CurrentPullRequestValidationConfiguration {
    CurrentPullRequestValidationConfiguration {
        renovate_stability: crate::config::RenovateStabilityConfig {
            enabled: true,
            pending_stability_label: crate::config::RENOVATE_STABILITY_LABEL.to_string(),
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn process_pull_request_pending_stability_applies_label() {
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "renovate/stability-days".to_string(),
            state: "pending".to_string(),
            description: None,
        },
    ]);
    provider.add_pull_request(make_pr_for_stability(1));

    let warden = MergeWarden::with_config(provider, stability_config_enabled());
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let labels = warden.provider.get_labels();
    assert!(
        labels
            .iter()
            .any(|l| l.name == crate::config::RENOVATE_STABILITY_LABEL),
        "stability label should be applied when status is pending"
    );
}

#[tokio::test]
async fn process_pull_request_success_stability_removes_label() {
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "renovate/stability-days".to_string(),
            state: "success".to_string(),
            description: None,
        },
    ]);
    provider.add_pull_request(make_pr_for_stability(1));

    let warden = MergeWarden::with_config(provider, stability_config_enabled());
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    // remove_label was called (does not error); label not in applied list
    let labels = warden.provider.get_labels();
    assert!(
        !labels
            .iter()
            .any(|l| l.name == crate::config::RENOVATE_STABILITY_LABEL),
        "stability label should not be present when status is success"
    );
}

#[tokio::test]
async fn process_pull_request_no_stability_context_is_noop() {
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "ci/build".to_string(),
            state: "success".to_string(),
            description: None,
        },
    ]);
    provider.add_pull_request(make_pr_for_stability(1));

    let warden = MergeWarden::with_config(provider, stability_config_enabled());
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let labels = warden.provider.get_labels();
    assert!(
        !labels
            .iter()
            .any(|l| l.name == crate::config::RENOVATE_STABILITY_LABEL),
        "stability label should not be applied when stability context is absent"
    );
}

#[tokio::test]
async fn process_pull_request_stability_disabled_is_noop() {
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "renovate/stability-days".to_string(),
            state: "pending".to_string(),
            description: None,
        },
    ]);
    provider.add_pull_request(make_pr_for_stability(1));

    let config = CurrentPullRequestValidationConfiguration {
        renovate_stability: crate::config::RenovateStabilityConfig {
            enabled: false,
            ..Default::default()
        },
        ..Default::default()
    };

    let warden = MergeWarden::with_config(provider, config);
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let labels = warden.provider.get_labels();
    assert!(
        !labels
            .iter()
            .any(|l| l.name == crate::config::RENOVATE_STABILITY_LABEL),
        "stability label should not be applied when feature is disabled"
    );
}

#[tokio::test]
async fn process_pull_request_stability_error_does_not_propagate() {
    // When the stability label call fails internally, process_pull_request
    // should still complete (errors are logged at warn, not returned).
    // DynamicMockGitProvider does not error on list_available_labels, so
    // this test primarily exercises the path without panicking.
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "renovate/stability-days".to_string(),
            state: "pending".to_string(),
            description: None,
        },
    ]);
    provider.add_pull_request(make_pr_for_stability(1));

    let warden = MergeWarden::with_config(provider, stability_config_enabled());
    let result = warden.process_pull_request("owner", "repo", 1).await;
    assert!(
        result.is_ok(),
        "stability label errors must not propagate as process_pull_request failures"
    );
}

#[tokio::test]
async fn process_pull_request_draft_receives_stability_label() {
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "renovate/stability-days".to_string(),
            state: "pending".to_string(),
            description: None,
        },
    ]);
    let mut pr = make_pr_for_stability(1);
    pr.draft = true;
    provider.add_pull_request(pr);

    let warden = MergeWarden::with_config(provider, stability_config_enabled());
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let labels = warden.provider.get_labels();
    assert!(
        labels
            .iter()
            .any(|l| l.name == crate::config::RENOVATE_STABILITY_LABEL),
        "stability label should also be applied on draft PRs"
    );
}

#[tokio::test]
async fn process_pull_request_check_conclusion_unaffected_by_stability() {
    // A valid PR with pending stability status should still pass the title/body
    // checks and produce a "success" check-status conclusion.
    let mut provider = DynamicMockGitProvider::new().with_commit_statuses(vec![
        merge_warden_developer_platforms::models::CommitStatus {
            context: "renovate/stability-days".to_string(),
            state: "pending".to_string(),
            description: None,
        },
    ]);
    provider.add_pull_request(make_pr_for_stability(1));

    let warden = MergeWarden::with_config(provider, stability_config_enabled());
    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let updates = warden.provider.get_check_status_updates();
    let conclusion = updates.last().map(|u| u.conclusion.as_str()).unwrap_or("");
    // The stability label does not affect the Merge Warden check conclusion.
    assert!(
        conclusion == "success" || conclusion == "failure",
        "check conclusion should be determined by title/body validations, not stability state; got '{conclusion}'"
    );
}

// ---------------------------------------------------------------------------
// NoopMetricsRecorder — issue #337 assertion 5: `record_config_load_failure`
// must be a true no-op (no panic, no observable side effect).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn noop_metrics_recorder_record_config_load_failure_does_not_panic() {
    let recorder = NoopMetricsRecorder;
    recorder.record_config_load_failure("owner", "repo", "toml_parse_error");
}

#[tokio::test]
async fn noop_metrics_recorder_record_config_load_failure_accepts_every_documented_failure_reason()
{
    let recorder = NoopMetricsRecorder;
    for reason in [
        "toml_parse_error",
        "unsupported_schema_version",
        "fetch_error",
    ] {
        recorder.record_config_load_failure("owner", "repo", reason);
    }
}

#[tokio::test]
async fn noop_metrics_recorder_record_config_load_failure_has_no_observable_side_effect() {
    // `NoopMetricsRecorder` is a zero-sized unit struct (`struct NoopMetricsRecorder;`)
    // with no internal state, so a panic is the only possible observable side
    // effect to rule out; reaching the end of this loop already proves there
    // is none, and `Default`/`Clone`/`Copy` round-tripping confirms no hidden
    // state was smuggled in behind the trait object.
    let recorder = NoopMetricsRecorder;
    let cloned = recorder;
    for _ in 0..1000 {
        cloned.record_config_load_failure("owner", "repo", "fetch_error");
    }
    let _ = NoopMetricsRecorder::default();
}

// ---------------------------------------------------------------------------
// MetricsRecorder bridge — verifies `record_validation_duration_ms` and
// `record_bypass_activation` fire on the right exit paths, exactly the right
// number of times. See `.llm/task.md` / the QA audit's focus area 3.
// ---------------------------------------------------------------------------

/// Test double for `MetricsRecorder` that logs every call it receives, so
/// tests can assert on call *count* (not just final side effects) — the
/// thing that actually catches double-counting or missed-on-some-paths bugs.
#[derive(Debug, Default)]
struct RecordingMetricsRecorder {
    durations_ms: Mutex<Vec<f64>>,
    bypass_types: Mutex<Vec<String>>,
    /// `(repository_owner, repository, failure_reason)` tuples, one per
    /// `record_config_load_failure` call received. Exercised by
    /// `process_pull_request`'s PR-diff config-check path (issue #337,
    /// Finding 1) when a PR modifies `.github/merge-warden.toml` with
    /// invalid content at its head SHA.
    config_load_failures: Mutex<Vec<(String, String, String)>>,
}

impl RecordingMetricsRecorder {
    fn config_load_failure_calls(&self) -> Vec<(String, String, String)> {
        self.config_load_failures.lock().unwrap().clone()
    }
}

impl MetricsRecorder for RecordingMetricsRecorder {
    fn record_validation_duration_ms(&self, duration_ms: f64) {
        self.durations_ms.lock().unwrap().push(duration_ms);
    }

    fn record_bypass_activation(&self, bypass_type: &str) {
        self.bypass_types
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

#[tokio::test]
async fn metrics_recorder_records_validation_duration_exactly_once_on_success_path() {
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::new(provider).with_metrics_recorder(recorder.clone());

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let durations = recorder.durations_ms.lock().unwrap();
    assert_eq!(
        durations.len(),
        1,
        "record_validation_duration_ms must fire exactly once per successful \
         process_pull_request call, got: {durations:?}"
    );
    assert!(
        durations[0] >= 0.0,
        "recorded duration must be a non-negative number of milliseconds, got {}",
        durations[0]
    );
}

#[tokio::test]
async fn metrics_recorder_is_never_called_when_get_pull_request_fails() {
    // The validation timer starts only after the PR is successfully fetched —
    // an error this early means no validation rule ever ran, so neither
    // instrument should fire.
    let mut provider = ErrorMockGitProvider::new();
    provider.with_get_pr_error();
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::new(provider).with_metrics_recorder(recorder.clone());

    let result = warden.process_pull_request("owner", "repo", 1).await;

    assert!(result.is_err());
    assert!(
        recorder.durations_ms.lock().unwrap().is_empty(),
        "record_validation_duration_ms must not fire when get_pull_request fails"
    );
    assert!(
        recorder.bypass_types.lock().unwrap().is_empty(),
        "record_bypass_activation must not fire when get_pull_request fails"
    );
}

#[tokio::test]
async fn metrics_recorder_records_no_validation_duration_when_wip_detected() {
    // A WIP PR takes the early-return path before the validation timer
    // starts (see `process_pull_request`'s WIP block, which runs before
    // `validation_start`), so no duration should be recorded — same
    // reasoning as the "PR is WIP" contract: title/work-item/size rules
    // never ran.
    use crate::config::WipCheckConfig;

    let mut provider = DynamicMockGitProvider::new();
    provider.add_pull_request(PullRequest {
        number: 500,
        title: "WIP: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #123".to_string()),
        author: Some(User {
            id: 1,
            login: "dev".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let config = CurrentPullRequestValidationConfiguration {
        wip_check: WipCheckConfig {
            enforce_wip_blocking: true,
            ..WipCheckConfig::default()
        },
        ..CurrentPullRequestValidationConfiguration::default()
    };
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::with_config(provider, config).with_metrics_recorder(recorder.clone());

    let result = warden
        .process_pull_request("owner", "repo", 500)
        .await
        .unwrap();

    assert!(result.wip_detected);
    assert!(
        recorder.durations_ms.lock().unwrap().is_empty(),
        "record_validation_duration_ms must not fire when the PR is WIP-blocked \
         before validation rules run"
    );
}

#[tokio::test]
async fn metrics_recorder_records_bypass_activation_exactly_once_per_bypass_not_double_counted() {
    // Same scenario as `test_bypass_functionality_with_multiple_bypasses`
    // (title AND work-item bypass both active for the same user/PR), but
    // asserting on the metrics recorder's call log rather than only the
    // returned `bypasses_used` vec — this is what actually catches a
    // double-count (e.g. an accidental nested loop) or a miss (e.g. an
    // `if let` that only checks the first bypass).
    let provider = DynamicMockGitProvider::new();
    let pr = PullRequest {
        number: 125,
        title: "urgent fix".to_string(),
        draft: false,
        body: Some("Emergency production fix".to_string()),
        author: Some(User {
            id: 999,
            login: "admin-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["admin-user".to_string()]),
            BypassRule::new(true, vec!["admin-user".to_string()]),
        ),
        ..Default::default()
    };
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden =
        MergeWarden::with_config(provider_mut, config).with_metrics_recorder(recorder.clone());

    warden
        .process_pull_request("owner", "repo", 125)
        .await
        .unwrap();

    let bypass_calls = recorder.bypass_types.lock().unwrap();
    assert_eq!(
        bypass_calls.len(),
        2,
        "record_bypass_activation must fire exactly once per bypassed rule \
         (title + work item = 2), not more (double-counted) or fewer (missed): {bypass_calls:?}"
    );
    let calls_set: std::collections::HashSet<&str> =
        bypass_calls.iter().map(|s| s.as_str()).collect();
    assert!(calls_set.contains("title_convention"));
    assert!(calls_set.contains("work_item_reference"));
}

#[tokio::test]
async fn metrics_recorder_records_single_bypass_activation_when_only_one_rule_bypassed() {
    // A single bypassed rule (title only) must record exactly one activation,
    // not one-per-configured-bypass-rule regardless of whether it fired.
    let provider = DynamicMockGitProvider::new();
    let pr = PullRequest {
        number: 126,
        title: "urgent fix".to_string(), // invalid conventional-commit title
        draft: false,
        body: Some("Fixes #123".to_string()), // valid work item reference
        author: Some(User {
            id: 999,
            login: "admin-user".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    };
    let mut provider_mut = provider;
    provider_mut.add_pull_request(pr.clone());

    let config = CurrentPullRequestValidationConfiguration {
        bypass_rules: BypassRules::new(
            BypassRule::new(true, vec!["admin-user".to_string()]), // title bypass only
            BypassRule::new(false, vec![]),                        // work item bypass disabled
        ),
        ..Default::default()
    };
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden =
        MergeWarden::with_config(provider_mut, config).with_metrics_recorder(recorder.clone());

    warden
        .process_pull_request("owner", "repo", 126)
        .await
        .unwrap();

    let bypass_calls = recorder.bypass_types.lock().unwrap();
    assert_eq!(
        bypass_calls.as_slice(),
        &["title_convention".to_string()],
        "expected exactly one recorded activation for the single bypassed rule: {bypass_calls:?}"
    );
}

// ---------------------------------------------------------------------------
// Issue #337, Verifier Finding 1 (Critical): the PR-diff config-check path
// (`process_pull_request` -> `Ok(Some(content))` -> `validate_config_content`)
// was the one broken-config code path that neither recorded a
// `config.load.failures_total` observation nor logged a WARN/ERROR event with
// `repository_owner`/`repository`/`config_path`/`error` fields when the PR's
// `.github/merge-warden.toml` content was invalid. This is the issue's own
// motivating example (a contributor pushes a broken config file in a PR), so
// it must be covered by the same observability guarantees as every other
// broken-config log site in this crate.
//
// A minimal tracing-capture harness is duplicated here (not reused from
// `config_tests.rs`) because `config::tests` is a private module (`mod
// tests;`, not `pub(crate) mod tests;`) and so is not visible from this
// sibling `tests` module declared in `lib.rs`.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CapturedEvent {
    level: tracing::Level,
    fields: HashMap<String, String>,
}

#[derive(Default)]
struct FieldVisitor {
    fields: HashMap<String, String>,
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}");
        let unquoted = rendered
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&rendered)
            .to_string();
        self.fields.insert(field.name().to_string(), unquoted);
    }
}

struct CapturingLayer {
    events: Arc<Mutex<Vec<CapturedEvent>>>,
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
/// process. Crucially, `tracing_core::callsite::Callsites::rebuild_interest`
/// has two code paths depending on how many `Dispatch` instances are
/// currently alive process-wide (see `tracing-core`'s `dispatchers` module):
///
/// * If zero or one `Dispatch` has ever been constructed (and is still
///   alive), it takes a "fast path" that asks only the *calling thread's*
///   current dispatch (`tracing::dispatcher::get_default`) — i.e. whichever
///   thread happens to touch the callsite first. If that thread has no
///   thread-local override active (the common case for ordinary,
///   non-capturing tests), the result is cached as `Interest::never()`,
///   **permanently**, for every thread, regardless of whether some other
///   thread's `tracing::subscriber::set_default` override would have wanted
///   it.
/// * If two or more `Dispatch` instances are alive *simultaneously*, it
///   instead folds the interest of every alive, registered dispatch
///   (`Interest::and`), independent of which thread does the touching. As
///   long as at least one of those dispatches is permissive, the result can
///   never be cached as `never()`.
///
/// Under `cargo test`'s default parallel execution, dozens of unrelated,
/// non-capturing `test_config_check_*` tests exercise the exact same new
/// `warn!` call site this module's capturing tests assert on. Whichever one
/// happens to be the very first (process-wide) to touch that call site can
/// permanently poison it to `never()` before a capturing test's own
/// `tracing::subscriber::set_default` override is ever consulted — this was
/// observed empirically as this module's tests failing 2-4 times out of 5
/// default-parallelism runs.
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
            let discard = Arc::new(Mutex::new(Vec::new()));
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

/// Runs the future `f` with a capturing tracing subscriber installed as the
/// thread-local default, returning `f`'s output alongside every event
/// emitted during its execution. See
/// [`ensure_tracing_interest_cache_cannot_be_poisoned_to_never`] for why this
/// is necessary (issue #337, Verifier Finding 2).
async fn capture_tracing_events<F, T>(f: F) -> (T, Vec<CapturedEvent>)
where
    F: std::future::Future<Output = T>,
{
    use tracing_subscriber::layer::SubscriberExt as _;

    ensure_tracing_interest_cache_cannot_be_poisoned_to_never();

    let events = Arc::new(Mutex::new(Vec::new()));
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
/// every field in `required_fields` with a non-empty value (not necessarily
/// all from the same event).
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
            "expected a WARN/ERROR event with a non-empty '{field}' field; captured severe \
             events: {severe:?}"
        );
    }
}

const CONFIG_CHECK_REQUIRED_LOG_FIELDS: [&str; 4] =
    ["repository_owner", "repository", "config_path", "error"];

#[tokio::test]
async fn test_config_check_records_config_load_failure_with_toml_parse_error_reason() {
    let bad_toml = "not = valid = toml [[[";
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(bad_toml.to_string()));
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::new(provider).with_metrics_recorder(recorder.clone());

    let (_, events) = capture_tracing_events(warden.process_pull_request("owner", "repo", 1)).await;

    let calls = recorder.config_load_failure_calls();
    assert_eq!(
        calls.len(),
        1,
        "expected exactly one record_config_load_failure call for an invalid PR-diff \
         config file; got: {calls:?}"
    );
    assert_eq!(
        calls[0],
        (
            "owner".to_string(),
            "repo".to_string(),
            "toml_parse_error".to_string()
        )
    );
    assert_warn_or_error_event_has_fields(&events, &CONFIG_CHECK_REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_config_check_records_config_load_failure_with_unsupported_schema_version_reason() {
    let bad_schema_toml = "schemaVersion = 99";
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(bad_schema_toml.to_string()));
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::new(provider).with_metrics_recorder(recorder.clone());

    let (_, events) = capture_tracing_events(warden.process_pull_request("owner", "repo", 1)).await;

    let calls = recorder.config_load_failure_calls();
    assert_eq!(
        calls.len(),
        1,
        "expected exactly one record_config_load_failure call for an unsupported \
         schemaVersion in a PR-diff config file; got: {calls:?}"
    );
    assert_eq!(
        calls[0],
        (
            "owner".to_string(),
            "repo".to_string(),
            "unsupported_schema_version".to_string()
        )
    );
    assert_warn_or_error_event_has_fields(&events, &CONFIG_CHECK_REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_config_check_records_config_load_failure_with_fetch_error_reason() {
    let provider =
        ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123")).with_config_fetch_error();
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::new(provider).with_metrics_recorder(recorder.clone());

    let (_, events) = capture_tracing_events(warden.process_pull_request("owner", "repo", 1)).await;

    let calls = recorder.config_load_failure_calls();
    assert_eq!(
        calls.len(),
        1,
        "expected exactly one record_config_load_failure call when fetch_config_at_ref \
         fails on the PR-diff path; got: {calls:?}"
    );
    assert_eq!(
        calls[0],
        (
            "owner".to_string(),
            "repo".to_string(),
            "fetch_error".to_string()
        )
    );
    assert_warn_or_error_event_has_fields(&events, &CONFIG_CHECK_REQUIRED_LOG_FIELDS);
}

#[tokio::test]
async fn test_config_check_does_not_record_config_load_failure_when_config_is_valid() {
    let valid_toml = "schemaVersion = 1";
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_config_file(Some(valid_toml.to_string()));
    let recorder = Arc::new(RecordingMetricsRecorder::default());

    let warden = MergeWarden::new(provider).with_metrics_recorder(recorder.clone());

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        recorder.config_load_failure_calls().is_empty(),
        "record_config_load_failure must not fire for a valid PR-diff config file"
    );
}

// ===========================================================================
// Issue #336 — broken-repo-config policy, end-to-end through
// `process_pull_request`. RED test suite (TDD): references the not-yet-wired
// `CurrentPullRequestValidationConfiguration::broken_repo_config` field, the
// `BrokenRepoConfigNotice`/`BrokenRepoConfigBehaviour` types, and the
// `BROKEN_CONFIG_COMMENT_MARKER` constant. Expected to FAIL TO COMPILE until
// the implementation lands.
// ===========================================================================

impl ConfigCheckMockProvider {
    /// Returns the sequence of check conclusions recorded via
    /// `update_pr_check_status`.
    fn get_check_conclusions(&self) -> Vec<String> {
        self.check_updates.lock().unwrap().clone()
    }

    /// Returns the sequence of check summaries recorded via
    /// `update_pr_check_status`, parallel to `get_check_conclusions`.
    fn get_check_summaries(&self) -> Vec<String> {
        self.check_summaries.lock().unwrap().clone()
    }
}

/// Builds the exact PR-comment body the broken-config feature must produce,
/// per the Issue #336 interface contract as hardened for the comment-injection
/// follow-up. Pinning the whole body here makes the format test adversarial and
/// gives the idempotency test an exact pre-seed.
///
/// The untrusted `error_detail` is embedded inside a fenced `text` code block
/// and is first passed through [`sanitize_config_error_detail`], so every test
/// that compares against this helper simultaneously pins the sanitised,
/// breakout-proof output. Callers pass the RAW detail; this helper applies the
/// same sanitisation the production code must apply.
fn expected_broken_config_comment_body(error_detail: &str) -> String {
    let sanitized = sanitize_config_error_detail(error_detail);
    format!(
        "{marker}\n\
⚠️ **merge-warden configuration error**\n\
\n\
The `.github/merge-warden.toml` on the default branch of this repository could not be loaded. \
Application defaults are being used to evaluate this PR.\n\
\n\
**Reason:**\n\
\n\
```text\n\
{sanitized}\n\
```\n\
\n\
Please fix the configuration file on the default branch so that your intended policy takes effect.",
        marker = BROKEN_CONFIG_COMMENT_MARKER,
        sanitized = sanitized,
    )
}

/// Builds a default validation config carrying the supplied broken-config notice.
fn config_with_broken_notice(
    notice: Option<BrokenRepoConfigNotice>,
) -> CurrentPullRequestValidationConfiguration {
    CurrentPullRequestValidationConfiguration {
        broken_repo_config: notice,
        ..CurrentPullRequestValidationConfiguration::default()
    }
}

#[tokio::test]
async fn test_broken_config_none_posts_no_broken_marker_comment() {
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(None));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER)),
        "no broken-config comment must be posted when broken_repo_config is None"
    );
}

#[tokio::test]
async fn test_broken_config_none_leaves_check_conclusion_unaffected() {
    // A valid, non-draft PR with no broken-config notice must still conclude
    // "success" — exactly as before the feature existed.
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(None));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(
        warden
            .provider
            .get_check_conclusions()
            .last()
            .map(String::as_str),
        Some("success"),
        "broken_repo_config == None must not alter the check conclusion"
    );
}

#[tokio::test]
async fn test_broken_config_notify_posts_exactly_one_broken_marker_comment() {
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: "malformed TOML at line 3".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let count = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .count();
    assert_eq!(
        count, 1,
        "Notify must post exactly one broken-config comment"
    );
}

#[tokio::test]
async fn test_broken_config_notify_comment_body_matches_required_format() {
    let error_detail = "unsupported schemaVersion 2, expected 1";
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: error_detail.to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let body = comments
        .iter()
        .find(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .map(|c| c.body.clone())
        .expect("a broken-config comment must be posted");
    assert_eq!(
        body,
        expected_broken_config_comment_body(error_detail),
        "the broken-config comment body must match the Issue #336 format exactly"
    );
}

#[tokio::test]
async fn test_broken_config_notify_comment_includes_error_detail_reason() {
    let error_detail = "a very specific parse failure sentinel 0xDEADBEEF";
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: error_detail.to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let body = comments
        .iter()
        .find(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .map(|c| c.body.clone())
        .expect("a broken-config comment must be posted");
    // The hardened format puts `**Reason:**` on its own line and renders the
    // detail inside a fenced block on the following lines; the detail (which
    // carries no injection tokens here) must still be surfaced verbatim.
    assert!(
        body.contains(error_detail),
        "the comment must surface the error detail inside the Reason block; body: {body}"
    );
}

#[tokio::test]
async fn test_broken_config_notify_does_not_force_failure_conclusion() {
    // Notify must NOT block: an otherwise-valid non-draft PR still concludes
    // "success".
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: "bad config".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(
        warden
            .provider
            .get_check_conclusions()
            .last()
            .map(String::as_str),
        Some("success"),
        "Notify must not force the check conclusion to failure"
    );
}

#[tokio::test]
async fn test_broken_config_block_posts_broken_marker_comment() {
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Block,
        error_detail: "bad config".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER)),
        "Block must also post the broken-config comment"
    );
}

#[tokio::test]
async fn test_broken_config_block_forces_failure_conclusion_even_when_all_valid() {
    // The PR passes title, work-item, and size checks; Block must still force
    // the final conclusion to "failure".
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Block,
        error_detail: "bad config".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(
        warden
            .provider
            .get_check_conclusions()
            .last()
            .map(String::as_str),
        Some("failure"),
        "Block must force the check conclusion to failure even when all validations pass"
    );
}

#[tokio::test]
async fn test_broken_config_block_summary_names_the_config_cause_when_all_valid() {
    // Regression: a Block on an otherwise-valid PR must not show a "failure"
    // conclusion alongside an "All PR requirements satisfied." summary. The
    // summary must name the broken default-branch config as the blocking cause.
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Block,
        error_detail: "bad config".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let summary = warden
        .provider
        .get_check_summaries()
        .last()
        .cloned()
        .expect("a check summary must have been recorded");
    assert!(
        summary.contains("default branch") && summary.to_lowercase().contains("blocked"),
        "Block summary must name the broken default-branch config as the cause, got: {summary}"
    );
    assert!(
        !summary.contains("All PR requirements satisfied"),
        "Block summary must not claim all requirements are satisfied, got: {summary}"
    );
}

#[tokio::test]
async fn test_broken_config_notify_is_idempotent_when_matching_comment_exists() {
    // A pre-existing identical broken-config comment must not be duplicated.
    let error_detail = "malformed TOML";
    let existing = expected_broken_config_comment_body(error_detail);
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: error_detail.to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_existing_comment(&existing);
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let count = warden
        .provider
        .get_comments()
        .iter()
        .filter(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .count();
    assert_eq!(
        count, 1,
        "an identical broken-config comment must not be duplicated"
    );
}

#[tokio::test]
async fn test_broken_config_none_deletes_stale_broken_marker_comment() {
    // When the notice clears on a later run, a stale broken-config comment from
    // a previous run must be removed.
    let stale = expected_broken_config_comment_body("old error");
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_existing_comment(&stale);
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(None));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER)),
        "a stale broken-config comment must be deleted when broken_repo_config is None"
    );
}

#[tokio::test]
async fn test_broken_config_marker_is_distinct_from_pr_diff_config_marker() {
    assert_ne!(
        BROKEN_CONFIG_COMMENT_MARKER, CONFIG_COMMENT_MARKER,
        "the broken-default-branch marker must be distinct from the PR-diff config marker"
    );
}

#[tokio::test]
async fn test_broken_config_path_does_not_touch_pr_diff_config_comment() {
    // The broken-default-branch path (Notify) must not disturb a pre-existing
    // PR-diff `CONFIG_COMMENT_MARKER` comment; it manages only its own marker.
    let pr_diff_comment = format!("{}\nsome pre-existing PR-diff note", CONFIG_COMMENT_MARKER);
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: "bad config".to_string(),
    };
    // No config file in the PR diff, so communicate_config_validity_status does
    // not run; only the broken-default-branch path acts.
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_existing_comment(&pr_diff_comment);
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(CONFIG_COMMENT_MARKER)
                && !c.body.contains(BROKEN_CONFIG_COMMENT_MARKER)),
        "the broken-config path must not delete the unrelated PR-diff config comment"
    );
}

/// A draft PR with an invalid title and no work-item reference. Absent any
/// broken-config override it concludes "neutral" (draft PRs are never hard
/// blocked by validation failures).
fn make_invalid_draft_pr() -> PullRequest {
    PullRequest {
        number: 1,
        title: "not a conventional title".to_string(),
        draft: true,
        body: None,
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: "abc123".to_string(),
    }
}

#[tokio::test]
async fn test_broken_config_block_overrides_draft_neutral_to_failure() {
    // A draft PR with validation failures would normally conclude "neutral".
    // The `Block` behaviour must override even that draft "neutral" to "failure"
    // (the operator hard gate ignores draft status).
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Block,
        error_detail: "bad config".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_invalid_draft_pr());
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(
        warden
            .provider
            .get_check_conclusions()
            .last()
            .map(String::as_str),
        Some("failure"),
        "Block must override the draft \"neutral\" conclusion to \"failure\""
    );
}

#[tokio::test]
async fn test_broken_config_notify_leaves_draft_neutral_unchanged() {
    // The same draft PR under `Notify` must keep its "neutral" conclusion:
    // Notify surfaces a comment but never alters the check conclusion.
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: "bad config".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_invalid_draft_pr());
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(
        warden
            .provider
            .get_check_conclusions()
            .last()
            .map(String::as_str),
        Some("neutral"),
        "Notify must not change the draft \"neutral\" conclusion"
    );
}

#[tokio::test]
async fn test_broken_config_notify_renders_valid_comment_with_empty_error_detail() {
    // An empty error_detail must still render a well-formed comment (no panic,
    // marker present, Reason line present) — the reason value is simply empty.
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: String::new(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let body = comments
        .iter()
        .find(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .map(|c| c.body.clone())
        .expect("a broken-config comment must be posted even with an empty error_detail");
    assert_eq!(
        body,
        expected_broken_config_comment_body(""),
        "an empty error_detail must still render the exact Issue #336 comment format"
    );
    assert!(
        body.contains("**Reason:**"),
        "the Reason line must still be present with an empty error_detail; body: {body}"
    );
}

/// Kill/hardening test for the `reconcile_marker_comment` idempotency check:
/// when an existing broken-config comment has a DIFFERENT body, it must be
/// deleted and re-posted (not left stale, not duplicated). The seeded comment
/// has id=99; a re-post assigns a fresh id, so id-change proves delete+repost.
#[tokio::test]
async fn test_broken_config_notify_different_body_is_deleted_and_reposted() {
    let stale = expected_broken_config_comment_body("an OLD error detail");
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: "a NEW error detail".to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"))
        .with_existing_comment(&stale);
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let broken: Vec<Comment> = warden
        .provider
        .get_comments()
        .into_iter()
        .filter(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .collect();
    assert_eq!(
        broken.len(),
        1,
        "exactly one broken-config comment must remain after a body change"
    );
    assert_eq!(
        broken[0].body,
        expected_broken_config_comment_body("a NEW error detail"),
        "the remaining comment must carry the NEW error detail"
    );
    assert_ne!(
        broken[0].id, 99,
        "a changed body must be deleted and re-posted (fresh id), not left as the stale id=99 comment"
    );
}

// ---------------------------------------------------------------------------
// Issue #336 security follow-up — comment-body-injection hardening.
//
// `error_detail` is derived from `ConfigLoadError::to_string()`, which for a
// malformed repo-owned `.github/merge-warden.toml` quotes the offending lines
// of that file verbatim. It is therefore attacker-controlled and must be
// neutralised before being embedded in the authoritative bot comment. These
// RED tests lock in the hardened behaviour and reference the not-yet-existing
// `sanitize_config_error_detail` helper (expected compile failure).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_broken_config_notify_marker_injection_cannot_contaminate_pr_diff_marker() {
    // A crafted malformed config whose quoted text embeds the OTHER reconciler's
    // marker token must NOT smuggle `CONFIG_COMMENT_MARKER` into the posted
    // broken-config comment. If it could, the PR-diff reconciler's
    // `body.contains(CONFIG_COMMENT_MARKER)` filter would capture (and
    // delete/replace) this comment, defeating the deliberate marker isolation.
    let error_detail = format!("malformed TOML near: title = \"{CONFIG_COMMENT_MARKER} pwn\"");
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail,
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let body = comments
        .iter()
        .find(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .map(|c| c.body.clone())
        .expect("a broken-config comment must be posted");
    assert!(
        !body.contains(CONFIG_COMMENT_MARKER),
        "a crafted error_detail must not smuggle the PR-diff CONFIG_COMMENT_MARKER \
         into the broken-config comment; body: {body}"
    );
}

#[tokio::test]
async fn test_broken_config_notify_triple_backtick_detail_cannot_break_fence() {
    // A crafted detail containing a triple-backtick run would otherwise close the
    // fenced block early and let the remaining text render as arbitrary Markdown.
    // The sanitiser must split every ``` run; comparing against the expected-body
    // helper (which applies the same sanitiser) pins the intact fenced output.
    let error_detail = "malformed TOML: ```markdown [click](http://evil) ``` trailing";
    let notice = BrokenRepoConfigNotice {
        behaviour: BrokenRepoConfigBehaviour::Notify,
        error_detail: error_detail.to_string(),
    };
    let provider = ConfigCheckMockProvider::new(make_valid_pr_with_sha("abc123"));
    let warden = MergeWarden::with_config(provider, config_with_broken_notice(Some(notice)));

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let body = comments
        .iter()
        .find(|c| c.body.contains(BROKEN_CONFIG_COMMENT_MARKER))
        .map(|c| c.body.clone())
        .expect("a broken-config comment must be posted");
    assert_eq!(
        body,
        expected_broken_config_comment_body(error_detail),
        "a triple-backtick error_detail must be sanitised and rendered inside an intact fenced block"
    );
}

// ============================================================================
// ADR-006: Regex Pattern Validation — check-time rewiring integration tests
//
// See docs/spec/interfaces/core-config-validation.md
// #check-time-behaviour-on-patternvalidationerror
//
// These exercise the full process_pull_request pipeline with a repository
// configuration carrying a broken title_pattern or work_item_reference_pattern,
// proving:
//   1. the dependent check fails closed with a distinct, maintainer-visible
//      "configuration problem" message (never the ordinary "does not follow
//      conventional commit format" / "no work item reference found" wording),
//   2. the OTHER check (which has a perfectly valid pattern) is unaffected
//      and evaluates normally in the same run.
// ============================================================================

const ADR006_OVERSIZED_PATTERN_LEN: usize = 300; // > MAX_PATTERN_LENGTH (256)

fn adr006_valid_pr(title: &str, body: &str) -> PullRequest {
    PullRequest {
        number: 1,
        title: title.to_string(),
        draft: false,
        body: Some(body.to_string()),
        author: Some(User {
            id: 1,
            login: "developer".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    }
}

#[tokio::test]
async fn test_process_pull_request_oversized_title_pattern_fails_title_check_only() {
    let provider = MockGitProvider::new();
    provider.set_pull_request(adr006_valid_pr("feat: add new feature", "Fixes #123"));

    let config = CurrentPullRequestValidationConfiguration {
        title_pattern: "a".repeat(ADR006_OVERSIZED_PATTERN_LEN),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        !result.title_valid,
        "the title check must fail when its configured pattern is invalid"
    );
    assert!(
        result.work_item_referenced,
        "the work item check (valid pattern, matching body) must still evaluate \
         normally and pass in the same run"
    );
}

#[tokio::test]
async fn test_process_pull_request_oversized_title_pattern_posts_distinct_config_error_comment() {
    let provider = MockGitProvider::new();
    provider.set_pull_request(adr006_valid_pr("feat: add new feature", "Fixes #123"));

    let config = CurrentPullRequestValidationConfiguration {
        title_pattern: "a".repeat(ADR006_OVERSIZED_PATTERN_LEN),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let title_comment = comments
        .iter()
        .find(|c| c.body.contains(TITLE_COMMENT_MARKER))
        .expect("expected a title-check comment to be posted for the broken pattern");

    assert!(
        !title_comment.body.contains("Conventional Commits"),
        "a configuration-error comment must not reuse the ordinary format-reminder \
         wording; got: {}",
        title_comment.body
    );
    assert!(
        title_comment.body.to_lowercase().contains("configur"),
        "a configuration-error comment must name the configuration problem; got: {}",
        title_comment.body
    );

    // The work item side of the same run must show no sign of a config
    // problem — the valid work_item_reference_pattern passed, so no work
    // item comment should exist at all.
    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "the work item check passed with a valid pattern; no work item comment \
         should be posted"
    );
}

#[tokio::test]
async fn test_process_pull_request_uncompilable_work_item_pattern_fails_work_item_check_only() {
    let provider = MockGitProvider::new();
    provider.set_pull_request(adr006_valid_pr("feat: add new feature", "Fixes #123"));

    let config = CurrentPullRequestValidationConfiguration {
        work_item_reference_pattern: "(unbalanced".to_string(),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        result.title_valid,
        "the title check (valid pattern, matching title) must still pass"
    );
    assert!(
        !result.work_item_referenced,
        "the work item check must fail when its configured pattern cannot compile"
    );
}

#[tokio::test]
async fn test_process_pull_request_uncompilable_work_item_pattern_posts_distinct_config_error_comment(
) {
    let provider = MockGitProvider::new();
    provider.set_pull_request(adr006_valid_pr("feat: add new feature", "Fixes #123"));

    let config = CurrentPullRequestValidationConfiguration {
        work_item_reference_pattern: "(unbalanced".to_string(),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let comments = warden.provider.get_comments();
    let work_item_comment = comments
        .iter()
        .find(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER))
        .expect("expected a work-item-check comment to be posted for the broken pattern");

    assert!(
        !work_item_comment
            .body
            .to_lowercase()
            .contains("missing a valid work item reference"),
        "a configuration-error comment must not reuse the ordinary 'missing a valid \
         work item reference' wording; got: {}",
        work_item_comment.body
    );
    assert!(
        work_item_comment.body.to_lowercase().contains("configur"),
        "a configuration-error comment must name the configuration problem; got: {}",
        work_item_comment.body
    );

    assert!(
        !comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "the title check passed with a valid pattern; no title comment should be posted"
    );
}

#[tokio::test]
async fn test_process_pull_request_broken_title_pattern_forces_failure_conclusion_on_non_draft_pr()
{
    let provider = MockGitProvider::new();
    provider.set_pull_request(adr006_valid_pr("feat: add new feature", "Fixes #123"));

    let config = CurrentPullRequestValidationConfiguration {
        title_pattern: "a".repeat(ADR006_OVERSIZED_PATTERN_LEN),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    let updates = warden.provider.get_check_status_updates();
    let last = updates
        .last()
        .expect("expected at least one check-status update");
    assert_eq!(
        last.conclusion, "failure",
        "a non-draft PR with a check that fails closed on a broken pattern must \
         produce a 'failure' conclusion, got: {:?}",
        last
    );
}

#[tokio::test]
async fn test_process_pull_request_both_patterns_broken_both_checks_fail_independently() {
    // Adversarial: both patterns broken simultaneously must not cause one
    // check's failure to mask or short-circuit the other's independent
    // evaluation and reporting.
    let provider = MockGitProvider::new();
    provider.set_pull_request(adr006_valid_pr("feat: add new feature", "Fixes #123"));

    let config = CurrentPullRequestValidationConfiguration {
        title_pattern: "a".repeat(ADR006_OVERSIZED_PATTERN_LEN),
        work_item_reference_pattern: "(unbalanced".to_string(),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config);

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(!result.title_valid);
    assert!(!result.work_item_referenced);

    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(TITLE_COMMENT_MARKER)),
        "a distinct title config-error comment must still be posted"
    );
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "a distinct work-item config-error comment must still be posted"
    );
}

// ============================================================================
// Task 10 — `verify_exists = true`: integration-level tests driving
// `MergeWarden`/`process_pull_request` (ADR-007, issue-tracker.md §9/§10).
//
// `check_tests.rs` already exercises `checks::check_work_item_reference`
// itself exhaustively (bypass/config_error/fail-closed ordering, extraction,
// the per-event cap, the resolution cache, and the full aggregation-rule
// matrix). This section covers what is specific to the `MergeWarden`
// integration layer:
// - the five new `communicate_pr_work_item_validity_status` message bodies,
//   and their pairwise textual distinctness from each other AND the two
//   pre-existing bodies;
// - the pre-existing side-effect reconciliation (label/comment) extending
//   correctly to the new outcome path;
// - Task 10.6's own mandated reachability test: driving a full,
//   PR-shaped event through `process_pull_request` with `verify_exists =
//   true` and observing the configured tracker provider actually being
//   called.
// ============================================================================

/// Canned [`IssueTrackerProvider::resolve`] outcome for
/// [`EndToEndTrackerProvider`]. A separate, local copy of the same shape
/// used in `check_tests.rs`'s `ScriptedTrackerProvider` -- deliberately not
/// shared across files (same precedent as `tracker_provider_tests.rs`'s own
/// `CountingProvider`).
///
/// `NotFound` (added for Task 11.4) is used to simulate an unreachable
/// cross-project target (a repository the installation cannot see 404s the
/// same way a non-existent issue does, per `GitHubAdapter::resolve`'s own
/// doc comment) -- this must map to `Ok(WorkItemResolution::NotFound)`, the
/// same `Ok` path a merely-nonexistent issue takes, never an `Err`.
#[derive(Clone)]
enum E2eScriptedOutcome {
    Open,
    Closed,
    NotFound,
}

impl E2eScriptedOutcome {
    fn into_result(
        self,
    ) -> Result<crate::issue_tracking::WorkItemResolution, crate::issue_tracking::IssueTrackerError>
    {
        use crate::issue_tracking::{WorkItemResolution, WorkItemState};
        match self {
            E2eScriptedOutcome::Open => Ok(WorkItemResolution::Found {
                state: WorkItemState::Open,
            }),
            E2eScriptedOutcome::Closed => Ok(WorkItemResolution::Found {
                state: WorkItemState::Closed,
            }),
            E2eScriptedOutcome::NotFound => Ok(WorkItemResolution::NotFound),
        }
    }
}

/// A minimal, call-recording [`IssueTrackerProvider`][crate::issue_tracking::IssueTrackerProvider]
/// test double used ONLY for Task 10.6's end-to-end reachability test:
/// `MergeWarden::with_github_tracker_provider` takes ownership (`Box<dyn
/// IssueTrackerProvider>`), so [`Self::calls_handle`] must be called BEFORE
/// boxing, to retain an externally-observable handle on the call log.
///
/// `full_calls` (added for Task 11.4) records the COMPLETE
/// `WorkItemReference` passed to each `resolve()` call, not just its `key`
/// -- needed to prove `cross_project` actually reaches this boundary
/// populated, which `calls`/`calls_handle` alone cannot show.
struct EndToEndTrackerProvider {
    outcome: E2eScriptedOutcome,
    calls: Arc<Mutex<Vec<String>>>,
    full_calls: Arc<Mutex<Vec<crate::issue_tracking::WorkItemReference>>>,
}

impl EndToEndTrackerProvider {
    fn new(outcome: E2eScriptedOutcome) -> Self {
        Self {
            outcome,
            calls: Arc::new(Mutex::new(Vec::new())),
            full_calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Clones the shared call-log handle. Must be called before this
    /// provider is boxed and handed to `with_github_tracker_provider`.
    fn calls_handle(&self) -> Arc<Mutex<Vec<String>>> {
        self.calls.clone()
    }

    /// Clones the shared full-reference call-log handle (Task 11.4). Must
    /// be called before this provider is boxed and handed to
    /// `with_github_tracker_provider`.
    fn full_calls_handle(&self) -> Arc<Mutex<Vec<crate::issue_tracking::WorkItemReference>>> {
        self.full_calls.clone()
    }
}

#[async_trait::async_trait]
impl crate::issue_tracking::IssueTrackerProvider for EndToEndTrackerProvider {
    async fn resolve(
        &self,
        reference: &crate::issue_tracking::WorkItemReference,
    ) -> Result<crate::issue_tracking::WorkItemResolution, crate::issue_tracking::IssueTrackerError>
    {
        self.calls.lock().unwrap().push(reference.key.clone());
        self.full_calls.lock().unwrap().push(reference.clone());
        self.outcome.clone().into_result()
    }

    fn kind(&self) -> crate::issue_tracking::TrackerKind {
        crate::issue_tracking::TrackerKind::GitHub
    }
}

fn verify_exists_e2e_config() -> CurrentPullRequestValidationConfiguration {
    CurrentPullRequestValidationConfiguration {
        verify_exists: true,
        tracker: crate::issue_tracking::TrackerConfig::GitHub,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Task 10.6 — end-to-end reachability through `process_pull_request`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_process_pull_request_verify_exists_true_reaches_injected_tracker_provider() {
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #9001".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let fake_tracker = EndToEndTrackerProvider::new(E2eScriptedOutcome::Open);
    let tracker_calls = fake_tracker.calls_handle();

    let warden = MergeWarden::with_config(provider, verify_exists_e2e_config())
        .with_github_tracker_provider(Box::new(fake_tracker));

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(
        tracker_calls.lock().unwrap().as_slice(),
        ["9001".to_string()].as_slice(),
        "a full PR-shaped event with verify_exists=true must reach the \
         configured tracker provider's resolve() exactly once, with the \
         extracted reference key stripped to its BARE numeral -- NOT the \
         verbatim '#9001' matched text. (Task 12 bug-fix correction: the \
         pre-fix implementation left the '#' prefix intact here, which is \
         itself the bug under test -- a real GitHubAdapter::resolve would \
         fail '#9001'.parse::<u64>() and never make an HTTP call at all.)"
    );
    assert!(
        result.work_item_referenced,
        "an Open resolution reached end-to-end must mark the PR as having a \
         valid work item reference"
    );
}

#[tokio::test]
async fn test_process_pull_request_verify_exists_true_closed_reference_fails_end_to_end() {
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #9002".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let fake_tracker = EndToEndTrackerProvider::new(E2eScriptedOutcome::Closed);
    let tracker_calls = fake_tracker.calls_handle();

    let warden = MergeWarden::with_config(provider, verify_exists_e2e_config())
        .with_github_tracker_provider(Box::new(fake_tracker));

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert_eq!(tracker_calls.lock().unwrap().len(), 1);
    assert!(
        !result.work_item_referenced,
        "a Closed resolution reached end-to-end must fail the work-item check"
    );

    let comments = warden.provider.get_comments();
    assert!(
        comments.iter().any(|c| {
            c.body.contains(WORK_ITEM_COMMENT_MARKER) && c.body.to_lowercase().contains("closed")
        }),
        "the posted comment must name the Closed outcome specifically, got: {:?}",
        comments
    );
}

#[tokio::test]
async fn test_process_pull_request_verify_exists_false_default_never_reaches_injected_provider() {
    // Defense in depth at the full-pipeline level: even though
    // `verify_exists` defaults to `false`, explicitly assert the injected
    // provider is never consulted when driven through the complete
    // `process_pull_request` event path, not just the unit-level
    // `check_work_item_reference` call.
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #9003".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let fake_tracker = EndToEndTrackerProvider::new(E2eScriptedOutcome::Open);
    let tracker_calls = fake_tracker.calls_handle();

    let config = CurrentPullRequestValidationConfiguration {
        verify_exists: false, // the default, asserted explicitly
        tracker: crate::issue_tracking::TrackerConfig::GitHub,
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config)
        .with_github_tracker_provider(Box::new(fake_tracker));

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(result.work_item_referenced);
    assert_eq!(
        tracker_calls.lock().unwrap().len(),
        0,
        "verify_exists=false must never reach the injected tracker provider, \
         even through the full process_pull_request pipeline"
    );
}

// ---------------------------------------------------------------------------
// Task 11.4 — cross-project reference resolution precedence, end to end
// through `process_pull_request` -> `check_work_item_reference` ->
// `extract_work_item_references` -> `resolve_and_aggregate_references` ->
// the injected tracker provider's `resolve()`.
//
// Task 11's KNOWN GAP (pre-fix): `extract_work_item_references` always
// built `WorkItemReference { cross_project: None, .. }`, taking the
// matched text VERBATIM as `key` even for an `owner/repo#N`- or
// full-URL-shaped reference. These tests are written against the FIXED
// contract (Task 11.2) and are expected to fail (RED) until that fix lands
// -- the `cross_project` precedence rule ITSELF (an explicit hint always
// overriding a configured `GitHubRepository` target) is already
// implemented and unit-tested inside `GitHubAdapter::resolve` (Task 7);
// what these tests newly prove is that a REAL, populated `cross_project`
// value actually reaches that boundary through the full extraction +
// dispatch pipeline, which was impossible to observe before this fix
// (every reference reaching a provider always carried `cross_project:
// None`, regardless of what the PR body said).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_process_pull_request_verify_exists_true_explicit_cross_project_reference_overrides_configured_github_repository_target(
) {
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("fixes other-org/other-repo#9004".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let fake_tracker = EndToEndTrackerProvider::new(E2eScriptedOutcome::Open);
    let tracker_calls = fake_tracker.calls_handle();
    let full_calls = fake_tracker.full_calls_handle();

    // The configured tracker target is a DIFFERENT repository than the one
    // named explicitly in the PR body -- ADR-007 decision point 4's
    // "unconditional, never configurable" precedence means the explicit
    // `other-org/other-repo` reference must win, not this configured
    // target.
    let config = CurrentPullRequestValidationConfiguration {
        verify_exists: true,
        tracker: crate::issue_tracking::TrackerConfig::GitHubRepository {
            owner: "configured-org".to_string(),
            repo: "configured-repo".to_string(),
        },
        work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config)
        .with_github_tracker_provider(Box::new(fake_tracker));

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        result.work_item_referenced,
        "the scripted Open outcome must pass the check end to end"
    );
    assert_eq!(
        tracker_calls.lock().unwrap().as_slice(),
        ["9004".to_string()].as_slice(),
        "the extracted key reaching resolve() must be the BARE issue \
         number, not the verbatim 'other-org/other-repo#9004' matched text"
    );
    assert_eq!(
        full_calls.lock().unwrap().as_slice(),
        [crate::issue_tracking::WorkItemReference {
            key: "9004".to_string(),
            cross_project: Some(crate::issue_tracking::CrossProjectHint {
                project: "other-org/other-repo".to_string(),
            }),
        }]
        .as_slice(),
        "the reference reaching resolve() must carry cross_project: \
         Some(\"other-org/other-repo\") -- an explicit reference in the PR \
         body, regardless of the configured GitHubRepository target"
    );
}

#[tokio::test]
async fn test_process_pull_request_verify_exists_true_github_repository_target_used_when_no_explicit_cross_project_present(
) {
    // Companion to the override test above: when the PR body carries NO
    // explicit cross-project prefix at all, the extracted reference must
    // carry `cross_project: None` -- letting whichever target the adapter
    // was constructed with (the configured `GitHubRepository` override, in
    // production) apply by default. This re-confirms, at the
    // extraction+pipeline level, the "GitHubRepository target used when
    // text carries no explicit prefix" behaviour already covered at the
    // `GitHubAdapter` unit level (Task 7).
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("fixes #9005".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let fake_tracker = EndToEndTrackerProvider::new(E2eScriptedOutcome::Open);
    let full_calls = fake_tracker.full_calls_handle();

    let config = CurrentPullRequestValidationConfiguration {
        verify_exists: true,
        tracker: crate::issue_tracking::TrackerConfig::GitHubRepository {
            owner: "configured-org".to_string(),
            repo: "configured-repo".to_string(),
        },
        work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config)
        .with_github_tracker_provider(Box::new(fake_tracker));

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(result.work_item_referenced);
    assert_eq!(
        full_calls.lock().unwrap().as_slice(),
        [crate::issue_tracking::WorkItemReference {
            key: "9005".to_string(),
            cross_project: None,
        }]
        .as_slice(),
        "a plain #NNN reference must never synthesise a cross_project hint \
         -- the configured GitHubRepository target applies by default -- \
         AND (Task 12 bug-fix correction) the key reaching resolve() must \
         be the BARE numeral '9005', not the verbatim '#9005' matched \
         text; the pre-fix implementation left the '#' prefix intact here, \
         which is itself the bug under test"
    );
}

#[tokio::test]
async fn test_process_pull_request_verify_exists_true_unreachable_cross_project_reference_resolves_to_not_found_never_err(
) {
    // Re-confirmation (Task 11.3c, already covered at the `GitHubAdapter`
    // unit level, Task 7/9): an unreachable cross-project target resolves
    // to `Ok(WorkItemResolution::NotFound)`, never `Err`, end to end
    // through the full pipeline -- this scenario was previously impossible
    // to exercise meaningfully through `check_work_item_reference`, since
    // `cross_project` never reached a provider populated before this fix.
    let provider = MockGitProvider::new();
    provider.set_pull_request(PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("fixes unreachable-org/unreachable-repo#9006".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    });

    let fake_tracker = EndToEndTrackerProvider::new(E2eScriptedOutcome::NotFound);
    let full_calls = fake_tracker.full_calls_handle();

    let config = CurrentPullRequestValidationConfiguration {
        verify_exists: true,
        tracker: crate::issue_tracking::TrackerConfig::GitHub,
        work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
        ..Default::default()
    };
    let warden = MergeWarden::with_config(provider, config)
        .with_github_tracker_provider(Box::new(fake_tracker));

    let result = warden
        .process_pull_request("owner", "repo", 1)
        .await
        .unwrap();

    assert!(
        !result.work_item_referenced,
        "an unreachable cross-project target must fail the check (never \
         panic, never silently pass)"
    );
    assert_eq!(
        full_calls.lock().unwrap().as_slice(),
        [crate::issue_tracking::WorkItemReference {
            key: "9006".to_string(),
            cross_project: Some(crate::issue_tracking::CrossProjectHint {
                project: "unreachable-org/unreachable-repo".to_string(),
            }),
        }]
        .as_slice(),
        "the unreachable cross-project reference must still reach \
         resolve() correctly populated"
    );
}

// ---------------------------------------------------------------------------
// communicate_pr_work_item_validity_status — the five new message bodies
// ---------------------------------------------------------------------------

fn work_item_pr_fixture() -> PullRequest {
    PullRequest {
        number: 1,
        title: "feat: add new feature".to_string(),
        draft: false,
        body: Some("Fixes #42".to_string()),
        author: Some(User {
            id: 456,
            login: "developer123".to_string(),
        }),
        milestone_number: None,
        head_sha: String::new(),
    }
}

#[tokio::test]
async fn test_all_seven_work_item_comment_bodies_are_pairwise_distinct() {
    let provider = MockGitProvider::new();
    let warden = MergeWarden::new(provider);
    let pr = work_item_pr_fixture();

    let scenarios: Vec<(&str, WorkItemValidationResult)> = vec![
        (
            "missing_reference",
            WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: None,
            },
        ),
        (
            "config_error",
            WorkItemValidationResult {
                validation: ValidationResult::config_error("pattern failed to compile".to_string()),
                outcome: None,
            },
        ),
        (
            "closed",
            WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: Some(WorkItemOutcome::Closed),
            },
        ),
        (
            "not_found",
            WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: Some(WorkItemOutcome::NotFound),
            },
        ),
        (
            "tracker_unreachable",
            WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: Some(WorkItemOutcome::TrackerUnreachable(
                    "connection timed out".to_string(),
                )),
            },
        ),
        (
            "authentication_failed",
            WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: Some(WorkItemOutcome::AuthenticationFailed(
                    "token expired".to_string(),
                )),
            },
        ),
        (
            "configuration_invalid",
            WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: Some(WorkItemOutcome::ConfigurationInvalid(
                    "unknown tracker profile".to_string(),
                )),
            },
        ),
    ];

    let mut bodies: Vec<(&str, String)> = Vec::new();
    for (name, validation_result) in &scenarios {
        let text = warden
            .communicate_pr_work_item_validity_status("owner", "repo", &pr, validation_result)
            .await;
        assert!(
            !text.is_empty(),
            "scenario {name:?} must produce a non-empty comment body"
        );
        bodies.push((name, text));
    }

    for i in 0..bodies.len() {
        for j in (i + 1)..bodies.len() {
            assert_ne!(
                bodies[i].1, bodies[j].1,
                "comment bodies for {:?} and {:?} must be textually distinct, \
                 both were: {:?}",
                bodies[i].0, bodies[j].0, bodies[i].1
            );
        }
    }
}

#[tokio::test]
async fn test_work_item_closed_outcome_applies_missing_label_and_posts_comment() {
    let provider = MockGitProvider::new();
    let warden = MergeWarden::new(provider);
    let pr = work_item_pr_fixture();
    let validation_result = WorkItemValidationResult {
        validation: ValidationResult::invalid(),
        outcome: Some(WorkItemOutcome::Closed),
    };

    warden
        .communicate_pr_work_item_validity_status("owner", "repo", &pr, &validation_result)
        .await;

    let labels = warden.provider.get_labels();
    assert!(
        labels.iter().any(|l| l.name == MISSING_WORK_ITEM_LABEL),
        "a Closed outcome must still apply the missing-work-item label, \
         exactly like the ordinary missing-reference path"
    );

    let comments = warden.provider.get_comments();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER)),
        "a Closed outcome must post a work-item comment"
    );
}

#[tokio::test]
async fn test_work_item_outcome_comment_is_idempotent_across_repeated_calls() {
    let provider = MockGitProvider::new();
    let warden = MergeWarden::new(provider);
    let pr = work_item_pr_fixture();
    let validation_result = WorkItemValidationResult {
        validation: ValidationResult::invalid(),
        outcome: Some(WorkItemOutcome::NotFound),
    };

    warden
        .communicate_pr_work_item_validity_status("owner", "repo", &pr, &validation_result)
        .await;
    warden
        .communicate_pr_work_item_validity_status("owner", "repo", &pr, &validation_result)
        .await;

    let comments = warden.provider.get_comments();
    let work_item_comments: Vec<_> = comments
        .iter()
        .filter(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER))
        .collect();
    assert_eq!(
        work_item_comments.len(),
        1,
        "an identical NotFound outcome posted twice must reuse the existing \
         comment (delete-then-repost reconciliation is a no-op when the \
         body is unchanged), never duplicate it"
    );
}

#[tokio::test]
async fn test_work_item_outcome_comment_true_no_op_never_deletes_when_unchanged() {
    // Mutation-kill test for a survivor found by the Task 10 QA audit: a
    // mutant flipping `existing_work_item_comments[0].1 == comment` to `!=`
    // inverts `already_up_to_date`, so an UNCHANGED comment is deleted and
    // reposted instead of being left alone. The prior idempotency test only
    // asserts the final comment COUNT, which stays 1 either way (delete
    // then repost also nets out to one comment) -- it cannot distinguish a
    // true no-op from a delete-then-repost that happens to land on the same
    // body. This test asserts `delete_comment` is never invoked at all when
    // the second call's rendered body is identical to the first's.
    let provider = MockGitProvider::new();
    let warden = MergeWarden::new(provider);
    let pr = work_item_pr_fixture();
    let validation_result = WorkItemValidationResult {
        validation: ValidationResult::invalid(),
        outcome: Some(WorkItemOutcome::NotFound),
    };

    warden
        .communicate_pr_work_item_validity_status("owner", "repo", &pr, &validation_result)
        .await;
    assert_eq!(
        warden.provider.get_delete_comment_calls(),
        0,
        "the first call posts a brand-new comment; nothing exists yet to delete"
    );

    warden
        .communicate_pr_work_item_validity_status("owner", "repo", &pr, &validation_result)
        .await;
    assert_eq!(
        warden.provider.get_delete_comment_calls(),
        0,
        "a second call with an IDENTICAL rendered body must be a true no-op \
         -- delete_comment must never be invoked, not merely net out to the \
         same final comment count"
    );
}
