//! Tracker configuration types and the shared project-scoping-identifier
//! validator, introduced in Task 4.0 of the issue-tracker abstraction
//! (ADR-007 / §3 of `docs/spec/interfaces/issue-tracker.md`).
//!
//! This module encodes the operator/repository trust-tier split the
//! interface specification requires:
//!
//! - [`TrackerProfile`] — operator-defined only
//!   (`ApplicationDefaults.tracker_profiles`, in `crates/core`). Carries the
//!   actual outbound connection (`base_url`, `auth_token_env`). Never
//!   settable from a repository's or org's own config file.
//! - [`TrackerConfig`] — repository/org-controlled. Selects a [`TrackerKind`],
//!   names an operator-defined profile (for every kind except `GitHub`/
//!   `GitHubRepository`), and supplies only project-scoping identifiers.
//!   Never carries a connection coordinate (`base_url`, `auth_token_env`)
//!   for any variant.
//! - [`validate_scoping_identifier`] — the single charset validator every
//!   project-scoping identifier (`organization`, `project`, `project_key`,
//!   `project_path`, `team_key`) must be routed through before an adapter's
//!   HTTP client ever sees it (§3.5). One function, parameterised by
//!   [`ScopingCharset`] — not a per-field copy.
//!
//! [`TrackerProfile::validate`] performs the HTTPS-only check described in
//! §6 point 1, but only proves the check itself is correct in isolation for
//! this task's scope. Looping it eagerly over every entry in
//! `ApplicationDefaults.tracker_profiles` at server startup is Task 6.7's
//! responsibility — that type lives in `crates/core`, out of scope for this
//! crate.

use crate::IssueTrackerError;

/// Identifies which issue tracker a [`TrackerProfile`]/[`TrackerConfig`]
/// pairing, or a [`crate::IssueTrackerProvider`] implementation, serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackerKind {
    /// The `github` adapter — the PR's own repository, or another
    /// repository reachable via the existing GitHub App installation
    /// credential ([`TrackerConfig::GitHubRepository`]).
    ///
    /// `#[serde(rename = "github")]` overrides the blanket
    /// `rename_all = "snake_case"`: naive word-splitting of `GitHub` (as
    /// `Git` + `Hub`) would otherwise serialize this as `"git_hub"`, which
    /// matches none of the `github`-prefixed naming used everywhere else in
    /// the spec and codebase (the `github` adapter module,
    /// `.github/merge-warden.toml`, etc.).
    #[serde(rename = "github")]
    GitHub,
    /// The `azure_devops` adapter.
    ///
    /// `#[serde(rename = "azure_devops")]` — naive snake_case word-splitting
    /// of `AzureDevOps` produces `"azure_dev_ops"` (`Azure` + `Dev` + `Ops`),
    /// not the intended `"azure_devops"` used throughout the spec and the
    /// `azure_devops` adapter module name.
    #[serde(rename = "azure_devops")]
    AzureDevOps,
    /// The `jira` adapter.
    Jira,
    /// The `gitlab` adapter.
    ///
    /// `#[serde(rename = "gitlab")]` — naive snake_case word-splitting of
    /// `GitLab` produces `"git_lab"` (`Git` + `Lab`), not the intended
    /// `"gitlab"` used throughout the spec and the `gitlab` adapter module
    /// name.
    #[serde(rename = "gitlab")]
    GitLab,
    /// The `linear` adapter.
    Linear,
}

/// An operator-defined tracker connection: the only place `base_url` and
/// `auth_token_env` may be set. Defined exclusively in the operator's
/// application configuration (`ApplicationDefaults.tracker_profiles`), never
/// in a repository's or org's own config file — analogous in trust tier to
/// `BrokenRepoConfigBehaviour` (ADR-005): the entity whose outbound request
/// target and credential pointer are being fixed must not be the one who
/// fixes them.
///
/// `#[serde(tag = "kind")]` so the TOML `kind` field selects which
/// connection fields are required.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrackerProfile {
    /// Azure DevOps Services (cloud) or Server (on-premises) — `base_url`
    /// distinguishes them. Must be `https://`; see
    /// [`TrackerProfile::validate`].
    ///
    /// `#[serde(rename = "azure_devops")]` — see [`TrackerKind::AzureDevOps`]
    /// for why the blanket `rename_all = "snake_case"` cannot be trusted for
    /// this variant name.
    #[serde(rename = "azure_devops")]
    AzureDevOps {
        /// Operator-fixed connection target for this profile.
        base_url: String,
        /// Name of an environment variable holding a PAT with work-item
        /// read access. Never a raw secret in configuration.
        auth_token_env: String,
    },

    /// Jira Cloud or Jira Server/Data Center — `base_url` distinguishes
    /// them.
    Jira {
        /// Operator-fixed connection target for this profile.
        base_url: String,
        /// Name of an environment variable holding the credential.
        auth_token_env: String,
    },

    /// GitLab.com or self-managed GitLab — `base_url` distinguishes them.
    ///
    /// `#[serde(rename = "gitlab")]` — see [`TrackerKind::GitLab`] for why
    /// the blanket `rename_all = "snake_case"` cannot be trusted for this
    /// variant name.
    #[serde(rename = "gitlab")]
    GitLab {
        /// Operator-fixed connection target for this profile.
        base_url: String,
        /// Name of an environment variable holding the credential.
        auth_token_env: String,
    },

    /// Linear (cloud-only; Linear has no on-premises offering, hence no
    /// `base_url` field — the adapter uses Linear's fixed API endpoint).
    Linear {
        /// Name of an environment variable holding the credential.
        auth_token_env: String,
    },
}

impl TrackerProfile {
    /// The tracker kind this profile connects to. Used at config-resolution
    /// time to validate that a [`TrackerConfig`]'s referenced `profile` is
    /// of a compatible kind — a mismatch is
    /// [`IssueTrackerError::InvalidConfiguration`].
    pub fn kind(&self) -> TrackerKind {
        match self {
            TrackerProfile::AzureDevOps { .. } => TrackerKind::AzureDevOps,
            TrackerProfile::Jira { .. } => TrackerKind::Jira,
            TrackerProfile::GitLab { .. } => TrackerKind::GitLab,
            TrackerProfile::Linear { .. } => TrackerKind::Linear,
        }
    }

    /// Validates the HTTPS-only outbound-connection requirement (§6 point
    /// 1): every self-hostable variant's `base_url` must be an `https://`
    /// URL. [`TrackerProfile::Linear`] has no `base_url` field and is
    /// therefore always valid here by construction — there is nothing to
    /// check.
    ///
    /// Task 4.0 RED-phase stub: currently accepts every input
    /// unconditionally. The GREEN implementation must reject any
    /// non-`https://` `base_url` with
    /// [`IssueTrackerError::InvalidConfiguration`]. Looping this eagerly
    /// over every `ApplicationDefaults.tracker_profiles` entry at server
    /// startup (so a malformed operator profile fails startup rather than
    /// surfacing on an arbitrary PR event) is Task 6.7's responsibility, not
    /// this method's — this method only proves the per-profile check
    /// itself is correct in isolation.
    pub fn validate(&self) -> Result<(), IssueTrackerError> {
        let _ = self;
        Ok(())
    }
}

/// Per-repository tracker selection and **project-scoping-only**
/// identifiers. Never carries a connection coordinate (`base_url`,
/// `auth_token_env`) for any variant — those live exclusively on
/// [`TrackerProfile`].
///
/// `#[serde(tag = "kind")]` so the TOML `kind` field selects which fields
/// are required.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrackerConfig {
    /// Default when `tracker` is omitted entirely. Uses the PR's own
    /// repository and the GitHub App installation's existing `Issues: Read`
    /// permission — no additional fields, no additional credential, no
    /// profile.
    ///
    /// `#[serde(rename = "github")]` — see [`TrackerKind::GitHub`] for why
    /// the blanket `rename_all = "snake_case"` cannot be trusted for this
    /// variant name.
    #[serde(rename = "github")]
    #[default]
    GitHub,

    /// A different GitHub repository than the one hosting the PR. Still
    /// uses the same installation credential (no profile needed).
    ///
    /// `#[serde(rename = "github_repository")]` — naive snake_case
    /// word-splitting of `GitHubRepository` produces `"git_hub_repository"`,
    /// not the intended `"github_repository"`.
    #[serde(rename = "github_repository")]
    GitHubRepository {
        /// Owner of the referenced repository.
        owner: String,
        /// Name of the referenced repository.
        repo: String,
    },

    /// Azure DevOps — connection details come from the named
    /// operator-defined profile.
    ///
    /// `#[serde(rename = "azure_devops")]` — see [`TrackerKind::AzureDevOps`]
    /// for why the blanket `rename_all = "snake_case"` cannot be trusted for
    /// this variant name.
    #[serde(rename = "azure_devops")]
    AzureDevOps {
        /// Name of a key in `ApplicationDefaults.tracker_profiles`. Must
        /// refer to a [`TrackerProfile::AzureDevOps`] entry.
        profile: String,
        /// Project-scoping identifier — validated against the
        /// [`ScopingCharset::AlphanumericDashUnderscoreDot`] charset.
        organization: String,
        /// Project-scoping identifier — validated against the
        /// [`ScopingCharset::AlphanumericDashUnderscoreDot`] charset.
        project: String,
    },

    /// Jira — connection details come from the named operator-defined
    /// profile.
    Jira {
        /// Name of a key in `ApplicationDefaults.tracker_profiles`.
        profile: String,
        /// Project-scoping identifier — validated against the
        /// [`ScopingCharset::AlphanumericDashUnderscore`] charset.
        project_key: String,
    },

    /// GitLab — connection details come from the named operator-defined
    /// profile.
    ///
    /// `#[serde(rename = "gitlab")]` — see [`TrackerKind::GitLab`] for why
    /// the blanket `rename_all = "snake_case"` cannot be trusted for this
    /// variant name.
    #[serde(rename = "gitlab")]
    GitLab {
        /// Name of a key in `ApplicationDefaults.tracker_profiles`.
        profile: String,
        /// `"group/project"` path. Project-scoping only; validated against
        /// the [`ScopingCharset::PathSegments`] charset.
        project_path: String,
    },

    /// Linear — connection details come from the named operator-defined
    /// profile.
    Linear {
        /// Name of a key in `ApplicationDefaults.tracker_profiles`.
        profile: String,
        /// Project-scoping identifier — validated against the
        /// [`ScopingCharset::AlphanumericDashUnderscore`] charset.
        team_key: String,
    },
}

/// Which permitted-character table a project-scoping identifier must be
/// checked against before [`validate_scoping_identifier`] allows it
/// through. See §3.5 of the issue-tracker interface specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopingCharset {
    /// ASCII letters, digits, `-`, `_`, `.` — `organization`/`project`
    /// (Azure DevOps).
    AlphanumericDashUnderscoreDot,
    /// ASCII letters, digits, `-`, `_` — `project_key` (Jira), `team_key`
    /// (Linear).
    AlphanumericDashUnderscore,
    /// ASCII letters, digits, `-`, `_`, `.`, `/`, structured as one or more
    /// `group[/subgroup]/project` segments (no leading/trailing `/`, no
    /// `//`, at least two segments) — `project_path` (GitLab).
    PathSegments,
}

/// Validates a repository-controlled project-scoping identifier against its
/// permitted charset before any adapter is allowed to concatenate it into an
/// outbound request path/URL (§3.5).
///
/// `field_name` is included in the returned error message only, for
/// maintainer diagnosis; it does not affect which charset is enforced.
///
/// Task 4.0 RED-phase stub: currently accepts every input unconditionally.
/// The GREEN implementation must reject, with
/// [`IssueTrackerError::InvalidConfiguration`]:
///
/// - a value containing a scheme delimiter (`://` or a bare `//`), `@`,
///   `:`, or whitespace;
/// - any character outside `charset`'s permitted set;
/// - for [`ScopingCharset::PathSegments`] specifically: a leading or
///   trailing `/`, an empty segment, or fewer than two segments.
pub fn validate_scoping_identifier(
    field_name: &str,
    value: &str,
    charset: ScopingCharset,
) -> Result<(), IssueTrackerError> {
    let _ = (field_name, value, charset);
    Ok(())
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
