//! Contract tests for the tracker-agnostic types and the `IssueTrackerProvider`
//! trait scaffolded in `lib.rs` (Task 3.0 of the issue-tracker abstraction,
//! ADR-007 / FR-012 / FR-013).
//!
//! # Intent
//!
//! This task introduces no adapters and no behaviour beyond field/variant
//! construction, so these tests are deliberately weighted toward the
//! *shape* of the public contract every later task is built against:
//!
//! - Tier 1 (specification): every field name, variant name, and
//!   `#[error(...)]` message template matches the authoritative interface
//!   spec (`docs/spec/interfaces/issue-tracker.md` §1, §2) exactly — a
//!   rename or reordering here would silently break Task 4 onward.
//! - Tier 2 (adversarial/boundary): equality is field-sensitive (not a
//!   constant-true/false stub), error messages carry the caller's payload
//!   verbatim rather than a hardcoded placeholder, and a minimal mock
//!   `IssueTrackerProvider` proves the trait is object-safe, `Send + Sync`,
//!   and dispatches correctly through `dyn` and across an `await`/thread
//!   boundary for every `Ok`/`Err` return shape.
//! - Tier 3 (property): the equality, clone, and error-message-preservation
//!   invariants hold across generated inputs, not just the handful of
//!   literals exercised by Tier 1/2.
//!
//! No test reaches into private state — everything exercises the public
//! API (`super::*`) exactly as `core` and future adapters will.

use super::*;
use proptest::prelude::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

// ---------------------------------------------------------------------------
// Tier 1: specification tests — WorkItemReference / CrossProjectHint
// ---------------------------------------------------------------------------

#[test]
fn test_work_item_reference_stores_key_verbatim() {
    let reference = WorkItemReference {
        key: "PROJ-789".to_string(),
        cross_project: None,
    };

    assert_eq!(reference.key, "PROJ-789");
}

#[test]
fn test_work_item_reference_without_cross_project_is_none() {
    let reference = WorkItemReference {
        key: "123".to_string(),
        cross_project: None,
    };

    assert!(reference.cross_project.is_none());
}

#[test]
fn test_work_item_reference_with_cross_project_hint_present() {
    let reference = WorkItemReference {
        key: "42".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        }),
    };

    assert_eq!(
        reference.cross_project,
        Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        })
    );
}

#[test]
fn test_work_item_reference_equality_requires_same_key() {
    let a = WorkItemReference {
        key: "1".to_string(),
        cross_project: None,
    };
    let b = WorkItemReference {
        key: "2".to_string(),
        cross_project: None,
    };

    assert_ne!(a, b);
}

#[test]
fn test_work_item_reference_equality_requires_same_cross_project() {
    let a = WorkItemReference {
        key: "1".to_string(),
        cross_project: None,
    };
    let b = WorkItemReference {
        key: "1".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        }),
    };

    assert_ne!(a, b);
}

#[test]
fn test_work_item_reference_clone_produces_equal_value() {
    let original = WorkItemReference {
        key: "ENG-12".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        }),
    };

    let cloned = original.clone();

    assert_eq!(original, cloned);
}

#[test]
fn test_cross_project_hint_stores_project_verbatim() {
    let hint = CrossProjectHint {
        project: "owner/repo".to_string(),
    };

    assert_eq!(hint.project, "owner/repo");
}

#[test]
fn test_cross_project_hint_equality_requires_same_project() {
    let a = CrossProjectHint {
        project: "owner/repo".to_string(),
    };
    let b = CrossProjectHint {
        project: "owner/other-repo".to_string(),
    };

    assert_ne!(a, b);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — WorkItemState / WorkItemResolution
// ---------------------------------------------------------------------------

#[test]
fn test_work_item_state_open_and_closed_are_distinct() {
    assert_ne!(WorkItemState::Open, WorkItemState::Closed);
}

#[test]
fn test_work_item_state_is_copy() {
    let state = WorkItemState::Open;
    let copied = state; // would fail to compile on the next line if not `Copy`
    assert_eq!(state, copied);
}

#[test]
fn test_work_item_resolution_found_open_not_equal_found_closed() {
    let open = WorkItemResolution::Found {
        state: WorkItemState::Open,
    };
    let closed = WorkItemResolution::Found {
        state: WorkItemState::Closed,
    };

    assert_ne!(open, closed);
}

#[test]
fn test_work_item_resolution_found_not_equal_not_found() {
    let found = WorkItemResolution::Found {
        state: WorkItemState::Open,
    };

    assert_ne!(found, WorkItemResolution::NotFound);
}

#[test]
fn test_work_item_resolution_found_equal_when_state_matches() {
    let a = WorkItemResolution::Found {
        state: WorkItemState::Closed,
    };
    let b = WorkItemResolution::Found {
        state: WorkItemState::Closed,
    };

    assert_eq!(a, b);
}

#[test]
fn test_work_item_resolution_not_found_equal_to_itself() {
    assert_eq!(WorkItemResolution::NotFound, WorkItemResolution::NotFound);
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — IssueTrackerError message templates
// ---------------------------------------------------------------------------

#[test]
fn test_issue_tracker_error_request_failed_message_format() {
    let error = IssueTrackerError::RequestFailed("upstream timed out".to_string());

    assert_eq!(
        error.to_string(),
        "issue tracker request failed: upstream timed out"
    );
}

#[test]
fn test_issue_tracker_error_authentication_failed_message_format() {
    let error = IssueTrackerError::AuthenticationFailed("token expired".to_string());

    assert_eq!(
        error.to_string(),
        "issue tracker authentication failed: token expired"
    );
}

#[test]
fn test_issue_tracker_error_invalid_configuration_message_format() {
    let error = IssueTrackerError::InvalidConfiguration("unknown profile 'x'".to_string());

    assert_eq!(
        error.to_string(),
        "issue tracker configuration is invalid: unknown profile 'x'"
    );
}

#[test]
fn test_issue_tracker_error_variant_messages_are_pairwise_distinct_for_same_payload() {
    let payload = "boom".to_string();

    let request_failed = IssueTrackerError::RequestFailed(payload.clone()).to_string();
    let auth_failed = IssueTrackerError::AuthenticationFailed(payload.clone()).to_string();
    let invalid_config = IssueTrackerError::InvalidConfiguration(payload).to_string();

    assert_ne!(request_failed, auth_failed);
    assert_ne!(request_failed, invalid_config);
    assert_ne!(auth_failed, invalid_config);
}

#[test]
fn test_issue_tracker_error_preserves_empty_message() {
    let error = IssueTrackerError::RequestFailed(String::new());

    assert_eq!(error.to_string(), "issue tracker request failed: ");
}

#[test]
fn test_issue_tracker_error_preserves_unicode_message() {
    let error = IssueTrackerError::AuthenticationFailed("凭证已过期 🔒".to_string());

    assert_eq!(
        error.to_string(),
        "issue tracker authentication failed: 凭证已过期 🔒"
    );
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests — TrackerKind (minimal placeholder, Task 3 scope)
// ---------------------------------------------------------------------------

#[test]
fn test_tracker_kind_github_variant_is_comparable() {
    assert_eq!(TrackerKind::GitHub, TrackerKind::GitHub);
}

#[test]
fn test_tracker_kind_is_copy() {
    let kind = TrackerKind::GitHub;
    let copied = kind; // fails to compile on the next line if not `Copy`
    assert_eq!(kind, copied);
}

// ---------------------------------------------------------------------------
// Tier 2: boundary tests — native key shapes from every supported tracker
// ---------------------------------------------------------------------------

#[test]
fn test_work_item_reference_accepts_github_numeric_key() {
    let reference = WorkItemReference {
        key: "123".to_string(),
        cross_project: None,
    };
    assert_eq!(reference.key, "123");
}

#[test]
fn test_work_item_reference_accepts_azure_devops_numeric_key() {
    let reference = WorkItemReference {
        key: "456".to_string(),
        cross_project: None,
    };
    assert_eq!(reference.key, "456");
}

#[test]
fn test_work_item_reference_accepts_jira_project_key() {
    let reference = WorkItemReference {
        key: "PROJ-789".to_string(),
        cross_project: None,
    };
    assert_eq!(reference.key, "PROJ-789");
}

#[test]
fn test_work_item_reference_accepts_linear_team_key() {
    let reference = WorkItemReference {
        key: "ENG-12".to_string(),
        cross_project: None,
    };
    assert_eq!(reference.key, "ENG-12");
}

#[test]
fn test_work_item_reference_preserves_empty_key_without_panic() {
    let reference = WorkItemReference {
        key: String::new(),
        cross_project: None,
    };
    assert_eq!(reference.key, "");
}

#[test]
fn test_work_item_reference_preserves_unicode_key() {
    let reference = WorkItemReference {
        key: "名前-42".to_string(),
        cross_project: None,
    };
    assert_eq!(reference.key, "名前-42");
}

#[test]
fn test_cross_project_hint_preserves_owner_slash_repo_shape() {
    let hint = CrossProjectHint {
        project: "octocat/hello-world".to_string(),
    };
    assert_eq!(hint.project, "octocat/hello-world");
}

// ---------------------------------------------------------------------------
// Tier 2: trait-object / Send+Sync / dispatch tests
// ---------------------------------------------------------------------------

/// Canned outcome a [`MockProvider`] should produce from `resolve`.
///
/// `IssueTrackerError` deliberately derives neither `Clone` nor `PartialEq`
/// in the production contract (`lib.rs`), so this test-only type exists to
/// let a single `MockProvider` be configured once and polled for its
/// `resolve()` outcome repeatedly across a test, without smuggling those
/// derives onto the production type just to make the test harness
/// convenient.
#[derive(Debug, Clone)]
enum MockOutcome {
    /// `resolve` should return `Ok(WorkItemResolution::Found { state })`.
    Found(WorkItemState),
    /// `resolve` should return `Ok(WorkItemResolution::NotFound)`.
    NotFound,
    /// `resolve` should return `Err(IssueTrackerError::RequestFailed(_))`.
    RequestFailed(String),
    /// `resolve` should return `Err(IssueTrackerError::AuthenticationFailed(_))`.
    AuthenticationFailed(String),
    /// `resolve` should return `Err(IssueTrackerError::InvalidConfiguration(_))`.
    InvalidConfiguration(String),
}

/// Minimal, hand-written mock used purely to prove the trait contract — not
/// a real tracker adapter (those arrive in later tasks). Records every
/// reference it was asked to resolve and how many times `resolve` was
/// invoked, so tests can assert both the dispatched return value and that
/// the argument actually reached the implementation (not silently dropped
/// by a trivial stub).
struct MockProvider {
    /// Fixed `TrackerKind` this mock reports from `kind()`.
    kind: TrackerKind,
    /// Canned outcome returned by every `resolve` call.
    outcome: MockOutcome,
    /// Number of times `resolve` has been invoked.
    call_count: AtomicUsize,
    /// Every `WorkItemReference` passed to `resolve`, in call order.
    seen_references: Mutex<Vec<WorkItemReference>>,
}

impl MockProvider {
    /// Builds a mock that always returns `outcome` from `resolve` and
    /// reports `kind` from `kind()`.
    fn new(kind: TrackerKind, outcome: MockOutcome) -> Self {
        Self {
            kind,
            outcome,
            call_count: AtomicUsize::new(0),
            seen_references: Mutex::new(Vec::new()),
        }
    }

    /// Number of `resolve` invocations observed so far.
    fn calls(&self) -> usize {
        self.call_count.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl IssueTrackerProvider for MockProvider {
    async fn resolve(
        &self,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        self.call_count.fetch_add(1, Ordering::SeqCst);
        self.seen_references
            .lock()
            .expect("mock mutex poisoned")
            .push(reference.clone());
        match &self.outcome {
            MockOutcome::Found(state) => Ok(WorkItemResolution::Found { state: *state }),
            MockOutcome::NotFound => Ok(WorkItemResolution::NotFound),
            MockOutcome::RequestFailed(message) => {
                Err(IssueTrackerError::RequestFailed(message.clone()))
            }
            MockOutcome::AuthenticationFailed(message) => {
                Err(IssueTrackerError::AuthenticationFailed(message.clone()))
            }
            MockOutcome::InvalidConfiguration(message) => {
                Err(IssueTrackerError::InvalidConfiguration(message.clone()))
            }
        }
    }

    fn kind(&self) -> TrackerKind {
        self.kind
    }
}

/// A throwaway reference used by tests that don't care about its content,
/// only about how the provider dispatches on it.
fn arbitrary_reference() -> WorkItemReference {
    WorkItemReference {
        key: "1".to_string(),
        cross_project: None,
    }
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_dispatches_found_open() {
    let provider: Box<dyn IssueTrackerProvider> = Box::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::Found(WorkItemState::Open),
    ));

    let result = provider
        .resolve(&arbitrary_reference())
        .await
        .expect("mock configured for Ok outcome");

    assert_eq!(
        result,
        WorkItemResolution::Found {
            state: WorkItemState::Open
        }
    );
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_dispatches_found_closed() {
    let provider: Box<dyn IssueTrackerProvider> = Box::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::Found(WorkItemState::Closed),
    ));

    let result = provider
        .resolve(&arbitrary_reference())
        .await
        .expect("mock configured for Ok outcome");

    assert_eq!(
        result,
        WorkItemResolution::Found {
            state: WorkItemState::Closed
        }
    );
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_dispatches_not_found() {
    let provider: Box<dyn IssueTrackerProvider> = Box::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::NotFound,
    ));

    let result = provider
        .resolve(&arbitrary_reference())
        .await
        .expect("mock configured for Ok outcome");

    assert_eq!(result, WorkItemResolution::NotFound);
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_dispatches_request_failed_error() {
    let provider: Box<dyn IssueTrackerProvider> = Box::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::RequestFailed("timeout".to_string()),
    ));

    let result = provider.resolve(&arbitrary_reference()).await;

    match result {
        Err(IssueTrackerError::RequestFailed(message)) => assert_eq!(message, "timeout"),
        other => panic!("expected Err(RequestFailed), got {other:?}"),
    }
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_dispatches_authentication_failed_error() {
    let provider: Box<dyn IssueTrackerProvider> = Box::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::AuthenticationFailed("bad token".to_string()),
    ));

    let result = provider.resolve(&arbitrary_reference()).await;

    match result {
        Err(IssueTrackerError::AuthenticationFailed(message)) => assert_eq!(message, "bad token"),
        other => panic!("expected Err(AuthenticationFailed), got {other:?}"),
    }
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_dispatches_invalid_configuration_error() {
    let provider: Box<dyn IssueTrackerProvider> = Box::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::InvalidConfiguration("missing profile".to_string()),
    ));

    let result = provider.resolve(&arbitrary_reference()).await;

    match result {
        Err(IssueTrackerError::InvalidConfiguration(message)) => {
            assert_eq!(message, "missing profile")
        }
        other => panic!("expected Err(InvalidConfiguration), got {other:?}"),
    }
}

#[tokio::test]
async fn test_issue_tracker_provider_receives_exact_reference_passed_by_caller() {
    let provider = MockProvider::new(TrackerKind::GitHub, MockOutcome::NotFound);
    let reference = WorkItemReference {
        key: "PROJ-789".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        }),
    };

    let _ = provider.resolve(&reference).await;

    let seen = provider.seen_references.lock().expect("mutex poisoned");
    assert_eq!(seen.as_slice(), [reference]);
}

#[tokio::test]
async fn test_issue_tracker_provider_resolve_call_count_increments_once_per_invocation() {
    let provider = MockProvider::new(TrackerKind::GitHub, MockOutcome::NotFound);
    assert_eq!(provider.calls(), 0);

    let _ = provider.resolve(&arbitrary_reference()).await;
    assert_eq!(provider.calls(), 1);

    let _ = provider.resolve(&arbitrary_reference()).await;
    assert_eq!(provider.calls(), 2);
}

#[tokio::test]
async fn test_issue_tracker_provider_kind_returns_configured_tracker_kind() {
    let provider = MockProvider::new(TrackerKind::GitHub, MockOutcome::NotFound);

    assert_eq!(provider.kind(), TrackerKind::GitHub);
}

/// Compile-time proof that a concrete `IssueTrackerProvider` implementation
/// satisfies the trait's `Send + Sync` supertrait bound. This function only
/// needs to type-check: if `IssueTrackerProvider` ever lost its
/// `Send + Sync` bound, `impl IssueTrackerProvider for MockProvider` above
/// would already fail to compile — this assertion pins that guarantee at an
/// explicit, independently readable call site.
fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn test_mock_provider_satisfies_send_sync_bound() {
    assert_send_sync::<MockProvider>();
}

#[tokio::test]
async fn test_issue_tracker_provider_trait_object_is_usable_across_a_spawned_task() {
    let provider: Arc<dyn IssueTrackerProvider> = Arc::new(MockProvider::new(
        TrackerKind::GitHub,
        MockOutcome::Found(WorkItemState::Open),
    ));

    let moved = provider.clone();
    let result = tokio::spawn(async move { moved.resolve(&arbitrary_reference()).await })
        .await
        .expect("spawned task panicked")
        .expect("mock configured for Ok outcome");

    assert_eq!(
        result,
        WorkItemResolution::Found {
            state: WorkItemState::Open
        }
    );
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// A `WorkItemReference` built from any generated key/cross-project
    /// payload and compared to a clone of itself must be equal — guards
    /// against a hand-rolled `PartialEq`/`Clone` that ignores a field (e.g.
    /// a stub that always returns `true`/`false` regardless of content).
    #[test]
    fn test_work_item_reference_clone_is_always_equal_to_original(
        key in ".*",
        cross_project_project in proptest::option::of(".*"),
    ) {
        let reference = WorkItemReference {
            key,
            cross_project: cross_project_project.map(|project| CrossProjectHint { project }),
        };

        let cloned = reference.clone();

        prop_assert_eq!(reference, cloned);
    }

    /// Two references with different keys (and both no cross-project hint)
    /// must never compare equal — guards against an `Eq` impl that ignores
    /// `key` entirely.
    #[test]
    fn test_work_item_reference_with_different_keys_are_never_equal(
        key_a in ".+",
        key_b in ".+",
    ) {
        prop_assume!(key_a != key_b);

        let a = WorkItemReference { key: key_a, cross_project: None };
        let b = WorkItemReference { key: key_b, cross_project: None };

        prop_assert_ne!(a, b);
    }

    /// `WorkItemResolution::Found` equality must track the inner `state`
    /// exactly: equal states compare equal, differing states never do. This
    /// also pins the "no third state" invariant from the spec by
    /// exhaustively covering both `WorkItemState` variants across many
    /// generated combinations.
    #[test]
    fn test_work_item_resolution_found_equality_tracks_state(
        state_a_is_open in any::<bool>(),
        state_b_is_open in any::<bool>(),
    ) {
        let state_a = if state_a_is_open { WorkItemState::Open } else { WorkItemState::Closed };
        let state_b = if state_b_is_open { WorkItemState::Open } else { WorkItemState::Closed };

        let found_a = WorkItemResolution::Found { state: state_a };
        let found_b = WorkItemResolution::Found { state: state_b };

        if state_a_is_open == state_b_is_open {
            prop_assert_eq!(found_a, found_b);
        } else {
            prop_assert_ne!(found_a, found_b);
        }
    }

    /// `IssueTrackerError::RequestFailed`'s `Display` output must carry the
    /// caller-supplied payload verbatim — a stub that hardcodes a fixed
    /// message, truncates, or escapes the payload fails this for some
    /// generated input.
    #[test]
    fn test_issue_tracker_error_request_failed_display_contains_payload_verbatim(payload in ".*") {
        let error = IssueTrackerError::RequestFailed(payload.clone());
        prop_assert_eq!(
            error.to_string(),
            format!("issue tracker request failed: {payload}")
        );
    }

    /// Same verbatim-payload invariant as above, for `AuthenticationFailed`.
    #[test]
    fn test_issue_tracker_error_authentication_failed_display_contains_payload_verbatim(payload in ".*") {
        let error = IssueTrackerError::AuthenticationFailed(payload.clone());
        prop_assert_eq!(
            error.to_string(),
            format!("issue tracker authentication failed: {payload}")
        );
    }

    /// Same verbatim-payload invariant as above, for `InvalidConfiguration`.
    #[test]
    fn test_issue_tracker_error_invalid_configuration_display_contains_payload_verbatim(payload in ".*") {
        let error = IssueTrackerError::InvalidConfiguration(payload.clone());
        prop_assert_eq!(
            error.to_string(),
            format!("issue tracker configuration is invalid: {payload}")
        );
    }

    /// For any shared payload, the three `IssueTrackerError` variants must
    /// never render identically — guards against a lazy implementation that
    /// collapses all three `#[error(...)]` templates onto the same string.
    #[test]
    fn test_issue_tracker_error_variants_render_distinctly_for_arbitrary_shared_payload(payload in ".*") {
        let request_failed = IssueTrackerError::RequestFailed(payload.clone()).to_string();
        let auth_failed = IssueTrackerError::AuthenticationFailed(payload.clone()).to_string();
        let invalid_config = IssueTrackerError::InvalidConfiguration(payload).to_string();

        prop_assert_ne!(&request_failed, &auth_failed);
        prop_assert_ne!(&request_failed, &invalid_config);
        prop_assert_ne!(&auth_failed, &invalid_config);
    }
}
