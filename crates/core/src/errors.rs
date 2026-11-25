use thiserror::Error;

/// Errors that can occur when loading the merge-warden configuration
#[derive(Debug, Error)]
pub enum ConfigLoadError {
    /// Configuration file was not found at the specified path
    #[error("Configuration file not found at {0}")]
    NotFound(String),

    /// Failed to parse the configuration file due to syntax or format errors
    #[error("Failed to parse configuration file: {0}")]
    ParseError(String),

    /// The configuration file uses an unsupported schema version.
    ///
    /// The first field is the path of the offending configuration file (as
    /// passed by the caller); the second is the unsupported `schemaVersion`
    /// value found in it.
    #[error(
        "{0} specifies schemaVersion = {1}, which is not supported. The only \
         supported version is 1. If application defaults are used instead, all \
         validation checks may be disabled. Update schemaVersion to 1 to apply \
         your intended policy."
    )]
    UnsupportedSchemaVersion(String, u32),

    /// File system I/O error occurred while reading the configuration
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// TOML parsing error occurred while reading the configuration
    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),

    /// The org policy file could not be loaded or parsed, and
    /// `OrgPolicySource.fail_if_unreachable` is `true`.
    ///
    /// The inner `String` contains a human-readable description of the failure
    /// (fetch error message or parse error detail).
    #[error("Org policy unavailable: {0}")]
    OrgPolicyUnavailable(String),

    /// A `repository_scope` include or exclude pattern could not be compiled.
    ///
    /// The inner `String` contains the offending pattern text (not the
    /// underlying regex error), so operators can locate the bad entry in
    /// their configuration file.
    #[error("Invalid repository scope pattern: {0}")]
    InvalidRepositoryScopePattern(String),

    /// An `ApplicationDefaults.tracker_profiles` entry failed
    /// `merge_warden_issue_trackers::TrackerProfile::validate` (e.g. a
    /// non-`https://` `base_url`).
    ///
    /// The inner `String` names the offending profile and embeds the
    /// underlying `merge_warden_issue_trackers::IssueTrackerError` message,
    /// so operators can locate the bad entry in their configuration file.
    /// Raised eagerly at server startup (Task 6.7), mirroring
    /// [`ConfigLoadError::InvalidRepositoryScopePattern`]'s fail-fast
    /// precedent — never deferred to first use at webhook-handling time.
    #[error("Invalid tracker profile: {0}")]
    InvalidTrackerProfile(String),
}

/// Main error type for Merge Warden operations.
///
/// This enum represents all possible errors that can occur during
/// pull request validation, configuration management, and Git provider
/// interactions within the Merge Warden system.
///
/// # Examples
///
/// ```rust
/// use merge_warden_core::errors::MergeWardenError;
///
/// // Configuration error
/// let config_error = MergeWardenError::ConfigError("Invalid regex pattern".to_string());
/// println!("{}", config_error);
///
/// // PR title validation error
/// let title_error = MergeWardenError::InvalidPrTitleFormat;
/// assert_eq!(title_error.to_string(), "Invalid PR title format");
/// ```
#[derive(Error, Debug)]
pub enum MergeWardenError {
    /// Configuration-related error with details
    #[error("Configuration error: {0}")]
    ConfigError(String),

    /// Failed to update pull request through the Git provider API
    #[error("Failed to update pull request. Issue was: '{0}'.")]
    FailedToUpdatePullRequest(String),

    /// Error from the underlying Git provider (GitHub, GitLab, etc.)
    #[error("Git provider error: {0}")]
    GitProviderError(String),

    /// Pull request title does not follow the required format
    #[error("Invalid PR title format")]
    InvalidPrTitleFormat,

    /// Pull request description is missing a required work item reference
    #[error("Missing work item reference")]
    MissingWorkItemReference,

    /// Regular expression compilation or matching error
    #[error("Regex error: {0}")]
    RegexError(#[from] regex::Error),

    /// Generic error for unspecified issues
    #[error("Unknown error: {0}")]
    Unknown(String),
}
