//! Tests for [`WorkItemResolutionCache`] (Task 8.2 / 8.4).
//!
//! # Intent
//!
//! - Tier 1 (specification): a miss calls `resolve` once and returns its
//!   value verbatim; a hit within the TTL avoids a second `resolve` call.
//! - Tier 2 (adversarial/boundary): the cache key is sensitive to both the
//!   full `tracker_identity` string (so a `base_url` edit encoded into that
//!   string invalidates stale entries) and to the `WorkItemReference` itself;
//!   an `Err` outcome is never cached, so the very next lookup retries the
//!   provider rather than replaying the failure; TTL boundary behaviour is
//!   exercised just-before and just-after expiry using a short,
//!   test-only TTL (`with_ttl`) rather than a real 60-second sleep.
//! - Tier 3 (property): for arbitrary tracker-identity/reference-key text, a
//!   second lookup with the same key never re-invokes `resolve`, and the
//!   cache never panics on unusual (but well-typed) input.
//!
//! [`CountingProvider`] is a minimal, hand-written `IssueTrackerProvider`
//! test double recording how many times `resolve` was actually invoked --
//! this is the mechanism that keeps a hardcoded "always return NotFound"
//! cache stub from coincidentally satisfying a hit/miss-shaped assertion
//! without the cache logic itself ever having run.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use proptest::prelude::*;

use super::*;
use crate::config::TrackerKind;
use crate::{CrossProjectHint, WorkItemState};

// ---------------------------------------------------------------------------
// Shared test infrastructure
// ---------------------------------------------------------------------------

/// A single canned `resolve()` outcome, cloneable (unlike
/// `Result<WorkItemResolution, IssueTrackerError>` itself, since
/// `IssueTrackerError` does not derive `Clone`) so [`CountingProvider`] can
/// replay the last-configured outcome indefinitely once its queue is
/// exhausted.
#[derive(Clone)]
enum CannedOutcome {
    Found(WorkItemState),
    NotFound,
    RequestFailed(String),
}

impl CannedOutcome {
    fn into_result(self) -> Result<WorkItemResolution, IssueTrackerError> {
        match self {
            CannedOutcome::Found(state) => Ok(WorkItemResolution::Found { state }),
            CannedOutcome::NotFound => Ok(WorkItemResolution::NotFound),
            CannedOutcome::RequestFailed(message) => Err(IssueTrackerError::RequestFailed(message)),
        }
    }
}

/// Minimal `IssueTrackerProvider` test double that records how many times
/// `resolve` was invoked and replays a queue of canned outcomes in order,
/// repeating the last-dequeued outcome for any call beyond the queue's
/// length.
struct CountingProvider {
    call_count: AtomicUsize,
    outcomes: Mutex<VecDeque<CannedOutcome>>,
    last_outcome: Mutex<Option<CannedOutcome>>,
}

impl CountingProvider {
    fn with_outcomes(outcomes: Vec<CannedOutcome>) -> Self {
        Self {
            call_count: AtomicUsize::new(0),
            outcomes: Mutex::new(outcomes.into_iter().collect()),
            last_outcome: Mutex::new(None),
        }
    }

    /// A provider that returns the same outcome on every call.
    fn always(outcome: CannedOutcome) -> Self {
        Self::with_outcomes(vec![outcome])
    }

    fn calls(&self) -> usize {
        self.call_count.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl IssueTrackerProvider for CountingProvider {
    async fn resolve(
        &self,
        _reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        self.call_count.fetch_add(1, Ordering::SeqCst);

        let next = self.outcomes.lock().expect("mutex poisoned").pop_front();
        let outcome = match next {
            Some(outcome) => {
                *self.last_outcome.lock().expect("mutex poisoned") = Some(outcome.clone());
                outcome
            }
            None => self
                .last_outcome
                .lock()
                .expect("mutex poisoned")
                .clone()
                .expect("CountingProvider called with no outcomes configured"),
        };

        outcome.into_result()
    }

    fn kind(&self) -> TrackerKind {
        TrackerKind::GitHub
    }
}

/// A throwaway reference distinguished only by `key`.
fn reference(key: &str) -> WorkItemReference {
    WorkItemReference {
        key: key.to_string(),
        cross_project: None,
    }
}

// ---------------------------------------------------------------------------
// Tier 1: specification tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_cache_miss_calls_resolve_once_and_returns_providers_value() {
    let cache = WorkItemResolutionCache::new();
    let provider = CountingProvider::always(CannedOutcome::Found(WorkItemState::Open));

    let result = cache
        .get_or_resolve("identity-a", &provider, &reference("1"))
        .await
        .expect("provider configured for Ok");

    assert_eq!(
        result,
        WorkItemResolution::Found {
            state: WorkItemState::Open
        }
    );
    assert_eq!(provider.calls(), 1);
}

#[tokio::test]
async fn test_cache_hit_within_ttl_does_not_call_resolve_again() {
    let cache = WorkItemResolutionCache::new();
    let provider = CountingProvider::always(CannedOutcome::NotFound);
    let reference = reference("42");

    let _ = cache
        .get_or_resolve("identity-a", &provider, &reference)
        .await;
    assert_eq!(provider.calls(), 1, "first call must hit the provider");

    let second = cache
        .get_or_resolve("identity-a", &provider, &reference)
        .await
        .expect("cached Ok result");

    assert_eq!(
        provider.calls(),
        1,
        "second call within the TTL must be served from the cache, not the provider"
    );
    assert_eq!(second, WorkItemResolution::NotFound);
}

// ---------------------------------------------------------------------------
// Tier 2: adversarial / boundary tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_cache_key_is_sensitive_to_tracker_identity_base_url_change() {
    let cache = WorkItemResolutionCache::new();
    let provider = CountingProvider::always(CannedOutcome::Found(WorkItemState::Open));
    let shared_reference = reference("7");

    // Two identity strings differing only in the embedded base_url portion
    // -- exactly how a profile edit changes `tracker_identity` per
    // issue-tracker.md §8.
    let _ = cache
        .get_or_resolve(
            "ado_internal|https://old-host.example.com",
            &provider,
            &shared_reference,
        )
        .await;
    let _ = cache
        .get_or_resolve(
            "ado_internal|https://new-host.example.com",
            &provider,
            &shared_reference,
        )
        .await;

    assert_eq!(
        provider.calls(),
        2,
        "a base_url change embedded in tracker_identity must miss the cache, not reuse the old entry"
    );
}

#[tokio::test]
async fn test_cache_distinguishes_entries_by_reference_under_the_same_identity() {
    let cache = WorkItemResolutionCache::new();
    let provider = CountingProvider::always(CannedOutcome::NotFound);

    let _ = cache
        .get_or_resolve("identity-a", &provider, &reference("1"))
        .await;
    let _ = cache
        .get_or_resolve("identity-a", &provider, &reference("2"))
        .await;

    assert_eq!(
        provider.calls(),
        2,
        "two distinct references under the same tracker_identity must not collide in the cache"
    );
}

#[tokio::test]
async fn test_cache_err_result_is_never_cached_and_next_lookup_retries() {
    let cache = WorkItemResolutionCache::new();
    let provider = CountingProvider::with_outcomes(vec![
        CannedOutcome::RequestFailed("tracker unavailable".to_string()),
        CannedOutcome::Found(WorkItemState::Closed),
    ]);
    let shared_reference = reference("99");

    let first = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await;
    assert!(
        matches!(first, Err(IssueTrackerError::RequestFailed(_))),
        "expected the first call's Err to propagate, got {first:?}"
    );
    assert_eq!(provider.calls(), 1);

    let second = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await
        .expect("second call configured to succeed");

    assert_eq!(
        provider.calls(),
        2,
        "a cached Err must never suppress the next lookup's retry"
    );
    assert_eq!(
        second,
        WorkItemResolution::Found {
            state: WorkItemState::Closed
        }
    );
}

#[tokio::test]
async fn test_cache_hit_just_before_ttl_expiry_is_still_served_from_cache() {
    let cache = WorkItemResolutionCache::with_ttl(Duration::from_millis(200));
    let provider = CountingProvider::always(CannedOutcome::NotFound);
    let shared_reference = reference("1");

    let _ = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let _ = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await;

    assert_eq!(
        provider.calls(),
        1,
        "a lookup well within the TTL must still be a cache hit"
    );
}

#[tokio::test]
async fn test_cache_miss_after_ttl_expiry_calls_resolve_again() {
    let cache = WorkItemResolutionCache::with_ttl(Duration::from_millis(50));
    let provider = CountingProvider::always(CannedOutcome::NotFound);
    let shared_reference = reference("1");

    let _ = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let _ = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await;

    assert_eq!(
        provider.calls(),
        2,
        "a lookup well past the TTL must miss the cache and re-invoke the provider"
    );
}

#[tokio::test]
async fn test_cache_hit_returns_the_providers_actual_value_not_a_hardcoded_one() {
    let cache = WorkItemResolutionCache::new();
    let provider = CountingProvider::always(CannedOutcome::Found(WorkItemState::Closed));
    let shared_reference = WorkItemReference {
        key: "321".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        }),
    };

    let first = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await
        .expect("provider configured for Ok");
    let second = cache
        .get_or_resolve("identity-a", &provider, &shared_reference)
        .await
        .expect("cached Ok result");

    assert_eq!(
        first,
        WorkItemResolution::Found {
            state: WorkItemState::Closed
        }
    );
    assert_eq!(first, second);
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    /// For arbitrary tracker-identity and reference-key text (including
    /// pathological strings), a second lookup with the identical identity
    /// and reference never re-invokes the provider, and nothing panics.
    #[test]
    fn prop_repeated_lookup_with_same_key_never_calls_resolve_twice(
        identity in ".*",
        key in ".*",
    ) {
        let runtime = tokio::runtime::Runtime::new().expect("failed to build test runtime");
        let calls = runtime.block_on(async {
            let cache = WorkItemResolutionCache::new();
            let provider = CountingProvider::always(CannedOutcome::NotFound);
            let reference = reference(&key);

            let _ = cache.get_or_resolve(&identity, &provider, &reference).await;
            let _ = cache.get_or_resolve(&identity, &provider, &reference).await;

            provider.calls()
        });

        prop_assert_eq!(calls, 1);
    }
}
