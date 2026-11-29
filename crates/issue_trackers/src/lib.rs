//! # Merge Warden Issue Trackers
//!
//! Tracker-agnostic abstraction backing optional work-item reference
//! verification (`verify_exists`), per
//! [ADR-007](../../../docs/adr/ADR-007-issue-tracker-abstraction.md) and the
//! [issue-tracker interface specification](../../../docs/spec/interfaces/issue-tracker.md).
//!
//! `merge_warden_core` depends only on the [`IssueTrackerProvider`] trait and
//! the tracker-agnostic types defined here ([`WorkItemReference`],
//! [`CrossProjectHint`], [`WorkItemState`], [`WorkItemResolution`],
//! [`IssueTrackerError`]); it never imports a concrete tracker's SDK or HTTP
//! client, and it never matches on [`TrackerKind`] for branching logic.
//!
//! Task 3.0 scaffolded the crate and the tracker-agnostic contract only,
//! with `TrackerKind` present as a single-variant placeholder. Task 4.0
//! replaces that placeholder with the full variant set and introduces the
//! [`TrackerProfile`]/[`TrackerConfig`] operator/repository trust-tier split
//! and the shared project-scoping charset validator — see the [`config`]
//! module. Task 5.0 adds the shared, hardened outbound-HTTP-client
//! infrastructure every non-GitHub adapter must use — see the [`http`]
//! module. Task 7.0 adds the `github` adapter (the zero-config default every
//! repository gets) — see the [`github`] module. Task 8.0 adds the
//! non-GitHub provider factory (see [`factory`]) and the fixed-TTL
//! [`cache::WorkItemResolutionCache`] that `core` consumes once per resolved
//! `WorkItemReference` (issue-tracker.md §7/§8) — see those modules' own doc
//! comments for the exact placement rationale. Task 9.1 adds the
//! `azure_devops` adapter — see the [`azure_devops`] module — establishing
//! the [`http::build_hardened_client`]/[`http::send_and_read_capped`] wiring
//! pattern the remaining per-tracker adapters (`jira`, `gitlab`, `linear`)
//! are expected to follow in Tasks 9.2-9.4. Task 9.2 adds the `jira` adapter
//! — see the [`jira`] module — a simpler, single-HTTP-call consumer of the
//! same wiring pattern. Task 9.3 adds the `gitlab` adapter — see the
//! [`gitlab`] module — the one non-GitHub adapter with genuine
//! cross-project routing logic (not merely a defensive backstop), mirroring
//! [`github::GitHubAdapter`]'s cross-project-hint-wins precedence rule. Task
//! 9.4 adds the `linear` adapter — see the [`linear`] module — the first (and
//! only) adapter in this crate that talks GraphQL rather than REST, with a
//! single fixed cloud endpoint (no operator-supplied `base_url`) and a
//! genuine design surface around classifying Linear's HTTP-200-even-for-
//! in-band-errors GraphQL response shape, documented in that module's own
//! doc comment. As of this task all four non-GitHub adapters
//! (`azure_devops`, `jira`, `gitlab`, `linear`) are fully implemented; none
//! is yet wired into the Task 8 factory (Task 9.6's responsibility).

#![deny(missing_docs)]
#![deny(clippy::missing_docs_in_private_items)]

use async_trait::async_trait;

pub mod azure_devops;
pub mod cache;
pub mod config;
pub mod factory;
pub mod github;
pub mod gitlab;
pub mod http;
pub mod jira;
pub mod linear;

pub use config::{TrackerConfig, TrackerKind, TrackerProfile};

/// A work-item reference extracted from a PR title/body by the existing
/// pattern match, re-expressed in a form an [`IssueTrackerProvider`] can
/// resolve.
///
/// Distinct from `developer_platforms::IssueReference` (used by
/// issue-metadata propagation), which is GitHub-specific and only recognises
/// closing keywords. `WorkItemReference` carries whatever the configured
/// tracker's reference syntax implies, which may or may not include
/// cross-project information.
///
/// Derives `Hash` (Task 8.0, added alongside the pre-existing `Eq`) so a
/// `(tracker_identity, WorkItemReference)` pair can key a
/// [`cache::WorkItemResolutionCache`] entry directly in a `HashMap` — no
/// other part of this crate's contract needed hashing before the cache
/// existed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorkItemReference {
    /// Tracker-native key, exactly as it should be looked up — e.g. `"123"`
    /// for GitHub/GitLab, `"456"` for Azure DevOps, `"PROJ-789"` for Jira,
    /// `"ENG-12"` for Linear.
    pub key: String,

    /// Present only when the reference points outside the PR's own
    /// repository/project (e.g. GitHub `owner/repo#42`). `None` means
    /// "resolve against the tracker configured for this PR's own
    /// repository."
    ///
    /// # Correctness invariant
    ///
    /// Only tracker kinds whose reference syntax can express a
    /// cross-project prefix may ever produce `Some(_)` here — GitHub today
    /// (and, optionally, GitLab via a custom pattern). For Jira, Azure
    /// DevOps, and Linear this field is always `None`; there is no
    /// cross-project reference concept for those adapters in this design.
    pub cross_project: Option<CrossProjectHint>,
}

/// Coordinates of a different repository/project than the one the PR lives
/// in, parsed from the reference text itself.
///
/// Derives `Hash` (Task 8.0) for the same reason as [`WorkItemReference`]
/// above: `Option<CrossProjectHint>` is a field of a type that must be
/// hashable to key a [`cache::WorkItemResolutionCache`] entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CrossProjectHint {
    /// Tracker-specific project/repository identifier, e.g. `"owner/repo"`
    /// for GitHub/GitLab.
    pub project: String,
}

/// Tracker-agnostic open/closed concept every adapter must map its own
/// status model onto. There is no third state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkItemState {
    /// The work item is still open / unresolved work, however the native
    /// tracker labels that status.
    Open,
    /// The work item is resolved / done / cancelled, however the native
    /// tracker labels that status.
    Closed,
}

/// Outcome of resolving a [`WorkItemReference`] against a tracker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkItemResolution {
    /// The work item exists; its tracker-native status mapped to `state`.
    Found {
        /// The resolved tracker-agnostic open/closed state.
        state: WorkItemState,
    },

    /// Does not exist, OR credential cannot access the project
    /// (cross-project inaccessible), OR adapter received
    /// `cross_project: Some(_)` but its kind cannot express cross-project
    /// references (defensive), OR reference was beyond the per-event cap.
    /// Never a panic, never silent success.
    NotFound,
}

/// Errors surfaced by an [`IssueTrackerProvider`] implementation.
#[derive(Debug, thiserror::Error)]
pub enum IssueTrackerError {
    /// Transient failure (network, rate limit, 5xx, timeout, oversized
    /// response). Distinct from [`WorkItemResolution::NotFound`] so callers
    /// can fail the check with an accurate message.
    #[error("issue tracker request failed: {0}")]
    RequestFailed(String),

    /// The credential presented was rejected by the tracker (expired/invalid
    /// token, insufficient scope).
    #[error("issue tracker authentication failed: {0}")]
    AuthenticationFailed(String),

    /// The tracker configuration itself is invalid.
    #[error("issue tracker configuration is invalid: {0}")]
    InvalidConfiguration(String),
}

/// Resolves work-item references against a configured issue tracker.
///
/// One implementation per supported tracker (`github`, `azure_devops`,
/// `jira`, `gitlab`, `linear`). `core` holds a `Box<dyn IssueTrackerProvider>`
/// selected at config-resolution time; it never matches on tracker kind
/// itself.
#[async_trait]
pub trait IssueTrackerProvider: Send + Sync {
    /// Resolves a single work-item reference.
    ///
    /// # Returns
    ///
    /// - `Ok(WorkItemResolution::Found { state })` — the work item exists;
    ///   `state` is this adapter's mapping of the tracker's native status.
    /// - `Ok(WorkItemResolution::NotFound)` — the work item does not exist,
    ///   or the configured credential cannot access the referenced
    ///   project/repository, or the reference was beyond the per-event cap,
    ///   or (defensively) the adapter's kind cannot express cross-project
    ///   references but received one anyway.
    /// - `Err(IssueTrackerError)` — the resolution attempt itself failed.
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError>;

    /// Identifies which tracker kind this implementation serves, for
    /// logging and error messages only. Never used for `core`-side
    /// branching.
    fn kind(&self) -> TrackerKind;
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
