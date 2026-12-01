#![deny(missing_docs)]
#![deny(clippy::missing_docs_in_private_items)]

//! # Merge Warden Core
//!
//! Core business logic for validating and managing pull requests according to
//! configurable rules.
//!
//! Merge Warden helps enforce consistent PR practices by validating:
//! - PR titles follow the Conventional Commits format
//! - PR descriptions reference work items or issues
//! - Automatic labeling based on PR content
//!
//! ## Example Usage
//!
//! ```rust,no_run
//! use merge_warden_developer_platforms::{ConfigFetcher, PullRequestProvider};
//! use merge_warden_core::{
//!     MergeWarden,
//!     config::{ BypassRules, CONVENTIONAL_COMMIT_REGEX, CurrentPullRequestValidationConfiguration, MISSING_WORK_ITEM_LABEL, TITLE_INVALID_LABEL, WORK_ITEM_REGEX }};
//! use anyhow::Result;
//!
//! async fn validate_pr<P: PullRequestProvider + ConfigFetcher + std::fmt::Debug>(provider: P) -> Result<()> {
//!     // Create a MergeWarden instance with default configuration
//!     let warden = MergeWarden::new(provider);
//!
//!     // Process a pull request
//!     let result = warden.process_pull_request("owner", "repo", 123).await?;
//!
//!     // Check the validation results
//!     if result.title_valid && result.work_item_referenced {
//!         println!("PR is valid and can be merged!");
//!     } else {
//!         println!("PR has validation issues that need to be fixed");
//!     }
//!
//!     // Labels added to the PR
//!     println!("Labels: {:?}", result.labels);
//!
//!     Ok(())
//! }
//!
//! // With custom configuration
//! async fn validate_pr_custom<P: PullRequestProvider + ConfigFetcher + std::fmt::Debug>(provider: P) -> Result<()> {
//!     // Create a custom configuration
//!     let config = CurrentPullRequestValidationConfiguration {
//!         enforce_title_convention: true,
//!         title_pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
//!         invalid_title_label: Some(TITLE_INVALID_LABEL.to_string()),
//!         enforce_work_item_references: true,
//!         work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
//!         missing_work_item_label: Some(MISSING_WORK_ITEM_LABEL.to_string()),
//!         bypass_rules: BypassRules::default(),
//!         pr_size_check: Default::default(),
//!         change_type_labels: None,
//!         ..Default::default()
//!     };
//!
//!     // Create a MergeWarden instance with custom configuration
//!     let warden = MergeWarden::with_config(provider, config);
//!
//!     // Process a pull request
//!     let result = warden.process_pull_request("owner", "repo", 123).await?;
//!
//!     Ok(())
//! }
//! ```

use checks::extract_any_issue_reference;
use indoc::formatdoc;
use merge_warden_developer_platforms::models::{Installation, PullRequest, Repository, Review};
use merge_warden_developer_platforms::{ConfigFetcher, IssueMetadataProvider, PullRequestProvider};
use std::sync::Arc;

pub mod checks;
pub mod config;
use config::BrokenRepoConfigBehaviour;
use config::BrokenRepoConfigNotice;
use config::CurrentPullRequestValidationConfiguration;
use config::BROKEN_CONFIG_COMMENT_MARKER;
use config::CONFIG_COMMENT_MARKER;
use config::SIZE_COMMENT_MARKER;
use config::TITLE_COMMENT_MARKER;
use config::WIP_COMMENT_MARKER;
use config::WORK_ITEM_COMMENT_MARKER;
use config::{
    validate_config_content, ConfigValidationOutcome, RepositoryProvidedConfig, CONFIG_FILE_PATH,
};

/// Error types and utilities for Merge Warden operations.
///
/// This module contains error types that can occur during pull request
/// validation, configuration parsing, and Git provider interactions.
pub mod errors;
use errors::MergeWardenError;
use serde::Deserialize;
use tracing::{debug, error, info, instrument, warn};

use tracker_provider::OpaqueGitHubTrackerProvider;

/// Tracker-agnostic issue-tracker abstraction (ADR-007), re-exported from
/// `merge_warden_issue_trackers`.
pub mod issue_tracking;

pub mod labels;
pub mod size;

/// Tracker-provider factory dispatch, the per-event reference-count cap, and
/// the `MergeWarden`-side GitHub-default-provider plumbing (Task 8.0 of the
/// issue-tracker abstraction, ADR-007 /
/// `docs/spec/interfaces/issue-tracker.md` §7/§10). See that module's own doc
/// comment for why `core` never constructs a concrete GitHub adapter itself.
pub mod tracker_provider;

pub mod validation_result;

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

/// Result of processing a pull request through Merge Warden.
///
/// Contains information about the validation status, any labels that were added,
/// and details about any bypass rules that were used during validation.
#[derive(Debug, Clone)]
pub struct CheckResult {
    /// Whether the PR title follows the Conventional Commits format or was bypassed
    pub title_valid: bool,

    /// Whether the PR description references a work item or issue
    pub work_item_referenced: bool,

    /// Whether the PR size validation passed
    pub size_valid: bool,

    /// Whether the PR was detected as a WIP (Work In Progress)
    pub wip_detected: bool,

    /// Labels that were added to the PR based on its content
    pub labels: Vec<String>,

    /// Information about any bypasses that were used during validation
    pub bypasses_used: Vec<validation_result::BypassInfo>,
}

/// Webhook payload structure for GitHub webhook events.
///
/// This struct represents the JSON payload received from GitHub webhooks
/// when pull request events occur. It contains the essential information
/// needed to process pull request events.
///
/// # Fields
///
/// * `action` - The type of action that triggered the webhook (e.g., "opened", "synchronize")
/// * `pull_request` - The pull request data, if available
/// * `repository` - The repository information
/// * `installation` - The GitHub App installation information, if applicable
///
/// # Examples
///
/// ```rust
/// use merge_warden_core::WebhookPayload;
/// use serde_json::from_str;
///
/// let json = r#"{
///     "action": "opened",
///     "pull_request": null,
///     "repository": null,
///     "installation": null
/// }"#;
///
/// let payload: WebhookPayload = from_str(json).expect("Failed to parse webhook payload");
/// assert_eq!(payload.action, "opened");
/// ```
#[derive(Deserialize)]
pub struct WebhookPayload {
    /// The action that triggered the webhook event
    pub action: String,

    /// The pull request data, if available in the webhook payload
    pub pull_request: Option<PullRequest>,

    /// The repository information from the webhook
    pub repository: Option<Repository>,

    /// The GitHub App installation information, if applicable
    pub installation: Option<Installation>,
}

/// Recipient for pull-request-processing metrics, injected into [`MergeWarden`]
/// without introducing an infrastructure dependency into this crate.
///
/// `crates/core` is domain logic and must not depend on any specific metrics
/// backend (OpenTelemetry, Prometheus, etc.) — see `docs/standards/code.md`
/// module organization. Callers that want real metrics (e.g.
/// `crates/server`) implement this trait against their own metrics type and
/// inject it via [`MergeWarden::with_metrics_recorder`]. When no recorder is
/// injected, [`NoopMetricsRecorder`] is used and every call is a no-op.
pub trait MetricsRecorder: Send + Sync + std::fmt::Debug {
    /// Records the time taken to run all validation rules for a single PR, in milliseconds.
    fn record_validation_duration_ms(&self, duration_ms: f64);

    /// Records a single bypass-rule activation for the given `bypass_type`
    /// (e.g. `"title_convention"`, `"work_item_reference"`).
    fn record_bypass_activation(&self, bypass_type: &str);

    /// Records a single configuration-load failure for `repository_owner`/`repository`.
    ///
    /// `failure_reason` MUST be one of `"toml_parse_error"`,
    /// `"unsupported_schema_version"`, or `"fetch_error"` — see
    /// `crates/core/src/config.rs`'s repo- and org-policy-config loading
    /// functions, as well as this crate's `process_pull_request`'s PR-diff
    /// config-change check, for the call sites that observe each reason.
    /// Backs the `config.load.failures_total` counter (see
    /// `docs/spec/operations/monitoring.md`).
    fn record_config_load_failure(
        &self,
        repository_owner: &str,
        repository: &str,
        failure_reason: &str,
    );
}

/// No-op [`MetricsRecorder`] used when no real recorder is injected.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopMetricsRecorder;

impl MetricsRecorder for NoopMetricsRecorder {
    fn record_validation_duration_ms(&self, _duration_ms: f64) {}
    fn record_bypass_activation(&self, _bypass_type: &str) {}
    fn record_config_load_failure(
        &self,
        _repository_owner: &str,
        _repository: &str,
        _failure_reason: &str,
    ) {
    }
}

/// Main struct for validating and managing pull requests.
///
/// `MergeWarden` is responsible for validating pull requests against configurable
/// rules and managing the associated side effects (comments, labels, etc.).
///
/// # Examples
///
/// ```rust,no_run
/// use merge_warden_developer_platforms::{ConfigFetcher, PullRequestProvider};
/// use merge_warden_core::MergeWarden;
/// use anyhow::Result;
///
/// async fn example<P: PullRequestProvider + ConfigFetcher + std::fmt::Debug>(provider: P) -> Result<()> {
///     // Create a new MergeWarden instance with default configuration
///     let warden = MergeWarden::new(provider);
///
///     // Process a pull request
///     let result = warden.process_pull_request("owner", "repo", 123).await?;
///
///     println!("PR validation result: {:?}", result);
///     Ok(())
/// }
/// ```
#[derive(Debug)]
pub struct MergeWarden<P: PullRequestProvider + std::fmt::Debug> {
    /// The pull request provider implementation (GitHub, GitLab, etc.)
    provider: P,

    /// The validation configuration settings for this instance
    config: CurrentPullRequestValidationConfiguration,

    /// Optional provider for fetching issue metadata and writing milestone/project
    /// updates back to pull requests. When `None`, `propagate_issue_metadata` is
    /// skipped regardless of the `issue_propagation` config flags.
    issue_provider: Option<Box<dyn IssueMetadataProvider>>,

    /// The pre-built default GitHub `IssueTrackerProvider` for this instance,
    /// used when `self.config.tracker` resolves to `TrackerKind::GitHub`
    /// (`verify_exists`, ADR-007). `None` until
    /// [`Self::with_github_tracker_provider`] is called — set at most once,
    /// by whoever constructs this `MergeWarden` (identical trust-boundary
    /// shape to `issue_provider` above), because each instance is already
    /// scoped to one repository/PR context for its whole lifetime. See
    /// [`tracker_provider::resolve_tracker_provider`] for why `core` never
    /// constructs a `GitHubAdapter` directly, and
    /// [`OpaqueGitHubTrackerProvider`] for why this field is not simply
    /// `Option<Box<dyn IssueTrackerProvider>>` (that trait has no `Debug`
    /// supertrait, unlike `IssueMetadataProvider`, which would otherwise
    /// break this struct's `#[derive(Debug)]`).
    github_tracker_provider: Option<OpaqueGitHubTrackerProvider>,

    /// Recipient for validation-duration and bypass-activation metrics.
    /// Defaults to [`NoopMetricsRecorder`]; see [`Self::with_metrics_recorder`].
    metrics_recorder: Arc<dyn MetricsRecorder>,
}

/// Renders the dedicated warning comment body used by
/// `communicate_pr_title_validity_status` and
/// `communicate_pr_work_item_validity_status` when the configured pattern
/// for the given field (`title_pattern` or `work_item_reference_pattern`)
/// itself failed validation (ADR-006): this is a configuration problem, not
/// a PR-content problem, so it replaces the ordinary diagnosis/missing-
/// reference body with a maintainer-facing message naming the broken field
/// and the underlying [`crate::config::PatternValidationError`] text.
fn config_error_comment_body(field_name: &str, config_error: &str) -> String {
    format!(
        "⚠️ The configured `{field_name}` in `{CONFIG_FILE_PATH}` is invalid \
         and could not be evaluated: {config_error}. A repository maintainer \
         must correct this pattern before this check can run."
    )
}

/// Renders the dedicated comment body for a `verify_exists = true` work-item
/// resolution failure (Task 10, ADR-007 point 8).
///
/// Each of the five [`checks::WorkItemOutcome`] variants renders a distinct
/// message, textually distinguishable from each other and from both the
/// ordinary missing-reference body and [`config_error_comment_body`]'s body
/// — required so a PR author (and any text-based test assertion) can tell,
/// from the comment alone, which of the five failure modes occurred.
fn work_item_outcome_comment_body(outcome: &checks::WorkItemOutcome) -> String {
    match outcome {
        checks::WorkItemOutcome::Closed => {
            "⚠️ The referenced work item exists but is **closed**. Reference an \
             open work item, or reopen the existing one, before this PR can be merged."
                .to_string()
        }
        checks::WorkItemOutcome::NotFound => {
            "⚠️ The referenced work item **could not be found** on the configured \
             issue tracker. Double-check the reference and the tracker configuration."
                .to_string()
        }
        checks::WorkItemOutcome::TrackerUnreachable(detail) => {
            format!(
                "⚠️ The configured issue tracker **could not be reached** while \
                 verifying the work item reference: {detail}. This may be a \
                 transient problem — try again shortly."
            )
        }
        checks::WorkItemOutcome::AuthenticationFailed(detail) => {
            format!(
                "⚠️ The configured issue tracker **rejected the credential** used \
                 to verify the work item reference: {detail}. A repository \
                 maintainer must correct the tracker credential/configuration."
            )
        }
        checks::WorkItemOutcome::ConfigurationInvalid(detail) => {
            format!(
                "⚠️ The configured work-item **tracker configuration is invalid** \
                 and could not be evaluated: {detail}. A repository maintainer \
                 must correct this configuration before this check can run."
            )
        }
    }
}

impl<P: PullRequestProvider + ConfigFetcher + std::fmt::Debug> MergeWarden<P> {
    /// Checks if the PR title follows the Conventional Commits format.
    ///
    /// This is a wrapper around the `checks::check_pr_title` function that returns
    /// detailed validation results including any bypass information.
    ///
    /// # Arguments
    ///
    /// * `pr` - The pull request to check
    ///
    /// # Returns
    ///
    /// A `TitleValidationResult` containing validation status, bypass information,
    /// and structured diagnosis when the title is invalid
    #[instrument(fields(rule_name = "title"))]
    fn check_title(&self, pr: &PullRequest) -> checks::TitleValidationResult {
        debug!(pull_request = pr.number, "Checking PR title");
        checks::check_pr_title(
            pr,
            self.config.bypass_rules.title_convention(),
            &self.config,
        )
    }

    /// Checks if the PR description references a work item or issue.
    ///
    /// This is a wrapper around the `checks::check_work_item_reference` function that returns
    /// detailed validation results including any bypass information.
    ///
    /// # Arguments
    ///
    /// * `pr` - The pull request to check
    /// * `repo_owner` - Owner of the repository the PR lives in (needed only
    ///   to derive the tracker-resolution-cache identity for a bare
    ///   `TrackerConfig::GitHub` selection; see
    ///   `checks::check_work_item_reference`'s own doc comment).
    /// * `repo_name` - Name of the repository the PR lives in. See `repo_owner`.
    ///
    /// # Returns
    ///
    /// A `checks::WorkItemValidationResult` containing validation status,
    /// bypass information, and (when `verify_exists = true` and resolution
    /// failed) a structured [`checks::WorkItemOutcome`].
    #[instrument(fields(rule_name = "work_item"))]
    async fn check_work_item_reference(
        &self,
        pr: &PullRequest,
        repo_owner: &str,
        repo_name: &str,
    ) -> checks::WorkItemValidationResult {
        debug!(
            pull_request = pr.number,
            "Checking work item reference in PR description"
        );
        checks::check_work_item_reference(
            pr,
            self.config.bypass_rules.work_item_convention(),
            &self.config,
            repo_owner,
            repo_name,
            self.github_tracker_provider.as_ref().map(|p| p.0.as_ref()),
        )
        .await
    }

    /// Checks the size of the PR based on file changes.
    ///
    /// This is a wrapper around the `checks::check_pr_size` function that returns
    /// detailed validation results.
    ///
    /// # Arguments
    ///
    /// * `pr_files` - List of files changed in the pull request
    /// * `user` - The user who created the pull request (for bypass checking)
    ///
    /// # Returns
    ///
    /// A `ValidationResult` containing size validation status
    #[instrument(fields(rule_name = "size"))]
    fn check_pr_size(
        &self,
        pr_files: &[merge_warden_developer_platforms::models::PullRequestFile],
        user: Option<&merge_warden_developer_platforms::models::User>,
    ) -> validation_result::ValidationResult {
        debug!("Checking PR size");
        checks::check_pr_size(
            pr_files,
            user,
            self.config.bypass_rules.size(),
            &self.config,
        )
    }

    /// Checks whether a pull request is marked as WIP (Work In Progress).
    ///
    /// Inspects the PR title and body against the configured WIP patterns.
    /// Returns `true` if any pattern matches. This check ignores bypass rules —
    /// WIP status can never be bypassed.
    ///
    /// # Arguments
    ///
    /// * `pr` - The pull request to inspect
    ///
    /// # Returns
    ///
    /// `true` if the PR is detected as WIP, `false` otherwise
    #[instrument(fields(rule_name = "wip"))]
    fn check_wip_status(&self, pr: &PullRequest) -> bool {
        for pattern in &self.config.wip_check.wip_title_patterns {
            if pr.title.contains(pattern.as_str()) {
                debug!(
                    pull_request = pr.number,
                    pattern = pattern.as_str(),
                    "WIP pattern matched in PR title"
                );
                return true;
            }
        }

        if let Some(body) = &pr.body {
            for pattern in &self.config.wip_check.wip_description_patterns {
                if body.contains(pattern.as_str()) {
                    debug!(
                        pull_request = pr.number,
                        pattern = pattern.as_str(),
                        "WIP pattern matched in PR description"
                    );
                    return true;
                }
            }
        }

        false
    }

    /// Manages state-lifecycle labels for a pull request.
    ///
    /// Determines the current PR state (`draft`, `in-review`, or `approved`) and
    /// calls [`labels::manage_pr_state_labels`] to apply the matching label while
    /// removing the other two.
    ///
    /// Does nothing when `config.pr_state_labels.enabled` is `false`.
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr` - The pull request being processed
    #[instrument]
    async fn communicate_pr_state_labels(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
    ) {
        if !self.config.pr_state_labels.enabled {
            return;
        }

        // Determine approval status from reviews.
        // Draft PRs cannot be approved (approval is irrelevant), so skip the API
        // call to avoid burning a GitHub rate-limit unit per draft event.
        let is_approved = if pr.draft {
            false
        } else {
            let reviews = self
                .provider
                .list_pr_reviews(repo_owner, repo_name, pr.number)
                .await
                .unwrap_or_default();

            // Take the most recent review per reviewer; the API returns reviews
            // oldest-first. A subsequent changes_requested review supersedes an
            // earlier approval from the same reviewer.
            let mut latest_by_user: std::collections::HashMap<u64, &Review> =
                std::collections::HashMap::new();
            for r in &reviews {
                latest_by_user.insert(r.user.id, r);
            }
            latest_by_user.values().any(|r| r.state == "approved")
        };

        if let Err(e) = labels::manage_pr_state_labels(
            &self.provider,
            repo_owner,
            repo_name,
            pr.number,
            pr.draft,
            is_approved,
            &self.config.pr_state_labels,
        )
        .await
        {
            warn!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                error = %e,
                "Failed to manage PR state labels"
            );
        }
    }

    /// Applies or removes the Renovate stability label for a pull request based
    /// on the current commit status for the `renovate/stability-days` context.
    ///
    /// Errors are logged at `warn` level and never propagated — this is a
    /// best-effort side-effect that must not block the overall PR check.
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr` - The pull request being processed
    #[instrument]
    async fn communicate_renovate_stability_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
    ) {
        if let Err(e) = labels::manage_renovate_stability_label(
            &self.provider,
            repo_owner,
            repo_name,
            pr.number,
            &pr.head_sha,
            &self.config.renovate_stability,
        )
        .await
        {
            warn!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                error = %e,
                "Failed to manage Renovate stability label"
            );
        }
    }

    /// Handles side effects for WIP status changes on a pull request.
    ///
    /// When `is_wip` is `true`:
    /// - Adds the configured WIP label (if not already present)
    /// - Posts a blocking comment with the unique `WIP_COMMENT_MARKER` (if not already present)
    ///
    /// When `is_wip` is `false`:
    /// - Removes the WIP label (if present)
    /// - Deletes any existing WIP comment identified by `WIP_COMMENT_MARKER`
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr` - The pull request being processed
    /// * `is_wip` - Whether the PR is currently in WIP state
    ///
    /// # Returns
    ///
    /// A status message string for inclusion in the check status output
    #[instrument]
    async fn communicate_wip_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        is_wip: bool,
    ) -> String {
        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pull_request = pr.number,
            is_wip = is_wip,
            "Updating pull request WIP status",
        );

        // Manage WIP label
        let label_result = labels::manage_wip_labels(
            &self.provider,
            repo_owner,
            repo_name,
            pr.number,
            is_wip,
            &self.config.wip_check.wip_label,
        )
        .await;

        if let Err(e) = label_result {
            warn!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                error = %e,
                "Failed to manage WIP label"
            );
        }

        if is_wip {
            // Check if WIP comment already exists
            let comments = self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await
                .unwrap_or_default();

            let has_comment = comments.iter().any(|c| c.body.contains(WIP_COMMENT_MARKER));

            if !has_comment {
                let mut pattern_lines = String::new();
                for pattern in &self.config.wip_check.wip_title_patterns {
                    pattern_lines.push_str(&format!("\n- `{pattern}` in the title"));
                }
                for pattern in &self.config.wip_check.wip_description_patterns {
                    pattern_lines.push_str(&format!("\n- `{pattern}` in the description"));
                }

                let comment_text = format!(
                    "\nThis pull request is marked as **Work In Progress (WIP)** and cannot be merged until the WIP status is removed.\n\nTo remove WIP status, update the PR title and/or description to remove the WIP markers.\n\nThe following patterns are configured as WIP markers:{pattern_lines}\n\nOnce all WIP markers are removed, the checks will automatically re-evaluate."
                );

                let comment = format!("{}{}", WIP_COMMENT_MARKER, comment_text);

                let result = self
                    .provider
                    .add_comment(repo_owner, repo_name, pr.number, &comment)
                    .await;

                match result {
                    Ok(_) => info!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pull_request = pr.number,
                        "Added WIP blocking comment to pull request"
                    ),
                    Err(e) => warn!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pull_request = pr.number,
                        error = e.to_string(),
                        "Failed to add WIP blocking comment to pull request"
                    ),
                }
            }

            "⛔ **WIP Detected**: This pull request is marked as Work In Progress and cannot be merged. Remove all WIP markers from the title or description to proceed.".to_string()
        } else {
            // Remove ALL WIP comments (no break — clean up any duplicates too).
            let comments = self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await
                .unwrap_or_default();

            for comment in comments {
                if comment.body.contains(WIP_COMMENT_MARKER) {
                    let result = self
                        .provider
                        .delete_comment(repo_owner, repo_name, comment.id)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "Removed WIP blocking comment from pull request"
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "Failed to remove WIP blocking comment from pull request"
                        ),
                    }
                }
            }

            String::new()
        }
    }

    /// Handles side effects for PR title validation.
    ///
    /// This method:
    /// - Adds or removes the invalid title label based on validation result
    /// - Adds or removes comments with suggestions for fixing the title
    /// - Logs bypass usage for audit trails when applicable
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr` - The pull request to validate
    /// * `validation_result` - The result of title validation including bypass information and diagnosis
    ///
    /// # Returns
    ///
    /// A `String` containing the comment text that was generated
    #[instrument]
    async fn communicate_pr_title_validity_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        validation_result: &checks::TitleValidationResult,
    ) -> String {
        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pull_request = pr.number,
            is_valid = validation_result.is_valid(),
            bypass_used = validation_result.was_bypassed(),
            "Updating the pull request to indicate title validation status",
        );

        // Skip if conventional commits are not enforced
        if !self.config.enforce_title_convention {
            debug!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                "Not validating the title of pull request",
            );
            return String::new();
        }

        // Log bypass usage for audit trail
        if let Some(bypass_info) = validation_result.bypass_info() {
            info!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                user = bypass_info.user,
                rule_type = ?bypass_info.rule_type,
                pr_title = pr.title,
                pr_author = pr.author.as_ref().map(|u| &u.login),
                "Validation bypass used"
            );
        }

        let is_valid = validation_result.is_valid();
        let was_bypassed = validation_result.was_bypassed();

        if !is_valid {
            // Check if PR already has the invalid title label
            let labels = (self
                .provider
                .list_applied_labels(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();
            debug!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                count = labels.len(),
                "Searched for existing labels",
            );

            if let Some(title_label) = &self.config.invalid_title_label {
                let has_invalid_title_label = labels.iter().any(|label| &label.name == title_label);

                if !has_invalid_title_label {
                    // Add invalid title label
                    let result = self
                        .provider
                        .add_labels(
                            repo_owner,
                            repo_name,
                            pr.number,
                            std::slice::from_ref(title_label),
                        )
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "The pull request title is invalid. Added a label to indicate the issue."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "The pull request title is invalid. Failed to add a label to indicate the issue."
                        ),
                    }
                }
            }

            let comments = (self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();

            // Collect ALL existing bot comments with TITLE_COMMENT_MARKER so we can
            // enforce the invariant: at most one such comment exists at any time.
            // Using find() (first-only) would leave any extra copies behind; using
            // filter() here means we can delete every stale instance in one pass.
            let existing_title_comments: Vec<(u64, String)> = comments
                .iter()
                .filter(|c| c.body.contains(TITLE_COMMENT_MARKER))
                .map(|c| (c.id, c.body.clone()))
                .collect();

            // Add comment with diagnosis and format reminder
            let format_reminder = "\
Your PR title does not follow the [Conventional Commits](https://www.conventionalcommits.org/) message format.\n\
- Supported types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert\n\
- Expected format: `<type>(<optional scope>): <description>`\n\
- Examples:\n\
    * feat(auth): add login functionality\n\
    * fix: resolve null pointer exception\n\
- For full details, see: https://www.conventionalcommits.org/\n\
\n\
Please update the PR title to match the conventional commit message guidelines.";

            let comment_text =
                if let Some(config_error) = validation_result.validation.config_error.as_ref() {
                    // ADR-006: the configured `title_pattern` itself is broken (too long or
                    // uncompilable) — this is a configuration problem, not a title-content
                    // problem, so it gets a dedicated message instead of the ordinary
                    // diagnosis-bullets + format-reminder body. `diagnose_pr_title` was
                    // never run in this case (see check_pr_title), so there is no
                    // diagnosis to render here.
                    config_error_comment_body("title_pattern", config_error)
                } else {
                    // Build the diagnosis section: one bullet per TitleIssue, optional suggested fix.
                    let mut diagnosis_section =
                        String::from("\nThe pull request title needs correction:\n");
                    if let Some(diagnosis) = validation_result.diagnosis.as_ref() {
                        for issue in &diagnosis.issues {
                            diagnosis_section.push_str(&format!("- {issue}\n"));
                        }
                        if let Some(fix) = &diagnosis.suggested_fix {
                            diagnosis_section.push_str(&format!("\nSuggested fix: `{fix}`"));
                        }
                    }
                    // Compose final comment: diagnosis section + separator + general format reminder.
                    format!("{diagnosis_section}\n\n{format_reminder}")
                };

            let comment = format!(
                "{prefix}{text}",
                prefix = TITLE_COMMENT_MARKER,
                text = comment_text
            );

            // Post or replace the comment:
            // - No prior comment → add new one.
            // - Exactly one prior comment with identical body → skip (idempotent).
            // - Any other situation (different body, or multiple copies) → delete ALL
            //   existing copies then post one fresh comment.
            let already_up_to_date =
                existing_title_comments.len() == 1 && existing_title_comments[0].1 == comment;

            if !already_up_to_date {
                // Delete every stale copy. Proceed with posting only when all deletes
                // succeed; if any fails we skip the new post to avoid accumulating more
                // duplicate comments.
                let mut all_deleted = true;
                for (existing_id, _) in &existing_title_comments {
                    if self
                        .provider
                        .delete_comment(repo_owner, repo_name, *existing_id)
                        .await
                        .is_err()
                    {
                        warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            comment_id = existing_id,
                            "Failed to delete stale title validation comment; skipping re-post to prevent duplicate."
                        );
                        all_deleted = false;
                    }
                }

                if all_deleted {
                    let result = self
                        .provider
                        .add_comment(repo_owner, repo_name, pr.number, &comment)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "The pull request title is invalid. Added a comment to indicate the issue."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "The pull request title is invalid. Failed to add a comment to indicate the issue."
                        ),
                    }
                }
            }

            comment_text
        } else {
            // Title validation passed (either valid or bypassed)

            // Check if PR has the invalid title label to remove it
            let labels = (self
                .provider
                .list_applied_labels(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();

            debug!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                count = labels.len(),
                "Searched for existing labels",
            );

            if let Some(title_label) = &self.config.invalid_title_label {
                let has_invalid_title_label = labels.iter().any(|label| &label.name == title_label);

                if has_invalid_title_label {
                    // Remove the invalid title label
                    let result = self
                        .provider
                        .remove_label(repo_owner, repo_name, pr.number, title_label)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "The pull request title is valid. Removed a label that was indicating the issue."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "The pull request title is valid. Failed to remove a label that was indicating the issue."
                        ),
                    }
                }
            }

            // Find and remove ALL existing invalid title comments.
            // Iterating the full list (no break) ensures duplicates accumulated from
            // prior bug runs are fully cleaned up, not just the first copy.
            let comments = (self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();

            for comment in comments {
                if comment.body.contains(TITLE_COMMENT_MARKER) {
                    let result = self
                        .provider
                        .delete_comment(repo_owner, repo_name, comment.id)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "Removed existing title validation comment."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "Failed to remove existing title validation comment."
                        ),
                    }
                }
            }

            // If validation was bypassed, add a bypass notification comment
            if was_bypassed {
                if let Some(bypass_info) = validation_result.bypass_info() {
                    let bypass_comment_text = formatdoc!(
                        r#"
                        ⚠️ **Title Validation Bypassed**

                        The PR title validation was bypassed for user `{user}`.
                        - Original title: `{title}`
                        - Bypass rule: {rule_type}
                        - Bypassed by: {user}

                        **Note**: This PR may not follow conventional commit format but was allowed due to bypass permissions.

                        ---
                        For more information about conventional commits, see: https://www.conventionalcommits.org/
                        "#,
                        user = bypass_info.user,
                        title = pr.title,
                        rule_type = bypass_info.rule_type
                    );

                    let comment = format!(
                        "{prefix}{text}",
                        prefix = TITLE_COMMENT_MARKER,
                        text = bypass_comment_text
                    );

                    let result = self
                        .provider
                        .add_comment(repo_owner, repo_name, pr.number, &comment)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            user = bypass_info.user,
                            "Added bypass notification comment for title validation."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "Failed to add bypass notification comment."
                        ),
                    }

                    return bypass_comment_text;
                }
            }

            String::new()
        }
    }

    /// Handles side effects for work item reference validation.
    ///
    /// This method:
    /// - Adds or removes the missing work item label based on validation result
    /// - Adds or removes comments with suggestions for adding work item references
    /// - Logs bypass usage for audit trails when applicable
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr` - The pull request to validate
    /// * `validation_result` - The result of work item validation including bypass information
    ///   and, when `verify_exists = true` resolution failed, a structured [`checks::WorkItemOutcome`]
    ///
    /// # Returns
    ///
    /// A `String` containing the comment text that was generated
    #[instrument]
    async fn communicate_pr_work_item_validity_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        validation_result: &checks::WorkItemValidationResult,
    ) -> String {
        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pull_request = pr.number,
            is_valid = validation_result.is_valid(),
            bypass_used = validation_result.was_bypassed(),
            "Updating the pull request to indicate work item validation status",
        );

        // Skip if work item references are not required
        if !self.config.enforce_work_item_references {
            return String::new();
        }

        // Log bypass usage for audit trail
        if let Some(bypass_info) = validation_result.bypass_info() {
            info!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                user = bypass_info.user,
                rule_type = ?bypass_info.rule_type,
                pr_title = pr.title,
                pr_author = pr.author.as_ref().map(|u| &u.login),
                "Validation bypass used"
            );
        }

        let is_valid = validation_result.is_valid();
        let was_bypassed = validation_result.was_bypassed();

        if !is_valid {
            // Check if PR already has the missing work item label
            let labels = (self
                .provider
                .list_applied_labels(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();
            debug!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                count = labels.len(),
                "Searched for existing labels",
            );

            if let Some(work_item_label) = &self.config.missing_work_item_label {
                let has_missing_work_item_label =
                    labels.iter().any(|label| &label.name == work_item_label);

                if !has_missing_work_item_label {
                    // Add missing work item label
                    let result = self
                        .provider
                        .add_labels(
                            repo_owner,
                            repo_name,
                            pr.number,
                            std::slice::from_ref(work_item_label),
                        )
                        .await;
                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "The pull request does not have a work item reference. Added a label to indicate the issue."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "The pull request does not have a work item reference. Failed to add a label to indicate the issue."
                        ),
                    }
                }
            }

            let comments = (self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();

            // Collect ALL existing work item comments for the same reason as the title
            // comment case: enforce at-most-one invariant.
            let existing_work_item_comments: Vec<(u64, String)> = comments
                .iter()
                .filter(|c| c.body.contains(WORK_ITEM_COMMENT_MARKER))
                .map(|c| (c.id, c.body.clone()))
                .collect();

            let comment_text =
                if let Some(config_error) = validation_result.validation.config_error.as_ref() {
                    // ADR-006: the configured `work_item_reference_pattern` itself is
                    // broken (too long or uncompilable) — a configuration problem, not
                    // a "no reference found" content problem, so it gets a dedicated
                    // message instead of the ordinary missing-reference body.
                    config_error_comment_body("work_item_reference_pattern", config_error)
                } else if let Some(outcome) = validation_result.outcome.as_ref() {
                    // Task 10 (ADR-007 point 8): `verify_exists = true` resolution
                    // failed for a reason distinct from "no reference text found at
                    // all" — render one of the five textually-distinguishable
                    // bodies instead of the ordinary missing-reference wording.
                    work_item_outcome_comment_body(outcome)
                } else {
                    r#"
The pull request body needs improvement:

The PR body is missing a valid work item reference.
- Supported formats:
    * Prefixes: fixes, closes, resolves, references, relates to
    * Work Item Identifiers: #XXX or GH-XXX
- Examples:
    * fixes #1234
    * closes GH-5678
    * resolves #9012
    * references GH-3456
    * relates to #7890

Please update the PR body to include a valid work item reference."#
                        .to_string()
                };
            let comment = format!(
                "{prefix}{text}",
                prefix = WORK_ITEM_COMMENT_MARKER,
                text = comment_text,
            );

            // Same logic as title: skip only when exactly one identical comment exists.
            let already_up_to_date = existing_work_item_comments.len() == 1
                && existing_work_item_comments[0].1 == comment;

            if !already_up_to_date {
                let mut all_deleted = true;
                for (existing_id, _) in &existing_work_item_comments {
                    if self
                        .provider
                        .delete_comment(repo_owner, repo_name, *existing_id)
                        .await
                        .is_err()
                    {
                        warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            comment_id = existing_id,
                            "Failed to delete stale work item validation comment; skipping re-post to prevent duplicate."
                        );
                        all_deleted = false;
                    }
                }

                if all_deleted {
                    let result = self
                        .provider
                        .add_comment(repo_owner, repo_name, pr.number, &comment)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "The pull request does not have a work item reference. Added a comment to indicate the issue."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "The pull request does not have a work item reference. Failed to add a comment to indicate the issue."
                        ),
                    }
                }
            }

            comment_text
        } else {
            // Work item validation passed (either valid or bypassed)

            // Check if PR has the missing work item label to remove it
            if let Some(work_item_label) = &self.config.missing_work_item_label {
                let labels = (self
                    .provider
                    .list_applied_labels(repo_owner, repo_name, pr.number)
                    .await)
                    .unwrap_or_default();

                debug!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr.number,
                    count = labels.len(),
                    "Searched for existing labels",
                );

                let has_missing_work_item_label =
                    labels.iter().any(|label| &label.name == work_item_label);

                if has_missing_work_item_label {
                    // Remove the missing work item label
                    let result = self
                        .provider
                        .remove_label(repo_owner, repo_name, pr.number, work_item_label)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "The pull request has a work item reference. Removed a label that was indicating the issue."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "The pull request has a work item reference. Failed to remove a label that was indicating the issue."
                        ),
                    }
                }
            }

            // Find and remove ALL existing work item comments (no break).
            let comments = (self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await)
                .unwrap_or_default();

            for comment in comments {
                if comment.body.contains(WORK_ITEM_COMMENT_MARKER) {
                    let result = self
                        .provider
                        .delete_comment(repo_owner, repo_name, comment.id)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            "Removed existing work item validation comment."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "Failed to remove existing work item validation comment."
                        ),
                    }
                }
            }

            // If validation was bypassed, add a bypass notification comment
            if was_bypassed {
                if let Some(bypass_info) = validation_result.bypass_info() {
                    let bypass_comment_text = formatdoc!(
                        r#"
                        ⚠️ **Work Item Validation Bypassed**

                        The work item reference validation was bypassed for user `{user}`.
                        - PR description may not contain required work item references
                        - Bypass rule: {rule_type}
                        - Bypassed by: {user}

                        **Note**: This PR was allowed to proceed without work item references due to bypass permissions.
                        "#,
                        user = bypass_info.user,
                        rule_type = bypass_info.rule_type
                    );

                    let comment = format!(
                        "{prefix}{text}",
                        prefix = WORK_ITEM_COMMENT_MARKER,
                        text = bypass_comment_text
                    );

                    let result = self
                        .provider
                        .add_comment(repo_owner, repo_name, pr.number, &comment)
                        .await;

                    match result {
                        Ok(_) => info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            user = bypass_info.user,
                            "Added bypass notification comment for work item validation."
                        ),
                        Err(e) => warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr.number,
                            error = e.to_string(),
                            "Failed to add bypass notification comment."
                        ),
                    }

                    return bypass_comment_text;
                }
            }

            String::new()
        }
    }

    /// Handles size labeling and comments for a pull request.
    ///
    /// This method:
    /// - Calculates PR size based on file changes
    /// - Applies appropriate size labels
    /// - Adds educational comments for oversized PRs if configured
    /// - Returns a status message for inclusion in the check status
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr_number` - The pull request number
    /// * `pr_files` - List of files changed in the PR
    ///
    /// # Returns
    ///
    /// A status message describing the size analysis result
    #[instrument]
    async fn communicate_pr_size_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr_number: u64,
        pr_files: &[merge_warden_developer_platforms::models::PullRequestFile],
    ) -> String {
        // Calculate size info
        let size_info = crate::size::PrSizeInfo::from_files_with_exclusions(
            pr_files,
            &self.config.pr_size_check.get_effective_thresholds(),
            &self.config.pr_size_check.excluded_file_patterns,
            self.config.pr_size_check.ignore_deletions,
        );

        // Apply size label
        let label_result = labels::manage_size_labels(
            &self.provider,
            repo_owner,
            repo_name,
            pr_number,
            &size_info,
            &self.config.pr_size_check.label_prefix,
        )
        .await;

        match label_result {
            Ok(Some(label)) => {
                debug!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    label = label,
                    "Applied size label"
                );
            }
            Err(e) => {
                warn!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    error = e.to_string(),
                    "Failed to apply size label"
                );
            }
            _ => {}
        }

        // Add comment for oversized PRs if configured, with deduplication to avoid
        // repeating the same comment on each PR update.
        if self.config.pr_size_check.add_comment {
            let existing_size_comments: Vec<(u64, String)> = {
                let comments = self
                    .provider
                    .list_comments(repo_owner, repo_name, pr_number)
                    .await
                    .unwrap_or_default();
                comments
                    .iter()
                    .filter(|c| c.body.contains(SIZE_COMMENT_MARKER))
                    .map(|c| (c.id, c.body.clone()))
                    .collect()
            };

            if size_info.is_oversized() {
                let comment_body = labels::generate_oversized_pr_comment(&size_info);
                let comment = format!("{}{}", SIZE_COMMENT_MARKER, comment_body);

                let already_up_to_date =
                    existing_size_comments.len() == 1 && existing_size_comments[0].1 == comment;

                if !already_up_to_date {
                    // Delete stale copies then post a fresh one.
                    let mut all_deleted = true;
                    for (existing_id, _) in &existing_size_comments {
                        if self
                            .provider
                            .delete_comment(repo_owner, repo_name, *existing_id)
                            .await
                            .is_err()
                        {
                            warn!(
                                repository_owner = repo_owner,
                                repository = repo_name,
                                pull_request = pr_number,
                                comment_id = existing_id,
                                "Failed to delete stale size comment; skipping re-post"
                            );
                            all_deleted = false;
                        }
                    }

                    if all_deleted {
                        match self
                            .provider
                            .add_comment(repo_owner, repo_name, pr_number, &comment)
                            .await
                        {
                            Ok(_) => {
                                info!(
                                    repository_owner = repo_owner,
                                    repository = repo_name,
                                    pull_request = pr_number,
                                    "Added oversized PR comment"
                                );
                            }
                            Err(e) => {
                                warn!(
                                    repository_owner = repo_owner,
                                    repository = repo_name,
                                    pull_request = pr_number,
                                    error = e.to_string(),
                                    "Failed to add oversized PR comment"
                                );
                            }
                        }
                    }
                }
            } else {
                // PR is no longer oversized — remove any existing size comments.
                for (existing_id, _) in &existing_size_comments {
                    if let Err(e) = self
                        .provider
                        .delete_comment(repo_owner, repo_name, *existing_id)
                        .await
                    {
                        warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr_number,
                            comment_id = existing_id,
                            error = e.to_string(),
                            "Failed to remove stale oversized PR comment"
                        );
                    } else {
                        info!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr_number,
                            "Removed stale oversized PR comment"
                        );
                    }
                }
            }
        }

        // Return status message
        format!(
            "PR size: {} ({} lines across {} files)",
            size_info.size_category.as_str().to_uppercase(),
            size_info.total_lines_changed,
            size_info.included_files.len()
        )
    }

    /// Determines and adds labels to a PR based on its content.
    ///
    /// This method analyzes the PR title and body to determine appropriate labels
    /// to add, such as feature, bug, documentation, etc. It supports both legacy
    /// hardcoded labeling and smart label detection based on repository configuration.
    ///
    /// Features:
    /// - Smart label detection using repository-specific label mappings
    /// - Fallback to hardcoded labels if smart detection fails
    /// - Performance monitoring and audit logging
    /// - Graceful error handling that doesn't block PR processing
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository
    /// * `repo_name` - The name of the repository
    /// * `pr` - The pull request to analyze
    ///
    /// # Returns
    ///
    /// A `Result` containing a vector of labels that were added to the PR
    #[instrument(
        fields(
            repository_owner = repo_owner,
            repository = repo_name,
            pr_number = pr.number,
            pr_title = %pr.title,
            smart_labeling_enabled = self.config.change_type_labels.is_some()
        )
    )]
    async fn determine_labels(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
    ) -> Result<Vec<String>, MergeWardenError> {
        let start_time = std::time::Instant::now();

        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pr_number = pr.number,
            smart_labeling_enabled = self.config.change_type_labels.is_some(),
            "Starting label determination for pull request"
        );

        // Attempt smart label detection with graceful error handling
        let result = labels::set_pull_request_labels_with_config(
            &self.provider,
            repo_owner,
            repo_name,
            pr,
            Some(&self.config),
        )
        .await;

        let elapsed = start_time.elapsed();

        match result {
            Ok(applied_labels) => {
                info!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pr_number = pr.number,
                    applied_labels = ?applied_labels,
                    labels_count = applied_labels.len(),
                    processing_duration_ms = elapsed.as_millis(),
                    "Successfully determined and applied labels"
                );

                // Log audit trail for applied labels
                for label in applied_labels.iter() {
                    debug!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pr_number = pr.number,
                        label_name = label.clone(),
                        detection_method = if self.config.change_type_labels.is_some() {
                            "smart_detection"
                        } else {
                            "legacy_hardcoded"
                        },
                        "Applied label to pull request"
                    );
                }

                return Ok(applied_labels);
            }
            Err(e) => {
                // Label failures should be logged but not propagate
                // The core validation and status reporting should continue to work
                warn!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pr_number = pr.number,
                    error = %e,
                    processing_duration_ms = elapsed.as_millis(),
                    "Label determination failed, but PR processing will continue"
                );

                // Return empty labels vector instead of failing
                return Ok(Vec::new());
            }
        }
    }

    /// Propagates milestone and project metadata from a referenced issue to the pull request.
    ///
    /// Runs only when at least one propagation flag is enabled. Extracts the first
    /// closing-keyword issue reference from the PR body, fetches its metadata via
    /// `issue_provider`, and applies milestone/project updates as configured.
    ///
    /// Failures are logged at `warn` level and do not affect the check status outcome.
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository containing the PR.
    /// * `repo_name` - The name of that repository.
    /// * `pr` - The pull request being processed.
    /// * `issue_provider` - Provider for fetching issue metadata and setting PR milestone/projects.
    #[instrument(skip(issue_provider), fields(owner = repo_owner, repo = repo_name, pr = pr.number))]
    pub(crate) async fn propagate_issue_metadata(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        issue_provider: &dyn IssueMetadataProvider,
    ) {
        let config = &self.config.issue_propagation;

        if !config.sync_milestone_from_issue && !config.sync_project_from_issue {
            debug!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                "Issue propagation disabled; skipping"
            );
            return;
        }

        let body = match &pr.body {
            Some(b) if !b.is_empty() => b,
            _ => {
                debug!(
                    owner = repo_owner,
                    repo = repo_name,
                    pr = pr.number,
                    "PR body is empty; no issue reference to propagate from"
                );
                return;
            }
        };

        let reference = match extract_any_issue_reference(body) {
            Some(r) => r,
            None => {
                debug!(
                    owner = repo_owner,
                    repo = repo_name,
                    pr = pr.number,
                    "No issue reference found in PR body; skipping propagation"
                );
                return;
            }
        };

        let (issue_owner, issue_repo) = match &reference {
            checks::IssueReference::SameRepo { .. } => (repo_owner, repo_name),
            checks::IssueReference::CrossRepo { owner, repo, .. } => {
                (owner.as_str(), repo.as_str())
            }
        };

        let metadata = match issue_provider
            .get_issue_metadata(issue_owner, issue_repo, reference.issue_number())
            .await
        {
            Ok(Some(m)) => m,
            Ok(None) => {
                debug!(
                    owner = repo_owner,
                    repo = repo_name,
                    pr = pr.number,
                    issue = reference.issue_number(),
                    "Referenced issue not found; skipping propagation"
                );
                return;
            }
            Err(e) => {
                warn!(
                    owner = repo_owner,
                    repo = repo_name,
                    pr = pr.number,
                    issue = reference.issue_number(),
                    error = %e,
                    "Failed to fetch issue metadata; skipping propagation"
                );
                return;
            }
        };

        if config.sync_milestone_from_issue {
            self.sync_milestone(repo_owner, repo_name, pr, &metadata, issue_provider)
                .await;
        }

        if config.sync_project_from_issue {
            self.sync_projects(repo_owner, repo_name, pr, &metadata, issue_provider)
                .await;
        }
    }

    /// Copies the milestone from the issue onto the pull request.
    ///
    /// No-op when:
    /// - The issue has no milestone.
    /// - The PR already has the same milestone number as the issue.
    ///
    /// Logs at `info` when overwriting an existing PR milestone that differs.
    /// Logs at `warn` when the API call fails (propagation errors do not surface to check status).
    async fn sync_milestone(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        metadata: &merge_warden_developer_platforms::models::IssueMetadata,
        issue_provider: &dyn IssueMetadataProvider,
    ) {
        let issue_milestone = match &metadata.milestone {
            Some(m) => m,
            None => {
                debug!(
                    owner = repo_owner,
                    repo = repo_name,
                    pr = pr.number,
                    "Issue has no milestone; skipping milestone propagation"
                );
                return;
            }
        };

        // No-op if PR already has the same milestone.
        if pr.milestone_number == Some(issue_milestone.number) {
            debug!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                milestone = issue_milestone.number,
                "PR already has the correct milestone; no-op"
            );
            return;
        }

        if let Some(existing) = pr.milestone_number {
            info!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                old_milestone = existing,
                new_milestone = issue_milestone.number,
                new_milestone_title = %issue_milestone.title,
                "Overwriting PR milestone with issue milestone"
            );
        } else {
            info!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                milestone = issue_milestone.number,
                milestone_title = %issue_milestone.title,
                "Setting PR milestone from issue"
            );
        }

        if let Err(e) = issue_provider
            .set_pull_request_milestone(
                repo_owner,
                repo_name,
                pr.number,
                Some(issue_milestone.number),
            )
            .await
        {
            warn!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                milestone = issue_milestone.number,
                error = %e,
                "Failed to set PR milestone from issue; check status outcome unaffected"
            );
        }
    }

    /// Adds the pull request to each Projects v2 project from the referenced issue.
    ///
    /// For each project linked to the referenced issue, fetches the PR node ID and
    /// calls the platform API to add the PR to that project.
    async fn sync_projects(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        metadata: &merge_warden_developer_platforms::models::IssueMetadata,
        issue_provider: &dyn IssueMetadataProvider,
    ) {
        if metadata.projects.is_empty() {
            info!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                "Issue has no linked projects; skipping project propagation. \
                If you expect projects to be propagated: (1) verify the GitHub App has \
                the organisation-level 'Projects: Read & Write' permission (distinct from \
                the repository-level Projects permission), and (2) note that Projects v2 \
                propagation is only supported for organisation-owned repositories — \
                personal repositories cannot be used with this feature."
            );
            return;
        }

        for project in &metadata.projects {
            if let Err(e) = issue_provider
                .add_pull_request_to_project(
                    repo_owner,
                    repo_name,
                    pr.number,
                    project.number,
                    &project.owner_login,
                )
                .await
            {
                warn!(
                    owner = repo_owner,
                    repo = repo_name,
                    pr = pr.number,
                    project_number = project.number,
                    project_owner = %project.owner_login,
                    project_title = %project.title,
                    error = %e,
                    "Failed to add PR to project; check status outcome unaffected"
                );
            }
        }
    }

    /// Creates a new `MergeWarden` instance with default configuration.
    ///
    /// # Arguments
    ///
    /// * `provider` - An implementation of the `PullRequestProvider` trait
    ///
    /// # Returns
    ///
    /// A new `MergeWarden` instance with default configuration
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// use anyhow::Result;
    /// use async_trait::async_trait;
    /// use merge_warden_core::MergeWarden;
    /// use merge_warden_developer_platforms::{ConfigFetcher, PullRequestProvider};
    /// use merge_warden_developer_platforms::errors::Error;
    /// use merge_warden_developer_platforms::models::{Comment, Label, PullRequest};
    ///
    /// #[derive(Debug)]
    /// struct MyProvider;
    ///
    /// #[async_trait]
    /// impl PullRequestProvider for MyProvider {
    ///     async fn get_pull_request(
    ///         &self,
    ///         repo_owner: &str,
    ///         repo_name: &str,
    ///         pr_number: u64,
    ///     ) -> Result<PullRequest, Error> {
    ///         // Implementation to fetch PR from GitHub API
    ///         // ...
    ///         # unimplemented!()
    ///     }
    ///
    ///     // Implement other required methods...
    ///     # async fn add_comment(&self, _: &str, _: &str, _: u64, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn delete_comment(&self, _: &str, _: &str, _: u64) -> Result<(), Error> { unimplemented!() }
    ///     # async fn list_comments(&self, _: &str, _: &str, _: u64) -> Result<Vec<Comment>, Error> { unimplemented!() }
    ///     # async fn list_available_labels(&self, _: &str, _: &str) -> Result<Vec<Label>, Error> { unimplemented!() }
    ///     # async fn add_labels(&self, _: &str, _: &str, _: u64, _: &[String]) -> Result<(), Error> { unimplemented!() }
    ///     # async fn remove_label(&self, _: &str, _: &str, _: u64, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn list_applied_labels(&self, _: &str, _: &str, _: u64) -> Result<Vec<Label>, Error> { unimplemented!() }
    ///     # async fn update_pr_check_status(&self, _: &str, _: &str, _: u64, _: &str, _: &str, _: &str, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn get_pull_request_files(&self, _: &str, _: &str, _: u64) -> Result<Vec<merge_warden_developer_platforms::models::PullRequestFile>, Error> { unimplemented!() }
    ///     # async fn list_pr_reviews(&self, _: &str, _: &str, _: u64) -> Result<Vec<merge_warden_developer_platforms::models::Review>, Error> { unimplemented!() }
    ///     # async fn get_commit_statuses(&self, _: &str, _: &str, _: &str) -> Result<Vec<merge_warden_developer_platforms::models::CommitStatus>, Error> { Ok(vec![]) }
    ///     # async fn find_pull_requests_for_commit(&self, _: &str, _: &str, _: &str) -> Result<Vec<u64>, Error> { Ok(vec![]) }
    /// }
    ///
    /// #[async_trait]
    /// impl ConfigFetcher for MyProvider {
    ///     # async fn fetch_config(&self, _: &str, _: &str, _: &str) -> Result<Option<String>, Error> { Ok(None) }
    ///     # async fn fetch_config_at_ref(&self, _: &str, _: &str, _: &str, _: &str) -> Result<Option<String>, Error> { Ok(None) }
    /// }
    ///
    /// fn example() {
    ///     let provider = MyProvider;
    ///     let warden = MergeWarden::new(provider);
    /// }
    ///
    /// fn main() {}
    /// ```
    pub fn new(provider: P) -> Self {
        Self {
            provider,
            config: CurrentPullRequestValidationConfiguration::default(),
            issue_provider: None,
            github_tracker_provider: None,
            metrics_recorder: Arc::new(NoopMetricsRecorder),
        }
    }

    /// Posts or removes a configuration validity comment on the pull request.
    ///
    /// When the configuration is **valid** any existing `CONFIG_COMMENT_MARKER`
    /// comments are deleted so the PR is not cluttered with stale warnings.
    ///
    /// When the configuration is **invalid** a single comment is posted (or kept
    /// as-is when it is already up-to-date) describing the validation errors so
    /// contributors can fix them.
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository.
    /// * `repo_name` - The name of the repository.
    /// * `pr` - The pull request on which the comment is managed.
    /// * `outcome` - The result of validating the configuration file content.
    #[instrument(skip(outcome), fields(valid = outcome.valid))]
    async fn communicate_config_validity_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        outcome: &ConfigValidationOutcome,
    ) {
        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pull_request = pr.number,
            valid = outcome.valid,
            "Updating pull request config validity comment",
        );

        let comment_body = if outcome.valid {
            // Configuration is valid — the comment must be removed.
            None
        } else {
            // Issue #337: this is the PR-diff config-check path's broken-config
            // observability event. It must carry the same four fields
            // (`repository_owner`, `repository`, `config_path`, `error`) as every
            // other broken-config log site in this crate, at WARN level or above
            // so it is not silently dropped by INFO-filtered log pipelines.
            warn!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                config_path = CONFIG_FILE_PATH,
                error = outcome.errors.join("; "),
                "Pull request introduces an invalid merge-warden configuration file",
            );

            let error_lines: String = outcome
                .errors
                .iter()
                .map(|e| format!("- {e}"))
                .collect::<Vec<_>>()
                .join("\n");

            Some(formatdoc! {"
                {marker}
                ⚠️ **Invalid merge-warden configuration**

                The `.github/merge-warden.toml` file introduced in this pull request contains \
                errors and will not be used if this PR is merged.

                **Errors found:**

                {error_lines}

                Please fix the configuration before merging.",
                marker = CONFIG_COMMENT_MARKER,
                error_lines = error_lines,
            })
        };

        self.reconcile_marker_comment(
            repo_owner,
            repo_name,
            pr,
            CONFIG_COMMENT_MARKER,
            comment_body.as_deref(),
        )
        .await;
    }

    /// Reconciles the single marker-tagged comment on a pull request to a
    /// desired state.
    ///
    /// Lists every existing comment whose body contains `marker`, then:
    ///
    /// * When `desired_body` is `None`, all matching comments are deleted
    ///   (cleanup for when the condition that warranted the comment is gone).
    /// * When `desired_body` is `Some(body)`, the PR is made to carry exactly
    ///   one comment equal to `body`: if a single matching comment already
    ///   equals `body` the call is a no-op (idempotent re-runs do not churn the
    ///   PR); otherwise all stale copies are deleted and a fresh comment is
    ///   posted. If any stale delete fails the re-post is skipped so duplicate
    ///   comments are never created.
    ///
    /// This is the shared comment-lifecycle engine behind the config-check
    /// notices. Callers are responsible for emitting any domain-specific
    /// observability event (e.g. the broken-config WARN carrying `config_path`
    /// and `error`) before invoking this helper; it emits only the mechanical
    /// lifecycle logs, each tagged with `marker` for disambiguation.
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository.
    /// * `repo_name` - The name of the repository.
    /// * `pr` - The pull request on which the comment is managed.
    /// * `marker` - The hidden HTML marker that identifies the managed comment.
    /// * `desired_body` - The exact body the comment should have, or `None` to
    ///   remove it.
    async fn reconcile_marker_comment(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        marker: &str,
        desired_body: Option<&str>,
    ) {
        // Retrieve all existing comments bearing this marker.
        let existing_comments: Vec<(u64, String)> = {
            let comments = self
                .provider
                .list_comments(repo_owner, repo_name, pr.number)
                .await
                .unwrap_or_default();
            comments
                .iter()
                .filter(|c| c.body.contains(marker))
                .map(|c| (c.id, c.body.clone()))
                .collect()
        };

        let Some(comment_body) = desired_body else {
            // No desired comment — remove all stale copies.
            for (comment_id, _) in &existing_comments {
                if let Err(e) = self
                    .provider
                    .delete_comment(repo_owner, repo_name, *comment_id)
                    .await
                {
                    warn!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pull_request = pr.number,
                        comment_id = comment_id,
                        marker = marker,
                        error = %e,
                        "Failed to remove stale marker comment"
                    );
                } else {
                    info!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pull_request = pr.number,
                        marker = marker,
                        "Removed stale marker comment"
                    );
                }
            }
            return;
        };

        let already_up_to_date =
            existing_comments.len() == 1 && existing_comments[0].1 == comment_body;

        if already_up_to_date {
            debug!(
                repository_owner = repo_owner,
                repository = repo_name,
                pull_request = pr.number,
                marker = marker,
                "Marker comment is already up-to-date; skipping"
            );
            return;
        }

        // Delete stale copies then post a fresh comment.
        let mut all_deleted = true;
        for (comment_id, _) in &existing_comments {
            if self
                .provider
                .delete_comment(repo_owner, repo_name, *comment_id)
                .await
                .is_err()
            {
                warn!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr.number,
                    comment_id = comment_id,
                    marker = marker,
                    "Failed to delete stale marker comment; skipping re-post"
                );
                all_deleted = false;
            }
        }

        if all_deleted {
            match self
                .provider
                .add_comment(repo_owner, repo_name, pr.number, comment_body)
                .await
            {
                Ok(_) => {
                    info!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pull_request = pr.number,
                        marker = marker,
                        "Posted marker comment"
                    );
                }
                Err(e) => {
                    warn!(
                        repository_owner = repo_owner,
                        repository = repo_name,
                        pull_request = pr.number,
                        marker = marker,
                        error = %e,
                        "Failed to post marker comment"
                    );
                }
            }
        }
    }

    /// Posts, updates, or removes the broken-default-branch-config notice comment.
    ///
    /// This mirrors [`Self::communicate_config_validity_status`] but is keyed on
    /// [`BROKEN_CONFIG_COMMENT_MARKER`] and manages the notice for a broken
    /// `.github/merge-warden.toml` already present on the repository's **default
    /// branch** (as opposed to one introduced within the PR diff).
    ///
    /// When `notice` is `Some` a single comment is posted (or kept as-is when an
    /// identical one already exists). When `notice` is `None` any existing
    /// broken-config comment is deleted — cleanup for when the operator config
    /// problem has been fixed.
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository.
    /// * `repo_name` - The name of the repository.
    /// * `pr` - The pull request on which the comment is managed.
    /// * `notice` - The broken-config directive, if any.
    async fn communicate_broken_repo_config_status(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr: &PullRequest,
        notice: Option<&BrokenRepoConfigNotice>,
    ) {
        let comment_body = match notice {
            // No notice — any stale broken-config comment left from a run where
            // the default-branch config was still broken must be removed.
            None => None,
            Some(notice) => {
                // A broken default-branch config is present and the operator wants
                // it surfaced. Emit the standard broken-config observability event
                // carrying the same four fields as every other broken-config log
                // site.
                warn!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr.number,
                    config_path = CONFIG_FILE_PATH,
                    error = notice.error_detail,
                    "Default-branch merge-warden configuration is broken; surfacing notice on pull request",
                );

                // The error detail is untrusted — for a malformed-TOML failure it
                // quotes the repository's own config source lines. Sanitise it to
                // neutralise HTML-comment marker injection and fenced-block
                // breakout before embedding it inside a fenced `text` block.
                let sanitized_error_detail =
                    config::sanitize_config_error_detail(&notice.error_detail);
                Some(format!(
                    "{marker}\n\
                     \u{26a0}\u{fe0f} **merge-warden configuration error**\n\
                     \n\
                     The `.github/merge-warden.toml` on the default branch of this repository could not be loaded. \
                     Application defaults are being used to evaluate this PR.\n\
                     \n\
                     **Reason:**\n\
                     \n\
                     ```text\n\
                     {sanitized_error_detail}\n\
                     ```\n\
                     \n\
                     Please fix the configuration file on the default branch so that your intended policy takes effect.",
                    marker = BROKEN_CONFIG_COMMENT_MARKER,
                    sanitized_error_detail = sanitized_error_detail,
                ))
            }
        };

        self.reconcile_marker_comment(
            repo_owner,
            repo_name,
            pr,
            BROKEN_CONFIG_COMMENT_MARKER,
            comment_body.as_deref(),
        )
        .await;
    }

    /// Processes a pull request, validating it against the configured rules.
    ///
    /// This method:
    /// 1. Validates the PR title against the Conventional Commits format (if enabled)
    /// 2. Checks if the PR description references a work item or issue (if enabled)
    /// 3. Adds or removes labels and comments based on validation results
    /// 4. Updates the PR's check run status (GitHub status check)
    /// 5. Adds automatic labels based on PR content (if enabled)
    ///
    /// # Arguments
    ///
    /// * `repo_owner` - The owner of the repository (e.g., "octocat")
    /// * `repo_name` - The name of the repository (e.g., "hello-world")
    /// * `pr_number` - The pull request number
    ///
    /// # Returns
    ///
    /// A `Result` containing a `CheckResult` with the validation results
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// use async_trait::async_trait;
    /// use merge_warden_core::MergeWarden;
    /// use anyhow::Result;
    /// use merge_warden_developer_platforms::{ConfigFetcher, PullRequestProvider};
    /// use merge_warden_developer_platforms::errors::Error;
    /// use merge_warden_developer_platforms::models::{Comment, Label, PullRequest};
    ///
    /// #[derive(Debug)]
    /// struct MyProvider;
    ///
    /// #[async_trait]
    /// impl PullRequestProvider for MyProvider {
    ///     async fn get_pull_request(
    ///         &self,
    ///         repo_owner: &str,
    ///         repo_name: &str,
    ///         pr_number: u64,
    ///     ) -> Result<PullRequest, Error> {
    ///         // Implementation to fetch PR from GitHub API
    ///         // ...
    ///         # unimplemented!()
    ///     }
    ///
    ///     // Implement other required methods...
    ///     # async fn add_comment(&self, _: &str, _: &str, _: u64, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn delete_comment(&self, _: &str, _: &str, _: u64) -> Result<(), Error> { unimplemented!() }
    ///     # async fn list_comments(&self, _: &str, _: &str, _: u64) -> Result<Vec<Comment>, Error> { unimplemented!() }
    ///     # async fn list_available_labels(&self, _: &str, _: &str) -> Result<Vec<Label>, Error> { unimplemented!() }
    ///     # async fn add_labels(&self, _: &str, _: &str, _: u64, _: &[String]) -> Result<(), Error> { unimplemented!() }
    ///     # async fn remove_label(&self, _: &str, _: &str, _: u64, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn list_applied_labels(&self, _: &str, _: &str, _: u64) -> Result<Vec<Label>, Error> { unimplemented!() }
    ///     # async fn update_pr_check_status(&self, _: &str, _: &str, _: u64, _: &str, _: &str, _: &str, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn get_pull_request_files(&self, _: &str, _: &str, _: u64) -> Result<Vec<merge_warden_developer_platforms::models::PullRequestFile>, Error> { unimplemented!() }
    ///     # async fn list_pr_reviews(&self, _: &str, _: &str, _: u64) -> Result<Vec<merge_warden_developer_platforms::models::Review>, Error> { unimplemented!() }
    ///     # async fn get_commit_statuses(&self, _: &str, _: &str, _: &str) -> Result<Vec<merge_warden_developer_platforms::models::CommitStatus>, Error> { Ok(vec![]) }
    ///     # async fn find_pull_requests_for_commit(&self, _: &str, _: &str, _: &str) -> Result<Vec<u64>, Error> { Ok(vec![]) }
    /// }
    ///
    /// #[async_trait]
    /// impl ConfigFetcher for MyProvider {
    ///     # async fn fetch_config(&self, _: &str, _: &str, _: &str) -> Result<Option<String>, Error> { Ok(None) }
    ///     # async fn fetch_config_at_ref(&self, _: &str, _: &str, _: &str, _: &str) -> Result<Option<String>, Error> { Ok(None) }
    /// }
    ///
    /// async fn example() -> Result<()> {
    ///     let provider = MyProvider;
    ///     let warden = MergeWarden::new(provider);
    ///
    ///     let result = warden.process_pull_request("owner", "repo", 123).await?;
    ///
    ///     if result.title_valid && result.work_item_referenced {
    ///         println!("PR is valid and can be merged!");
    ///     } else {
    ///         println!("PR has validation issues that need to be fixed");
    ///     }
    ///
    ///     Ok(())
    /// }
    ///
    /// fn main() {}
    /// ```
    #[instrument]
    pub async fn process_pull_request(
        &self,
        repo_owner: &str,
        repo_name: &str,
        pr_number: u64,
    ) -> Result<CheckResult, MergeWardenError> {
        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pull_request = pr_number,
            "Processing pull request",
        );

        // Get the PR
        let pr = self
            .provider
            .get_pull_request(repo_owner, repo_name, pr_number)
            .await
            .map_err(|e| {
                error!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    error = e.to_string(),
                    "Failed to Find the PR"
                );

                MergeWardenError::GitProviderError(format!(
                    "Failed to find the PR with number [{}] in {}/{}",
                    pr_number, repo_owner, repo_name
                ))
            })?;

        info!(
            repository_owner = repo_owner,
            repository = repo_name,
            pull_request = pr_number,
            "Got pull request",
        );

        // Manage state-lifecycle labels on every event (idempotent).
        // Runs before the draft early-return so the draft label is applied even
        // when we skip the full validation.
        self.communicate_pr_state_labels(repo_owner, repo_name, &pr)
            .await;

        // Manage the Renovate stability label based on current commit status.
        self.communicate_renovate_stability_status(repo_owner, repo_name, &pr)
            .await;

        // If the pull request is a draft then we still run validation so developers can
        // correct title and description issues before they come out of draft mode.
        // The check status is set to "neutral" (non-blocking) when validation fails in
        // draft mode, so the PR is never hard-blocked while actively being worked on.
        let check_title = "Merge Warden";
        if pr.draft {
            info!(
                pull_request = pr.number,
                "Pull request is in draft mode; running validation in non-blocking mode"
            );
        }

        // Check if PR is marked as WIP — runs before all other validations and cannot be bypassed
        if self.config.wip_check.enforce_wip_blocking {
            let is_wip = self.check_wip_status(&pr);

            if is_wip {
                let wip_message = self
                    .communicate_wip_status(repo_owner, repo_name, &pr, true)
                    .await;

                info!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    "Pull request is marked as WIP. Blocking merge."
                );

                self.provider
                    .update_pr_check_status(
                        repo_owner,
                        repo_name,
                        pr_number,
                        // WIP is always hard-blocking regardless of draft status. Unlike the
                        // invalid-title or missing-work-item checks (which use "neutral" for
                        // drafts), WIP blocking is an explicit developer signal that merge must
                        // be prevented. Respecting pr.draft here would let draft PRs silently
                        // bypass WIP enforcement, defeating its purpose.
                        "failure",
                        check_title,
                        "Pull request is marked as WIP (Work In Progress). Remove WIP markers to allow merging.",
                        &wip_message,
                    )
                    .await
                    .map_err(|e| {
                        error!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr_number,
                            error = e.to_string(),
                            "Failed to add or update GitHub check run"
                        );
                        MergeWardenError::FailedToUpdatePullRequest(
                            "Failed to add or update GitHub check run".to_string(),
                        )
                    })?;

                return Ok(CheckResult {
                    title_valid: true,
                    work_item_referenced: true,
                    size_valid: true,
                    wip_detected: true,
                    labels: Vec::new(),
                    bypasses_used: Vec::new(),
                    // NOTE: issue metadata propagation (milestone / project sync) is
                    // intentionally skipped for WIP PRs. The PR is not ready for merge,
                    // so propagating metadata at this point could apply a milestone that
                    // the author has not yet confirmed. Propagation will run on the next
                    // event after the WIP marker is removed.
                });
            } else {
                // PR is not WIP. Only run cleanup if there is stale WIP state to remove
                // (a WIP label or WIP comment). This avoids unnecessary API calls on
                // every clean PR event when WIP blocking is enabled.
                //
                // The label scan checks COMMON_WIP_LABEL_NAMES (common repo label names
                // that manage_wip_labels may have applied via auto-discovery) AND the
                // configured wip_label hint (applied when the exact hint matched the repo
                // label or was used as direct fallback). Both are needed because either
                // path may have been used on a previous event.
                //
                // If wip_label is None (labeling disabled), no label was ever applied by
                // this code, so the label scan is skipped entirely.
                let labeling_enabled = self
                    .config
                    .wip_check
                    .wip_label
                    .as_deref()
                    .is_some_and(|s| !s.is_empty());

                let has_stale_wip = if labeling_enabled {
                    self.provider
                        .list_applied_labels(repo_owner, repo_name, pr_number)
                        .await
                        .unwrap_or_default()
                        .iter()
                        .any(|l| {
                            labels::COMMON_WIP_LABEL_NAMES
                                .iter()
                                .any(|n| l.name.eq_ignore_ascii_case(n))
                                || self
                                    .config
                                    .wip_check
                                    .wip_label
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .is_some_and(|hint| l.name == hint)
                        })
                } else {
                    false
                };

                let has_stale_comment = if has_stale_wip {
                    true // skip the second API call when we already know cleanup is needed
                } else {
                    self.provider
                        .list_comments(repo_owner, repo_name, pr_number)
                        .await
                        .unwrap_or_default()
                        .iter()
                        .any(|c| c.body.contains(WIP_COMMENT_MARKER))
                };

                if has_stale_wip || has_stale_comment {
                    self.communicate_wip_status(repo_owner, repo_name, &pr, false)
                        .await;
                }
            }
        }

        // Measures wall-clock time spent running the title/work-item/size
        // validation rules for `pr.validation.duration_ms`. Stops just after
        // `size_result` below — the subsequent config-file validation block
        // is a separate concern (comment/label side effects, not a
        // pass/fail validation rule) and is intentionally excluded.
        let validation_start = std::time::Instant::now();

        // Check PR title follows the conventional commit structure if enabled
        let title_result = if self.config.enforce_title_convention {
            self.check_title(&pr)
        } else {
            checks::TitleValidationResult {
                validation: validation_result::ValidationResult::valid(),
                diagnosis: None,
            }
        };

        // Check that the PR body has a reference to a work item if enabled
        let work_item_result = if self.config.enforce_work_item_references {
            self.check_work_item_reference(&pr, repo_owner, repo_name)
                .await
        } else {
            checks::WorkItemValidationResult {
                validation: validation_result::ValidationResult::valid(),
                outcome: None,
            }
        };

        // Fetch PR files unconditionally — needed for both size analysis and config
        // validation.  This is an intentional trade-off: one extra API call is made per
        // PR event regardless of whether `pr_size_check` is enabled, in order to support
        // the config-change validation path without complicating the control flow.
        let pr_files = self
            .provider
            .get_pull_request_files(repo_owner, repo_name, pr_number)
            .await
            .map_err(|e| {
                error!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    error = e.to_string(),
                    "Failed to fetch PR files"
                );
                MergeWardenError::GitProviderError("Failed to fetch PR files".to_string())
            })?;

        // Perform size check when enabled.
        let size_result = if self.config.pr_size_check.enabled {
            self.check_pr_size(&pr_files, pr.author.as_ref())
        } else {
            validation_result::ValidationResult::valid()
        };

        self.metrics_recorder
            .record_validation_duration_ms(validation_start.elapsed().as_secs_f64() * 1000.0);

        // Validate .github/merge-warden.toml when it is part of the PR.
        if pr_files.iter().any(|f| f.filename == CONFIG_FILE_PATH) {
            if pr.head_sha.is_empty() {
                warn!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    "head_sha is empty; skipping config file validation"
                );
            } else {
                match self
                    .provider
                    .fetch_config_at_ref(repo_owner, repo_name, CONFIG_FILE_PATH, &pr.head_sha)
                    .await
                {
                    Ok(Some(content)) => {
                        let outcome = validate_config_content(&content);
                        if !outcome.valid {
                            // `validate_config_content` is intentionally kept pure and
                            // context-free (`fn(&str) -> ConfigValidationOutcome`) and does
                            // not expose a typed failure reason, so resolve the same reason
                            // it determined internally by re-running its own cheap checks
                            // here. This duplicates a parse of a small file on an
                            // already-rare failure path, matching this task's established
                            // pattern of determining `failure_reason` explicitly at each
                            // call site (see `config.rs`'s `log_and_record_toml_parse_failure`
                            // and `validate_schema_version`).
                            let failure_reason =
                                match toml::from_str::<RepositoryProvidedConfig>(&content) {
                                    Err(_) => "toml_parse_error",
                                    Ok(_) => "unsupported_schema_version",
                                };
                            self.metrics_recorder.record_config_load_failure(
                                repo_owner,
                                repo_name,
                                failure_reason,
                            );
                        }
                        self.communicate_config_validity_status(
                            repo_owner, repo_name, &pr, &outcome,
                        )
                        .await;
                    }
                    Ok(None) => {
                        // File absent at head SHA — the config file was likely deleted in
                        // this PR.  Treat as valid (no config to check) and clean up any
                        // stale error comment left from a previous push.
                        debug!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr_number,
                            "Config file not found at head SHA; cleaning up stale comment"
                        );
                        let valid_outcome = ConfigValidationOutcome {
                            valid: true,
                            errors: vec![],
                        };
                        self.communicate_config_validity_status(
                            repo_owner,
                            repo_name,
                            &pr,
                            &valid_outcome,
                        )
                        .await;
                    }
                    Err(e) => {
                        warn!(
                            repository_owner = repo_owner,
                            repository = repo_name,
                            pull_request = pr_number,
                            config_path = CONFIG_FILE_PATH,
                            error = %e,
                            "Failed to fetch config file for validation; skipping comment"
                        );
                        self.metrics_recorder.record_config_load_failure(
                            repo_owner,
                            repo_name,
                            "fetch_error",
                        );
                    }
                }
            }
        }

        // Surface (or clean up) the broken-default-branch-config notice on every
        // run, based on the directive resolved into the active config. This is
        // independent of the PR-diff config-check above and manages its own,
        // distinct comment marker.
        //
        // This runs unconditionally — including when the notice is `None` under
        // `silent_fallback` — on purpose: the `None` branch deletes any stale
        // notice left over from a previous run (e.g. after the operator switches
        // from `notify`/`block` back to `silent_fallback`, or the default-branch
        // config is fixed). Gating it on "is a notice present" would strand those
        // comments. The cost is one read-only `list_comments` call, consistent
        // with every other comment-reconciliation step in this method; the policy
        // behaviour (no comment posted, no conclusion change) is unchanged.
        self.communicate_broken_repo_config_status(
            repo_owner,
            repo_name,
            &pr,
            self.config.broken_repo_config.as_ref(),
        )
        .await;

        // Collect bypass information for audit trail
        let mut bypasses_used = Vec::new();
        if let Some(bypass_info) = title_result.bypass_info() {
            bypasses_used.push(bypass_info.clone());
        }
        if let Some(bypass_info) = work_item_result.bypass_info() {
            bypasses_used.push(bypass_info.clone());
        }
        if let Some(bypass_info) = size_result.bypass_info() {
            bypasses_used.push(bypass_info.clone());
        }

        // Report each bypass activation for `pr.bypass.activations_total`.
        for bypass_info in &bypasses_used {
            let bypass_type = match bypass_info.rule_type {
                validation_result::BypassRuleType::TitleConvention => "title_convention",
                validation_result::BypassRuleType::WorkItemReference => "work_item_reference",
            };
            self.metrics_recorder.record_bypass_activation(bypass_type);
        }

        // Extract validity flags for downstream logic
        let is_title_valid = title_result.is_valid();
        let is_work_item_referenced = work_item_result.is_valid();
        let is_size_valid = size_result.is_valid();

        // Apply labels and comments based on the title validation results
        let title_message = if title_result.bypass_info().is_some() {
            "Title validation bypassed".to_string()
        } else {
            self.communicate_pr_title_validity_status(repo_owner, repo_name, &pr, &title_result)
                .await
        };

        // Apply labels and comment based on the work item validation results
        let work_item_message = if work_item_result.bypass_info().is_some() {
            "Work item validation bypassed".to_string()
        } else {
            self.communicate_pr_work_item_validity_status(
                repo_owner,
                repo_name,
                &pr,
                &work_item_result,
            )
            .await
        };

        // Handle size labeling and comments if size checking is enabled
        let size_message = if self.config.pr_size_check.enabled {
            self.communicate_pr_size_status(repo_owner, repo_name, pr_number, &pr_files)
                .await
        } else {
            String::new()
        };

        // Determine labels with enhanced error handling and monitoring
        let labels = self
            .determine_labels(repo_owner, repo_name, &pr)
            .await
            .unwrap_or_else(|e| {
                warn!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pr_number = pr_number,
                    error = %e,
                    "Label determination failed, continuing with empty labels"
                );
                Vec::new()
            });

        // Generate smart label status message for check reporting
        let smart_label_message = if self.config.change_type_labels.is_some() {
            if labels.is_empty() {
                "⚠️ **Smart Label Detection**: No labels applied (detection may have failed or no matching labels found)".to_string()
            } else {
                format!(
                    "✅ **Smart Label Detection**: Applied {} label(s): {}",
                    labels.len(),
                    labels.join(", ")
                )
            }
        } else if !labels.is_empty() {
            format!(
                "📋 **Legacy Labeling**: Applied {} label(s): {}",
                labels.len(),
                labels.join(", ")
            )
        } else {
            String::new()
        };

        // Determine check conclusion:
        // - "success" when all validations pass
        // - "neutral" when a draft PR has validation failures (non-blocking — developers
        //   can correct issues before converting to ready-for-review)
        // - "failure" for non-draft PRs with validation failures
        let should_fail_on_size = if self.config.pr_size_check.enabled {
            let size_info = crate::size::PrSizeInfo::from_files_with_exclusions(
                &pr_files,
                &self.config.pr_size_check.get_effective_thresholds(),
                &self.config.pr_size_check.excluded_file_patterns,
                self.config.pr_size_check.ignore_deletions,
            );
            self.config.pr_size_check.fail_on_oversized && size_info.is_oversized()
        } else {
            false
        };

        let all_valid =
            is_title_valid && is_work_item_referenced && (is_size_valid || !should_fail_on_size);
        let mut check_conclusion = if all_valid {
            "success"
        } else if pr.draft {
            // Draft PRs are never hard-blocked: use "neutral" so required checks don't
            // prevent the PR from being ready-for-review once the author fixes the issues.
            "neutral"
        } else {
            "failure"
        };

        // Operator hard gate: a broken default-branch config under the `Block`
        // behaviour forces a "failure" conclusion, overriding the validation
        // result (including the draft "neutral" case). `Notify` and
        // `SilentFallback`/`None` never alter the conclusion.
        let config_block_active = matches!(
            self.config.broken_repo_config.as_ref(),
            Some(notice) if notice.behaviour == BrokenRepoConfigBehaviour::Block
        );
        if config_block_active {
            check_conclusion = "failure";
        }

        // Enhanced check summary that includes all validation results and bypass information.
        //
        // When the broken-config `Block` gate forced the failure, the summary must
        // name that cause — otherwise an otherwise-valid PR would show a "failure"
        // conclusion alongside an "All PR requirements satisfied." summary, which is
        // contradictory and hides the real, operator-actionable reason. The broken
        // config is the dominant blocker, so it replaces the summary; the per-check
        // detail still appears in the `text` field below.
        let check_summary = if config_block_active {
            "Blocked: the merge-warden configuration on the default branch could not be \
             loaded, so application defaults were used. Fix the default-branch configuration \
             so your intended policy applies."
                .to_string()
        } else if is_title_valid && is_work_item_referenced && is_size_valid {
            let base = if bypasses_used.is_empty() {
                "All PR requirements satisfied.".to_string()
            } else {
                match bypasses_used.len() {
                    1 => "All PR requirements satisfied (1 validation bypassed).".to_string(),
                    n => format!(
                        "All PR requirements satisfied ({} validations bypassed).",
                        n
                    ),
                }
            };
            if pr.draft {
                format!("{base} (Draft mode \u{2014} validation is non-blocking.)")
            } else {
                base
            }
        } else {
            let mut issues = Vec::new();
            if !is_title_valid {
                issues.push("title is invalid");
            }
            if !is_work_item_referenced {
                issues.push("work item reference is missing");
            }
            if !is_size_valid {
                issues.push("PR size exceeds threshold");
            }

            let issue_text = match issues.len() {
                1 => format!("PR {}.", issues[0]),
                2 => format!("PR {} and {}.", issues[0], issues[1]),
                _ => format!("PR {}, {}, and {}.", issues[0], issues[1], issues[2]),
            };
            if pr.draft {
                format!("{issue_text} (Draft mode \u{2014} issues shown for early feedback; validation is non-blocking.)")
            } else {
                issue_text
            }
        };

        // Propagate issue metadata (milestone / projects) to the PR when an
        // IssueMetadataProvider has been attached via with_issue_provider.
        // Runs after all validation and labelling, immediately before the final
        // check-status update. Failures are non-fatal and logged at warn level.
        if let Some(issue_prov) = &self.issue_provider {
            self.propagate_issue_metadata(repo_owner, repo_name, &pr, issue_prov.as_ref())
                .await;
        } else if self.config.issue_propagation.sync_milestone_from_issue
            || self.config.issue_propagation.sync_project_from_issue
        {
            warn!(
                owner = repo_owner,
                repo = repo_name,
                pr = pr.number,
                "Issue propagation configured but no IssueMetadataProvider is attached; skipping"
            );
        }

        // Smart text formatting that includes all messages with separators when content exists
        let text = {
            let mut messages = Vec::new();
            if !title_message.is_empty() {
                messages.push(title_message);
            }
            if !work_item_message.is_empty() {
                messages.push(work_item_message);
            }
            if !size_message.is_empty() {
                messages.push(size_message);
            }
            if !smart_label_message.is_empty() {
                messages.push(smart_label_message);
            }
            // Surface the broken default-branch config in the check text whenever a
            // notice is active (both `Notify` and `Block`), so the check run itself
            // explains why defaults are in use — not only the separate PR comment.
            if let Some(notice) = self.config.broken_repo_config.as_ref() {
                let verb = if notice.behaviour == BrokenRepoConfigBehaviour::Block {
                    "blocking this PR"
                } else {
                    "application defaults are being used"
                };
                messages.push(format!(
                    "\u{26a0}\u{fe0f} The merge-warden configuration on the default branch could not be loaded ({verb}). See the configuration-error comment on this PR for details."
                ));
            }
            messages.join("\n\n---\n\n")
        };
        self.provider
            .update_pr_check_status(
                repo_owner,
                repo_name,
                pr_number,
                check_conclusion,
                check_title,
                &check_summary,
                &text,
            )
            .await
            .map_err(|e| {
                error!(
                    repository_owner = repo_owner,
                    repository = repo_name,
                    pull_request = pr_number,
                    error = e.to_string(),
                    "Failed to add or update GitHub check run"
                );
                MergeWardenError::FailedToUpdatePullRequest(
                    "Failed to add or update GitHub check run".to_string(),
                )
            })?;
        Ok(CheckResult {
            title_valid: is_title_valid,
            work_item_referenced: is_work_item_referenced,
            size_valid: is_size_valid,
            wip_detected: false,
            labels,
            bypasses_used,
        })
    }

    /// Creates a new `MergeWarden` instance with custom configuration.
    ///
    /// # Arguments
    ///
    /// * `provider` - An implementation of the `PullRequestProvider` trait
    /// * `config` - A custom `ValidationConfig` instance
    ///
    /// # Returns
    ///
    /// A new `MergeWarden` instance with the specified configuration
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// use anyhow::Result;
    /// use async_trait::async_trait;
    /// use merge_warden_core::{
    ///     MergeWarden,
    ///     config::{
    ///         BypassRules, CONVENTIONAL_COMMIT_REGEX, CurrentPullRequestValidationConfiguration,
    ///         MISSING_WORK_ITEM_LABEL, TITLE_INVALID_LABEL, WORK_ITEM_REGEX
    ///     }
    /// };
    /// use merge_warden_developer_platforms::{ConfigFetcher, PullRequestProvider};
    /// use merge_warden_developer_platforms::errors::Error;
    /// use merge_warden_developer_platforms::models::{Comment, Label, PullRequest};
    ///
    /// #[derive(Debug)]
    /// struct MyProvider;
    ///
    /// #[async_trait]
    /// impl PullRequestProvider for MyProvider {
    ///     async fn get_pull_request(
    ///         &self,
    ///         repo_owner: &str,
    ///         repo_name: &str,
    ///         pr_number: u64,
    ///     ) -> Result<PullRequest, Error> {
    ///         // Implementation to fetch PR from GitHub API
    ///         // ...
    ///         # unimplemented!()
    ///     }
    ///
    ///     // Implement other required methods...
    ///     # async fn add_comment(&self, _: &str, _: &str, _: u64, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn delete_comment(&self, _: &str, _: &str, _: u64) -> Result<(), Error> { unimplemented!() }
    ///     # async fn list_comments(&self, _: &str, _: &str, _: u64) -> Result<Vec<Comment>, Error> { unimplemented!() }
    ///     # async fn list_available_labels(&self, _: &str, _: &str) -> Result<Vec<Label>, Error> { unimplemented!() }
    ///     # async fn add_labels(&self, _: &str, _: &str, _: u64, _: &[String]) -> Result<(), Error> { unimplemented!() }
    ///     # async fn remove_label(&self, _: &str, _: &str, _: u64, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn list_applied_labels(&self, _: &str, _: &str, _: u64) -> Result<Vec<Label>, Error> { unimplemented!() }
    ///     # async fn update_pr_check_status(&self, _: &str, _: &str, _: u64, _: &str, _: &str, _: &str, _: &str) -> Result<(), Error> { unimplemented!() }
    ///     # async fn get_pull_request_files(&self, _: &str, _: &str, _: u64) -> Result<Vec<merge_warden_developer_platforms::models::PullRequestFile>, Error> { unimplemented!() }
    ///     # async fn list_pr_reviews(&self, _: &str, _: &str, _: u64) -> Result<Vec<merge_warden_developer_platforms::models::Review>, Error> { unimplemented!() }
    ///     # async fn get_commit_statuses(&self, _: &str, _: &str, _: &str) -> Result<Vec<merge_warden_developer_platforms::models::CommitStatus>, Error> { Ok(vec![]) }
    ///     # async fn find_pull_requests_for_commit(&self, _: &str, _: &str, _: &str) -> Result<Vec<u64>, Error> { Ok(vec![]) }
    /// }
    ///
    /// #[async_trait]
    /// impl ConfigFetcher for MyProvider {
    ///     # async fn fetch_config(&self, _: &str, _: &str, _: &str) -> Result<Option<String>, Error> { Ok(None) }
    ///     # async fn fetch_config_at_ref(&self, _: &str, _: &str, _: &str, _: &str) -> Result<Option<String>, Error> { Ok(None) }
    /// }
    ///
    /// fn example() {
    ///     let provider = MyProvider;
    ///     let config = CurrentPullRequestValidationConfiguration {
    ///         enforce_title_convention: true,
    ///         title_pattern: CONVENTIONAL_COMMIT_REGEX.to_string(),
    ///         invalid_title_label: Some(TITLE_INVALID_LABEL.to_string()),
    ///         enforce_work_item_references: true,
    ///         work_item_reference_pattern: WORK_ITEM_REGEX.to_string(),
    ///         missing_work_item_label: Some(MISSING_WORK_ITEM_LABEL.to_string()),
    ///         bypass_rules: BypassRules::default(),
    ///         pr_size_check: Default::default(),
    ///         change_type_labels: None,
    ///         ..Default::default()
    ///     };
    ///
    ///     let warden = MergeWarden::with_config(provider, config);
    /// }
    ///
    /// fn main() {}
    /// ```
    pub fn with_config(provider: P, config: CurrentPullRequestValidationConfiguration) -> Self {
        Self {
            provider,
            config,
            issue_provider: None,
            github_tracker_provider: None,
            metrics_recorder: Arc::new(NoopMetricsRecorder),
        }
    }

    /// Attaches an [`IssueMetadataProvider`] to this instance.
    ///
    /// When set, [`process_pull_request`] will call [`propagate_issue_metadata`]
    /// after all validation checks and label updates, immediately before the
    /// final check-status update. The propagation honours the
    /// `issue_propagation` flags in the configuration and is non-fatal —
    /// failures are logged at `warn` level and never affect the check-status
    /// outcome.
    ///
    /// # Arguments
    ///
    /// * `provider` - A boxed [`IssueMetadataProvider`] implementation.
    ///
    /// # Returns
    ///
    /// The updated `MergeWarden` instance (builder pattern).
    ///
    /// [`process_pull_request`]: MergeWarden::process_pull_request
    /// [`propagate_issue_metadata`]: MergeWarden::propagate_issue_metadata
    pub fn with_issue_provider(mut self, provider: Box<dyn IssueMetadataProvider>) -> Self {
        self.issue_provider = Some(provider);
        self
    }

    /// Attaches the default GitHub [`IssueTrackerProvider`](merge_warden_issue_trackers::IssueTrackerProvider)
    /// used when `self.config.tracker` resolves to `TrackerKind::GitHub`
    /// (Task 8.1, ADR-007 `verify_exists`).
    ///
    /// # Why a builder method rather than `core` constructing the adapter
    ///
    /// `core` must never import a concrete tracker SDK type
    /// (`docs/spec/interfaces/issue-tracker.md` §7's dependency map; see the
    /// binding precedent `with_issue_provider` above, which this method
    /// deliberately mirrors). The `github` adapter needs a live
    /// `github_bot_sdk::InstallationClient` to do anything —
    /// `merge_warden_issue_trackers::github::GitHubAdapter` is the only type
    /// that can construct one correctly, and only the caller that already
    /// holds that client (the same caller that already calls
    /// `merge_warden_issue_trackers::github::select_github_adapter` today)
    /// can build it. That caller calls this method once, after constructing
    /// the adapter itself, exactly the way `with_issue_provider` is already
    /// used for `IssueMetadataProvider`.
    ///
    /// # Why "once per instance" rather than a factory closure
    ///
    /// A `MergeWarden` instance is already scoped to a single repository/PR
    /// context for its entire lifetime (`process_pull_request` is called
    /// against the same `repo_owner`/`repo_name` every time for a given
    /// instance in practice), so the GitHub-default `(owner, repo)` pair
    /// never changes mid-instance. A pre-built provider, set once, is
    /// therefore sufficient — there is no need for `core` to hold a
    /// closure/factory trait object it would invoke later with fresh
    /// arguments, which would add an abstraction this call site never
    /// exercises differently. See
    /// [`tracker_provider::resolve_tracker_provider`] for how this stored
    /// provider is combined with
    /// [`merge_warden_issue_trackers::factory::build_non_github_provider`]
    /// to resolve the correct provider for an arbitrary `TrackerConfig`.
    ///
    /// # Arguments
    ///
    /// * `provider` - A boxed `IssueTrackerProvider` already configured for
    ///   the PR's own repository (or a `TrackerConfig::GitHubRepository`
    ///   override), via `select_github_adapter`.
    ///
    /// # Returns
    ///
    /// The updated `MergeWarden` instance (builder pattern).
    pub fn with_github_tracker_provider(
        mut self,
        provider: Box<dyn merge_warden_issue_trackers::IssueTrackerProvider>,
    ) -> Self {
        self.github_tracker_provider = Some(OpaqueGitHubTrackerProvider(provider));
        self
    }

    /// Attaches a [`MetricsRecorder`] to this instance (builder pattern).
    ///
    /// When set, [`process_pull_request`] reports `pr.validation.duration_ms`
    /// (time spent running the title/work-item/size checks) and
    /// `pr.bypass.activations_total` (once per bypass rule that was
    /// activated) through `recorder`. When not called, metrics are silently
    /// discarded via [`NoopMetricsRecorder`].
    ///
    /// # Arguments
    ///
    /// * `recorder` - A shared [`MetricsRecorder`] implementation.
    ///
    /// # Returns
    ///
    /// The updated `MergeWarden` instance (builder pattern).
    ///
    /// [`process_pull_request`]: MergeWarden::process_pull_request
    pub fn with_metrics_recorder(mut self, recorder: Arc<dyn MetricsRecorder>) -> Self {
        self.metrics_recorder = recorder;
        self
    }
}
