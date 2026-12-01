//! Tracker-provider resolution and the per-event reference-count cap (Task
//! 8.0 of the issue-tracker abstraction, ADR-007 /
//! `docs/spec/interfaces/issue-tracker.md` §7/§10).
//!
//! # Why this lives in `core`, not `issue_trackers`
//!
//! [`resolve_tracker_provider`] is the one place that must combine two
//! fundamentally different sources of an [`IssueTrackerProvider`]: a
//! pre-built GitHub default (which needed a concrete
//! `github_bot_sdk::InstallationClient` to construct, something `core` must
//! never import — see the next section) and the four non-GitHub adapters,
//! built fresh from plain data by
//! `merge_warden_issue_trackers::factory::build_non_github_provider`. That
//! combination is `core`-specific dispatch logic (it reads
//! `TrackerConfig::kind()`, exactly the kind of branching
//! `merge_warden_issue_trackers` itself is documented to never do on
//! `core`'s behalf), so it belongs here, alongside the
//! [`MAX_WORK_ITEM_REFERENCES_PER_EVENT`](crate::config::MAX_WORK_ITEM_REFERENCES_PER_EVENT)
//! enforcement in [`cap_work_item_references`] — both are needed by the same
//! future caller, `core::checks::check_work_item_reference` (Task 10).
//!
//! # Why `core` never constructs a `GitHubAdapter` directly
//!
//! `docs/spec/interfaces/issue-tracker.md` §7 fixes the dependency
//! direction: `core` depends only on the `IssueTrackerProvider` trait and
//! the tracker-agnostic types, never on a concrete tracker SDK. The
//! existing, binding precedent for this exact shape of problem is
//! [`crate::MergeWarden::with_issue_provider`]: `core` receives an
//! already-constructed `Box<dyn IssueMetadataProvider>` from whoever *does*
//! hold the concrete SDK client (`crates/server`/`crates/cli`, via
//! `developer_platforms::GitHubProvider::new`). This module's
//! [`crate::MergeWarden::with_github_tracker_provider`] mirrors that
//! exactly: the GitHub-default `IssueTrackerProvider` is built once, outside
//! `core`, by whoever already calls
//! `merge_warden_issue_trackers::github::select_github_adapter`, and handed
//! to `core` as a trait object. [`resolve_tracker_provider`] below only ever
//! *consumes* that already-built provider for the GitHub case; it never
//! constructs one.

use std::collections::HashMap;

use lazy_static::lazy_static;

use crate::config::MAX_WORK_ITEM_REFERENCES_PER_EVENT;
use crate::issue_tracking as issue_trackers;
use issue_trackers::cache::WorkItemResolutionCache;
use issue_trackers::{
    IssueTrackerError, IssueTrackerProvider, TrackerConfig, TrackerKind, TrackerProfile,
    WorkItemReference, WorkItemResolution,
};

lazy_static! {
    /// Process-wide [`WorkItemResolutionCache`] consulted by
    /// [`crate::checks::check_work_item_reference`] (Task 10), mirroring
    /// [`crate::config::COMPILED_PATTERN_CACHE`]'s singleton placement
    /// exactly (ADR-006's precedent, applied to ADR-007): a cache scoped to
    /// a single `MergeWarden` instance would never actually be reused across
    /// webhook events for the same PR when a fresh `MergeWarden` is
    /// constructed per event, which would defeat the cache's whole purpose
    /// (issue-tracker.md §8 — "in-memory, per-process").
    ///
    /// `#[allow(dead_code)]`: not yet called from any production call site —
    /// wiring this into `check_work_item_reference`'s `verify_exists = true`
    /// resolve/aggregate loop is Task 10.4/10.5's responsibility (currently
    /// a `todo!()` stub). Exercised directly by `merge_warden_issue_trackers::cache`'s
    /// own unit tests in the meantime.
    #[allow(dead_code)]
    pub(crate) static ref WORK_ITEM_RESOLUTION_CACHE: WorkItemResolutionCache =
        WorkItemResolutionCache::new();
}

/// Derives the [`WorkItemResolutionCache`] key component identifying *which*
/// tracker connection a resolution applies to, per issue-tracker.md §8's own
/// requirement: "callers MUST derive `tracker_identity` from the resolved
/// `TrackerConfig` (profile name plus scoping identifiers) **and the named
/// profile's own `base_url`** so that an operator's `base_url` edit
/// invalidates stale entries."
///
/// `repo_owner`/`repo_name` are needed ONLY for the two `GitHub`-kind
/// variants: a bare [`TrackerConfig::GitHub`] carries no owner/repo of its
/// own (it implicitly means "this PR's own repository" — only the caller
/// knows which repository that is), so the identity must be derived from the
/// caller-supplied repository coordinates to avoid two different
/// repositories' identical-looking references (e.g. both referencing
/// `"#42"`) colliding in the process-wide cache.
///
/// `#[allow(dead_code)]`: see [`WORK_ITEM_RESOLUTION_CACHE`]'s own doc
/// comment — not yet called until Task 10.4/10.5 wires the resolve/aggregate
/// loop in for real.
#[allow(dead_code)]
pub(crate) fn tracker_identity(
    tracker: &TrackerConfig,
    profiles: &HashMap<String, TrackerProfile>,
    repo_owner: &str,
    repo_name: &str,
) -> String {
    match tracker {
        TrackerConfig::GitHub => format!("github:{repo_owner}/{repo_name}"),
        TrackerConfig::GitHubRepository { owner, repo } => format!("github:{owner}/{repo}"),
        TrackerConfig::AzureDevOps {
            profile,
            organization,
            project,
        } => {
            let base_url = profile_base_url(profiles, profile);
            format!("azure_devops:{profile}:{base_url}:{organization}/{project}")
        }
        TrackerConfig::Jira {
            profile,
            project_key,
        } => {
            let base_url = profile_base_url(profiles, profile);
            format!("jira:{profile}:{base_url}:{project_key}")
        }
        TrackerConfig::GitLab {
            profile,
            project_path,
        } => {
            let base_url = profile_base_url(profiles, profile);
            format!("gitlab:{profile}:{base_url}:{project_path}")
        }
        TrackerConfig::Linear { profile, team_key } => {
            // Linear has no `base_url` (single fixed cloud endpoint) — see
            // `TrackerProfile::Linear`'s own doc comment.
            format!("linear:{profile}:{team_key}")
        }
    }
}

/// Looks up `profile_name` in `profiles` and renders its `base_url`, or an
/// empty string when the profile is missing (defensive — an unknown profile
/// is rejected by `validate_tracker_configuration` long before
/// `tracker_identity` would ever be called with it in practice) or is a
/// [`TrackerProfile::Linear`] (which has no `base_url` field at all).
#[allow(dead_code)]
fn profile_base_url(profiles: &HashMap<String, TrackerProfile>, profile_name: &str) -> String {
    match profiles.get(profile_name) {
        Some(TrackerProfile::AzureDevOps { base_url, .. })
        | Some(TrackerProfile::Jira { base_url, .. })
        | Some(TrackerProfile::GitLab { base_url, .. }) => base_url.clone(),
        Some(TrackerProfile::Linear { .. }) | None => String::new(),
    }
}

/// Wrapper solely so `#[derive(Debug)]` on
/// [`crate::MergeWarden`] keeps compiling. Unlike
/// `merge_warden_developer_platforms::IssueMetadataProvider`,
/// [`IssueTrackerProvider`] carries no `Debug` supertrait, so a bare
/// `Box<dyn IssueTrackerProvider>` field cannot be derived-`Debug`. This
/// type exists purely as that workaround and is never inspected for its
/// wrapped value's actual content; it is `pub(crate)` because it is an
/// internal `MergeWarden` field's type, not part of this crate's public API.
///
/// Wired in for real (Task 10.3): `MergeWarden::check_work_item_reference`
/// reads `.0` on every call and forwards it to
/// `crate::checks::check_work_item_reference`'s `github_tracker_provider`
/// parameter, which in turn feeds [`resolve_tracker_provider`]. The field
/// itself is also exercised directly by this module's own tests
/// (`tracker_provider_tests.rs`).
pub(crate) struct OpaqueGitHubTrackerProvider(pub(crate) Box<dyn IssueTrackerProvider>);

impl std::fmt::Debug for OpaqueGitHubTrackerProvider {
    /// Always prints a fixed placeholder — the wrapped provider's actual
    /// state is never meaningful for a `{:?}` rendering of `MergeWarden`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpaqueGitHubTrackerProvider")
            .finish_non_exhaustive()
    }
}

/// The result of resolving an [`IssueTrackerProvider`] for one
/// [`TrackerConfig`] — either the caller-supplied GitHub default (borrowed;
/// it lives as long as the `MergeWarden` instance that owns it) or a freshly
/// constructed non-GitHub adapter (owned; built fresh on every call by
/// `merge_warden_issue_trackers::factory::build_non_github_provider`).
pub enum ResolvedTrackerProvider<'a> {
    /// `tracker.kind() == TrackerKind::GitHub` — the caller-supplied
    /// default, borrowed from wherever it is stored (e.g.
    /// `MergeWarden::github_tracker_provider`).
    GitHubDefault(&'a dyn IssueTrackerProvider),
    /// Any other `TrackerKind` — an adapter built fresh for this one
    /// resolution by `merge_warden_issue_trackers::factory::build_non_github_provider`.
    NonGitHub(Box<dyn IssueTrackerProvider>),
}

impl<'a> ResolvedTrackerProvider<'a> {
    /// Borrows the resolved provider, regardless of which variant produced
    /// it — the single call site a future `check_work_item_reference` (Task
    /// 10) needs to invoke [`IssueTrackerProvider::resolve`] without
    /// matching on the variant itself.
    pub fn as_provider(&self) -> &dyn IssueTrackerProvider {
        match self {
            ResolvedTrackerProvider::GitHubDefault(provider) => *provider,
            ResolvedTrackerProvider::NonGitHub(provider) => provider.as_ref(),
        }
    }
}

/// Resolves the correct [`IssueTrackerProvider`] for `tracker`, dispatching
/// between the caller-supplied GitHub default and
/// `merge_warden_issue_trackers::factory::build_non_github_provider` without
/// `core` ever constructing a concrete tracker SDK client itself (see this
/// module's doc comment).
///
/// # Arguments
///
/// * `tracker` - The resolved, repository/org-merged [`TrackerConfig`] for
///   this PR event (`CurrentPullRequestValidationConfiguration::tracker`).
/// * `profiles` - The operator's `ApplicationDefaults.tracker_profiles` map,
///   forwarded verbatim to `build_non_github_provider`.
/// * `github_default` - The `MergeWarden`-held GitHub provider, if one was
///   injected via [`crate::MergeWarden::with_github_tracker_provider`].
///   `None` when `tracker.kind() != TrackerKind::GitHub` is of no
///   consequence; `None` when it IS `TrackerKind::GitHub` is a
///   configuration error (below).
///
/// # Returns
///
/// - `Ok(ResolvedTrackerProvider::GitHubDefault(_))` — `tracker` resolved to
///   `TrackerKind::GitHub` and a default provider was available.
/// - `Ok(ResolvedTrackerProvider::NonGitHub(_))` — `tracker` resolved to any
///   other kind and `build_non_github_provider` produced an adapter
///   (reserved for Task 9; today that factory's non-GitHub arms always
///   return `Err`, so this variant is not yet reachable in practice).
/// - `Err(IssueTrackerError::InvalidConfiguration(_))` — `tracker` resolved
///   to `TrackerKind::GitHub` but `github_default` was `None` (the
///   `MergeWarden` instance was never given one), or `tracker` resolved to a
///   non-GitHub kind that `build_non_github_provider` itself rejected as
///   `None` (unreachable in correct operation, since every non-GitHub
///   `TrackerKind` has a corresponding `TrackerConfig` variant
///   `build_non_github_provider` recognises — guarded defensively rather
///   than panicking).
/// - `Err(_)` (any other variant) — propagated verbatim from
///   `build_non_github_provider` (e.g. today's Task-9-placeholder
///   `RequestFailed`).
pub fn resolve_tracker_provider<'a>(
    tracker: &TrackerConfig,
    profiles: &HashMap<String, TrackerProfile>,
    github_default: Option<&'a dyn IssueTrackerProvider>,
) -> Result<ResolvedTrackerProvider<'a>, IssueTrackerError> {
    if tracker.kind() == TrackerKind::GitHub {
        return github_default
            .map(ResolvedTrackerProvider::GitHubDefault)
            .ok_or_else(|| {
                IssueTrackerError::InvalidConfiguration(
                    "no GitHub tracker provider configured".to_string(),
                )
            });
    }

    match issue_trackers::factory::build_non_github_provider(tracker, profiles) {
        Some(Ok(provider)) => Ok(ResolvedTrackerProvider::NonGitHub(provider)),
        Some(Err(err)) => Err(err),
        None => Err(IssueTrackerError::InvalidConfiguration(format!(
            "no non-GitHub provider factory recognised tracker kind {:?}",
            tracker.kind()
        ))),
    }
}

/// One [`WorkItemReference`] from a single PR event, tagged with whether
/// [`cap_work_item_references`] decided it should actually be resolved
/// against the configured tracker or treated as pre-resolved `NotFound`
/// because it fell beyond
/// [`MAX_WORK_ITEM_REFERENCES_PER_EVENT`](crate::config::MAX_WORK_ITEM_REFERENCES_PER_EVENT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CappedReference {
    /// Within the cap — the caller must still resolve this reference (via
    /// the tracker provider / resolution cache).
    ToResolve(WorkItemReference),
    /// Beyond the cap — deterministically `NotFound` per issue-tracker.md
    /// §10; never actually sent to the tracker, never `Err`.
    PreResolvedNotFound(WorkItemReference),
}

impl CappedReference {
    /// Borrows the wrapped reference regardless of which variant this is.
    pub fn reference(&self) -> &WorkItemReference {
        match self {
            CappedReference::ToResolve(reference) => reference,
            CappedReference::PreResolvedNotFound(reference) => reference,
        }
    }

    /// `Some(WorkItemResolution::NotFound)` for a [`CappedReference::PreResolvedNotFound`]
    /// (the cap's deterministic, never-an-error outcome); `None` for
    /// [`CappedReference::ToResolve`], signalling the caller must still
    /// perform a real resolution.
    pub fn pre_resolved(&self) -> Option<WorkItemResolution> {
        match self {
            CappedReference::ToResolve(_) => None,
            CappedReference::PreResolvedNotFound(_) => Some(WorkItemResolution::NotFound),
        }
    }
}

/// Enforces
/// [`MAX_WORK_ITEM_REFERENCES_PER_EVENT`](crate::config::MAX_WORK_ITEM_REFERENCES_PER_EVENT)
/// (issue-tracker.md §10) on a list of distinct [`WorkItemReference`]s
/// extracted from a single PR event.
///
/// Returns a [`Vec<CappedReference>`] the same length as `references`, in
/// the same order: the first
/// `MAX_WORK_ITEM_REFERENCES_PER_EVENT` entries are
/// [`CappedReference::ToResolve`]; every entry beyond that is
/// [`CappedReference::PreResolvedNotFound`] — deterministically
/// `WorkItemResolution::NotFound`, never `Err`, and never silently dropped
/// in a way that would make the event's outcome depend on reference count or
/// ordering in an undocumented way. Calling this function twice with the
/// same input slice always produces the same output.
pub fn cap_work_item_references(references: &[WorkItemReference]) -> Vec<CappedReference> {
    references
        .iter()
        .enumerate()
        .map(|(index, reference)| {
            if index < MAX_WORK_ITEM_REFERENCES_PER_EVENT {
                CappedReference::ToResolve(reference.clone())
            } else {
                CappedReference::PreResolvedNotFound(reference.clone())
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "tracker_provider_tests.rs"]
mod tests;
