//! Tests for [`resolve_tracker_provider`], [`cap_work_item_references`], and
//! the `MergeWarden::with_github_tracker_provider` builder (Task 8.1 / 8.3 /
//! 8.4).
//!
//! # Intent
//!
//! - Tier 1 (specification): `resolve_tracker_provider` selects the injected
//!   GitHub default for `TrackerKind::GitHub` and dispatches to
//!   `build_non_github_provider` for every other kind;
//!   `with_github_tracker_provider` actually stores what it is given;
//!   `cap_work_item_references` passes references within the cap through
//!   unchanged as `ToResolve`.
//! - Tier 2 (adversarial/boundary): no silent GitHub-default fallback for a
//!   non-GitHub kind; a missing GitHub default is a clear
//!   `InvalidConfiguration` error, never a panic; the factory's placeholder
//!   error propagates verbatim; the cap's 19/20/21 boundary; order
//!   preservation; and determinism across repeated calls with the same
//!   input.
//! - Tier 3 (property): for any reference-count `n`, the cap always keeps
//!   exactly `min(n, 20)` `ToResolve` entries and `n.saturating_sub(20)`
//!   `PreResolvedNotFound` entries, in the original order, and never panics.
//!
//! [`CountingProvider`] is a minimal, hand-written `IssueTrackerProvider`
//! test double, local to this file (deliberately not shared with
//! `merge_warden_issue_trackers::cache_tests`'s own copy -- these are
//! separate crates with separate test-only infrastructure).

use std::collections::HashMap;

use merge_warden_developer_platforms::errors::Error as PlatformError;
use merge_warden_developer_platforms::models::{
    Comment, CommitStatus, Label, PullRequest, PullRequestFile, Review,
};
use merge_warden_developer_platforms::{ConfigFetcher, PullRequestProvider};
use proptest::prelude::*;

use super::*;
use crate::issue_tracking::TrackerKind;
use crate::MergeWarden;

// ---------------------------------------------------------------------------
// Shared test infrastructure
// ---------------------------------------------------------------------------

/// Minimal `PullRequestProvider` + `ConfigFetcher` test double used only to
/// satisfy `MergeWarden<P>`'s type parameter bound -- no test in this file
/// calls `process_pull_request`, so every method is `unimplemented!()`.
#[derive(Debug)]
struct DummyPlatformProvider;

#[async_trait::async_trait]
impl PullRequestProvider for DummyPlatformProvider {
    async fn get_pull_request(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<PullRequest, PlatformError> {
        unimplemented!()
    }
    async fn add_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _comment: &str,
    ) -> Result<(), PlatformError> {
        unimplemented!()
    }
    async fn add_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _labels: &[String],
    ) -> Result<(), PlatformError> {
        unimplemented!()
    }
    async fn delete_comment(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _comment_id: u64,
    ) -> Result<(), PlatformError> {
        unimplemented!()
    }
    async fn list_comments(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Comment>, PlatformError> {
        unimplemented!()
    }
    async fn list_available_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
    ) -> Result<Vec<Label>, PlatformError> {
        unimplemented!()
    }
    async fn remove_label(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _label: &str,
    ) -> Result<(), PlatformError> {
        unimplemented!()
    }
    async fn list_applied_labels(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Label>, PlatformError> {
        unimplemented!()
    }
    async fn update_pr_check_status(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
        _state: &str,
        _check_name: &str,
        _description: &str,
        _details_url: &str,
    ) -> Result<(), PlatformError> {
        unimplemented!()
    }
    async fn get_pull_request_files(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<PullRequestFile>, PlatformError> {
        unimplemented!()
    }
    async fn list_pr_reviews(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _pr_number: u64,
    ) -> Result<Vec<Review>, PlatformError> {
        unimplemented!()
    }
    async fn get_commit_statuses(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<CommitStatus>, PlatformError> {
        Ok(vec![])
    }
    async fn find_pull_requests_for_commit(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _commit_sha: &str,
    ) -> Result<Vec<u64>, PlatformError> {
        Ok(vec![])
    }
}

#[async_trait::async_trait]
impl ConfigFetcher for DummyPlatformProvider {
    async fn fetch_config(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
    ) -> Result<Option<String>, PlatformError> {
        Ok(None)
    }
    async fn fetch_config_at_ref(
        &self,
        _repo_owner: &str,
        _repo_name: &str,
        _path: &str,
        _git_ref: &str,
    ) -> Result<Option<String>, PlatformError> {
        Ok(None)
    }
}

/// Minimal `IssueTrackerProvider` test double recording how many times
/// `resolve` was invoked.
struct CountingProvider {
    call_count: std::sync::atomic::AtomicUsize,
    kind: TrackerKind,
}

impl CountingProvider {
    fn new(kind: TrackerKind) -> Self {
        Self {
            call_count: std::sync::atomic::AtomicUsize::new(0),
            kind,
        }
    }

    fn calls(&self) -> usize {
        self.call_count.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl IssueTrackerProvider for CountingProvider {
    async fn resolve(
        &self,
        _reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        self.call_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(WorkItemResolution::NotFound)
    }

    fn kind(&self) -> TrackerKind {
        self.kind
    }
}

fn no_profiles() -> HashMap<String, TrackerProfile> {
    HashMap::new()
}

/// A `WorkItemReference` distinguished only by `key`.
fn reference(key: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: None,
    }
}

/// Builds `n` distinct `WorkItemReference`s keyed `"0".."n-1"`, in order.
fn references(n: usize) -> Vec<WorkItemReference> {
    (0..n).map(|i| reference(&i.to_string())).collect()
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests
// ---------------------------------------------------------------------------

#[test]
fn test_resolve_tracker_provider_selects_github_default_for_tracker_config_github() {
    let github_default = CountingProvider::new(TrackerKind::GitHub);

    let resolved = resolve_tracker_provider(
        &TrackerConfig::GitHub,
        &no_profiles(),
        Some(&github_default as &dyn IssueTrackerProvider),
    )
    .expect("GitHub default was supplied");

    assert!(matches!(
        resolved,
        ResolvedTrackerProvider::GitHubDefault(_)
    ));
}

#[test]
fn test_with_github_tracker_provider_stores_the_supplied_provider() {
    let provider: Box<dyn IssueTrackerProvider> =
        Box::new(CountingProvider::new(TrackerKind::GitHub));
    let warden = MergeWarden::new(DummyPlatformProvider).with_github_tracker_provider(provider);

    let stored = warden
        .github_tracker_provider
        .as_ref()
        .expect("provider must be stored by the builder");
    assert_eq!(stored.0.kind(), TrackerKind::GitHub);
}

#[test]
fn test_with_github_tracker_provider_also_works_after_with_config_constructor() {
    let provider: Box<dyn IssueTrackerProvider> =
        Box::new(CountingProvider::new(TrackerKind::GitHub));
    let warden = MergeWarden::with_config(
        DummyPlatformProvider,
        crate::config::CurrentPullRequestValidationConfiguration::default(),
    )
    .with_github_tracker_provider(provider);

    assert!(warden.github_tracker_provider.is_some());
}

#[tokio::test]
async fn test_resolve_tracker_provider_github_default_dispatches_through_to_the_injected_provider()
{
    let github_default = CountingProvider::new(TrackerKind::GitHub);

    let resolved = resolve_tracker_provider(
        &TrackerConfig::GitHub,
        &no_profiles(),
        Some(&github_default as &dyn IssueTrackerProvider),
    )
    .expect("GitHub default was supplied");

    let _ = resolved.as_provider().resolve(&reference("1")).await;

    assert_eq!(
        github_default.calls(),
        1,
        "resolve_tracker_provider's GitHubDefault variant must wrap the exact \
         injected provider, not a freshly constructed stand-in"
    );
}

#[test]
fn test_opaque_github_tracker_provider_debug_prints_fixed_placeholder() {
    let provider: Box<dyn IssueTrackerProvider> =
        Box::new(CountingProvider::new(TrackerKind::GitHub));
    let wrapped = OpaqueGitHubTrackerProvider(provider);

    let rendered = format!("{wrapped:?}");

    // The doc comment on `OpaqueGitHubTrackerProvider`'s `Debug` impl
    // promises a fixed placeholder regardless of the wrapped provider's
    // actual state -- a mutant that replaces the `fmt` body with a no-op
    // `Ok(())` (writing nothing to the formatter) would leave `rendered`
    // empty and fail this assertion.
    assert!(
        rendered.contains("OpaqueGitHubTrackerProvider"),
        "expected the fixed placeholder struct name in the Debug rendering, got {rendered:?}"
    );
}

#[test]
fn test_cap_work_item_references_keeps_all_entries_as_to_resolve_within_the_cap() {
    let input = references(5);

    let capped = cap_work_item_references(&input);

    assert_eq!(capped.len(), 5);
    for (original, capped_entry) in input.iter().zip(capped.iter()) {
        assert_eq!(capped_entry, &CappedReference::ToResolve(original.clone()));
    }
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests
// ---------------------------------------------------------------------------

#[test]
fn test_resolve_tracker_provider_errors_when_github_selected_but_no_default_injected() {
    let result = resolve_tracker_provider(&TrackerConfig::GitHub, &no_profiles(), None);

    match result {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        Ok(_) => panic!("expected Err(InvalidConfiguration(_)), got Ok(_)"),
        Err(other) => panic!("expected InvalidConfiguration, got Err({other})"),
    }
}

#[test]
fn test_resolve_tracker_provider_never_uses_github_default_for_non_github_kind() {
    let github_default = CountingProvider::new(TrackerKind::GitHub);
    let config = TrackerConfig::Jira {
        profile: "jira_support".to_string(),
        project_key: "PROJ".to_string(),
    };

    let result = resolve_tracker_provider(
        &config,
        &no_profiles(),
        Some(&github_default as &dyn IssueTrackerProvider),
    );

    // Whatever the outcome (today: the Task-9 placeholder `Err`), it must
    // never be the injected GitHub default -- a stub that ignores
    // `tracker.kind()` and always prefers the GitHub default when present
    // would fail this assertion.
    assert!(!matches!(
        result,
        Ok(ResolvedTrackerProvider::GitHubDefault(_))
    ));
}

#[test]
fn test_resolve_tracker_provider_propagates_factory_unknown_profile_error_for_non_github_kind() {
    // Task 9.6 wired the real `azure_devops` adapter into the factory; an
    // unknown profile name (as here, against an empty profile map) now
    // surfaces as `InvalidConfiguration` naming the unknown profile, not the
    // Task 8 placeholder `RequestFailed`. This test only confirms the error
    // still propagates through `resolve_tracker_provider` unchanged -- it
    // does not re-test the factory's own profile-lookup logic, which is
    // covered directly in `crates/issue_trackers/src/factory_tests.rs`.
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_internal".to_string(),
        organization: "my-collection".to_string(),
        project: "MyProject".to_string(),
    };

    let result = resolve_tracker_provider(&config, &no_profiles(), None);

    match result {
        Err(IssueTrackerError::InvalidConfiguration(_)) => {}
        Ok(_) => {
            panic!("expected Err(InvalidConfiguration(_)) propagated from the factory, got Ok(_)")
        }
        Err(other) => {
            panic!("expected InvalidConfiguration(_) propagated from the factory, got Err({other})")
        }
    }
}

#[test]
fn test_cap_work_item_references_boundary_at_nineteen_is_all_to_resolve() {
    let capped = cap_work_item_references(&references(19));

    assert_eq!(
        capped.iter().filter(|c| c.pre_resolved().is_none()).count(),
        19
    );
    assert_eq!(
        capped.iter().filter(|c| c.pre_resolved().is_some()).count(),
        0
    );
}

#[test]
fn test_cap_work_item_references_boundary_at_twenty_is_all_to_resolve() {
    let capped = cap_work_item_references(&references(20));

    assert_eq!(
        capped.iter().filter(|c| c.pre_resolved().is_none()).count(),
        20
    );
    assert_eq!(
        capped.iter().filter(|c| c.pre_resolved().is_some()).count(),
        0
    );
}

#[test]
fn test_cap_work_item_references_boundary_at_twenty_one_caps_exactly_one() {
    let capped = cap_work_item_references(&references(21));

    assert_eq!(
        capped.iter().filter(|c| c.pre_resolved().is_none()).count(),
        20
    );
    assert_eq!(
        capped.iter().filter(|c| c.pre_resolved().is_some()).count(),
        1
    );
    assert_eq!(
        capped.last().expect("non-empty").pre_resolved(),
        Some(WorkItemResolution::NotFound)
    );
}

#[test]
fn test_cap_work_item_references_preserves_input_order() {
    let input = references(25);

    let capped = cap_work_item_references(&input);

    assert_eq!(capped.len(), input.len());
    for (original, capped_entry) in input.iter().zip(capped.iter()) {
        assert_eq!(capped_entry.reference(), original);
    }
}

#[test]
fn test_cap_work_item_references_is_deterministic_across_repeated_calls() {
    let input = references(30);

    let first = cap_work_item_references(&input);
    let second = cap_work_item_references(&input);

    assert_eq!(first, second);
}

#[test]
fn test_cap_work_item_references_capped_entries_are_never_err_shaped() {
    let capped = cap_work_item_references(&references(25));

    for entry in capped.iter().filter(|c| c.pre_resolved().is_some()) {
        assert_eq!(entry.pre_resolved(), Some(WorkItemResolution::NotFound));
    }
}

#[test]
fn test_cap_work_item_references_handles_empty_input_without_panicking() {
    let capped = cap_work_item_references(&[]);

    assert!(capped.is_empty());
}

// ---------------------------------------------------------------------------
// `tracker_identity` — cache-key correctness (QA audit, Task 10 high-value
// area 5). `tracker_identity` itself is never exercised directly by
// `check_tests.rs` (which only observes it indirectly through
// `WORK_ITEM_RESOLUTION_CACHE` behaviour for `TrackerConfig::GitHub`); these
// tests pin down its exact string shape for every `TrackerConfig` variant,
// in particular that a profile's `base_url` is embedded for every
// self-hostable kind -- the documented promise ("an operator's `base_url`
// edit invalidates stale entries") is otherwise unverified for every
// non-GitHub variant.
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_identity_github_bare_uses_caller_supplied_repo_coordinates() {
    let identity = tracker_identity(&TrackerConfig::GitHub, &no_profiles(), "acme", "widgets");

    assert_eq!(identity, "github:acme/widgets");
}

#[test]
fn test_tracker_identity_github_bare_distinguishes_different_repos() {
    let a = tracker_identity(&TrackerConfig::GitHub, &no_profiles(), "acme", "widgets");
    let b = tracker_identity(&TrackerConfig::GitHub, &no_profiles(), "acme", "gadgets");

    assert_ne!(
        a, b,
        "two different repositories must never collide under a bare GitHub selection"
    );
}

#[test]
fn test_tracker_identity_github_repository_ignores_caller_supplied_coordinates() {
    // `TrackerConfig::GitHubRepository` carries its OWN owner/repo -- the
    // caller-supplied `repo_owner`/`repo_name` (belonging to the PR's own
    // repository) must be ignored entirely.
    let config = TrackerConfig::GitHubRepository {
        owner: "upstream-owner".to_string(),
        repo: "upstream-repo".to_string(),
    };

    let identity = tracker_identity(&config, &no_profiles(), "fork-owner", "fork-repo");

    assert_eq!(identity, "github:upstream-owner/upstream-repo");
}

#[test]
fn test_tracker_identity_azure_devops_embeds_profile_base_url_and_scoping() {
    let mut profiles = no_profiles();
    profiles.insert(
        "ado_main".to_string(),
        TrackerProfile::AzureDevOps {
            base_url: "https://dev.azure.com/acme".to_string(),
            auth_token_env: "ADO_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_main".to_string(),
        organization: "acme-org".to_string(),
        project: "Widgets".to_string(),
    };

    let identity = tracker_identity(&config, &profiles, "owner", "repo");

    assert_eq!(
        identity,
        "azure_devops:ado_main:https://dev.azure.com/acme:acme-org/Widgets"
    );
}

#[test]
fn test_tracker_identity_azure_devops_different_base_url_changes_identity() {
    // Pins down the documented cache-invalidation promise: editing a
    // profile's `base_url` (Azure DevOps Server migration, tenant change,
    // etc.) must change the identity string so stale cache entries are never
    // reused against the new endpoint.
    let config = TrackerConfig::AzureDevOps {
        profile: "ado_main".to_string(),
        organization: "acme-org".to_string(),
        project: "Widgets".to_string(),
    };
    let mut profiles_v1 = no_profiles();
    profiles_v1.insert(
        "ado_main".to_string(),
        TrackerProfile::AzureDevOps {
            base_url: "https://dev.azure.com/acme".to_string(),
            auth_token_env: "ADO_TOKEN".to_string(),
        },
    );
    let mut profiles_v2 = no_profiles();
    profiles_v2.insert(
        "ado_main".to_string(),
        TrackerProfile::AzureDevOps {
            base_url: "https://ado.acme.internal".to_string(),
            auth_token_env: "ADO_TOKEN".to_string(),
        },
    );

    let identity_v1 = tracker_identity(&config, &profiles_v1, "owner", "repo");
    let identity_v2 = tracker_identity(&config, &profiles_v2, "owner", "repo");

    assert_ne!(
        identity_v1, identity_v2,
        "a base_url edit on the same named profile must invalidate the old cache key"
    );
}

#[test]
fn test_tracker_identity_jira_embeds_profile_base_url_and_project_key() {
    let mut profiles = no_profiles();
    profiles.insert(
        "jira_main".to_string(),
        TrackerProfile::Jira {
            base_url: "https://acme.atlassian.net".to_string(),
            auth_token_env: "JIRA_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::Jira {
        profile: "jira_main".to_string(),
        project_key: "PROJ".to_string(),
    };

    let identity = tracker_identity(&config, &profiles, "owner", "repo");

    assert_eq!(identity, "jira:jira_main:https://acme.atlassian.net:PROJ");
}

#[test]
fn test_tracker_identity_gitlab_embeds_profile_base_url_and_project_path() {
    let mut profiles = no_profiles();
    profiles.insert(
        "gitlab_main".to_string(),
        TrackerProfile::GitLab {
            base_url: "https://gitlab.acme.internal".to_string(),
            auth_token_env: "GITLAB_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::GitLab {
        profile: "gitlab_main".to_string(),
        project_path: "acme/widgets".to_string(),
    };

    let identity = tracker_identity(&config, &profiles, "owner", "repo");

    assert_eq!(
        identity,
        "gitlab:gitlab_main:https://gitlab.acme.internal:acme/widgets"
    );
}

#[test]
fn test_tracker_identity_linear_has_no_base_url_component() {
    // Linear has no `base_url` field at all (single fixed cloud endpoint,
    // per `TrackerProfile::Linear`'s own doc comment) -- the identity must
    // still be well-formed and distinguishable by team_key alone.
    let mut profiles = no_profiles();
    profiles.insert(
        "linear_main".to_string(),
        TrackerProfile::Linear {
            auth_token_env: "LINEAR_TOKEN".to_string(),
        },
    );
    let config = TrackerConfig::Linear {
        profile: "linear_main".to_string(),
        team_key: "ENG".to_string(),
    };

    let identity = tracker_identity(&config, &profiles, "owner", "repo");

    assert_eq!(identity, "linear:linear_main:ENG");
}

#[test]
fn test_tracker_identity_jira_and_azure_devops_never_collide_on_identical_scoping_text() {
    // Two different tracker kinds configured with coincidentally identical
    // profile name / base_url / scoping-identifier text must never collide
    // -- the kind prefix (`jira:` vs `azure_devops:`) is load-bearing.
    let mut profiles = no_profiles();
    profiles.insert(
        "shared_name".to_string(),
        TrackerProfile::Jira {
            base_url: "https://shared.example.com".to_string(),
            auth_token_env: "TOKEN".to_string(),
        },
    );
    let jira_config = TrackerConfig::Jira {
        profile: "shared_name".to_string(),
        project_key: "X".to_string(),
    };
    let jira_identity = tracker_identity(&jira_config, &profiles, "owner", "repo");

    let mut profiles2 = no_profiles();
    profiles2.insert(
        "shared_name".to_string(),
        TrackerProfile::AzureDevOps {
            base_url: "https://shared.example.com".to_string(),
            auth_token_env: "TOKEN".to_string(),
        },
    );
    // Reuse "X" split across organization/project so the scoping text after
    // the base_url renders identically to the Jira case's "X".
    let ado_config = TrackerConfig::AzureDevOps {
        profile: "shared_name".to_string(),
        organization: "".to_string(),
        project: "X".to_string(),
    };
    let ado_identity = tracker_identity(&ado_config, &profiles2, "owner", "repo");

    assert_ne!(jira_identity, ado_identity);
}

#[test]
fn test_tracker_identity_missing_profile_defensively_renders_empty_base_url() {
    // `profile_base_url` defensively returns an empty string for an unknown
    // profile name (validated out long before `tracker_identity` would
    // realistically be called with it) rather than panicking.
    let config = TrackerConfig::Jira {
        profile: "does_not_exist".to_string(),
        project_key: "PROJ".to_string(),
    };

    let identity = tracker_identity(&config, &no_profiles(), "owner", "repo");

    assert_eq!(identity, "jira:does_not_exist::PROJ");
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// For any reference count `n` (bounded to keep the test fast), the cap
    /// always keeps exactly `min(n, 20)` `ToResolve` entries and
    /// `n.saturating_sub(20)` `PreResolvedNotFound` entries, in the original
    /// order, and never panics.
    #[test]
    fn prop_cap_keeps_exactly_min_n_twenty_to_resolve(n in 0usize..100) {
        let input = references(n);
        let capped = cap_work_item_references(&input);

        let expected_to_resolve = n.min(20);
        let expected_pre_resolved = n.saturating_sub(20);

        prop_assert_eq!(capped.len(), n);
        prop_assert_eq!(
            capped.iter().filter(|c| c.pre_resolved().is_none()).count(),
            expected_to_resolve
        );
        prop_assert_eq!(
            capped.iter().filter(|c| c.pre_resolved().is_some()).count(),
            expected_pre_resolved
        );

        for (original, capped_entry) in input.iter().zip(capped.iter()) {
            prop_assert_eq!(capped_entry.reference(), original);
        }
    }
}
