//! Fixed-TTL resolution cache for [`crate::IssueTrackerProvider::resolve`]
//! outcomes (Task 8.2 of the issue-tracker abstraction, ADR-007 /
//! `docs/spec/interfaces/issue-tracker.md` §8).
//!
//! # Placement rationale
//!
//! The spec's own code block for `WorkItemResolutionCache` is written
//! entirely in terms of types this crate already owns
//! (`IssueTrackerProvider`, `WorkItemReference`, `WorkItemResolution`,
//! `IssueTrackerError`) and needs nothing from `merge_warden_core` — not
//! even `MAX_WORK_ITEM_REFERENCES_PER_EVENT` (the per-event cap is a
//! *different*, `core`-owned concern: see
//! `merge_warden_core::tracker_provider::cap_work_item_references`, which
//! decides *which* references are even offered to this cache). Keeping the
//! cache here, matching the interface spec's literal placement, means a
//! future consumer of this crate's adapters outside `core` (if one ever
//! exists) gets the same caching behaviour for free, and `core` depends on
//! one more well-tested type rather than re-implementing TTL/eviction logic
//! itself.
//!
//! # TTL
//!
//! Fixed at 60 seconds per issue-tracker.md §8, via [`WorkItemResolutionCache::new`].
//! [`WorkItemResolutionCache::with_ttl`] is `pub(crate)`-only: it exists
//! purely so this module's own tests can exercise expiry without a real
//! 60-second sleep, and is deliberately not part of the public API surface
//! the spec describes (external callers must get the mandated fixed TTL,
//! not a configurable one).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::{IssueTrackerError, IssueTrackerProvider, WorkItemReference, WorkItemResolution};

/// The fixed TTL mandated by issue-tracker.md §8.
const DEFAULT_TTL: Duration = Duration::from_secs(60);

/// A single cached `resolve()` outcome plus the instant it was cached, so
/// expiry can be checked against [`WorkItemResolutionCache`]'s configured
/// TTL. Only ever constructed from an `Ok` resolution -- `Err` results are
/// never cached (see [`WorkItemResolutionCache::get_or_resolve`]).
#[derive(Debug, Clone)]
struct CacheEntry {
    /// The instant this entry was inserted.
    cached_at: Instant,
    /// The cached, successful resolution outcome.
    resolution: WorkItemResolution,
}

/// In-memory, per-process cache of recent `resolve()` outcomes. Not a
/// persistence requirement — lost on process restart, same spirit as
/// `CompiledPatternCache` (ADR-006) — and not shared across processes in a
/// multi-instance deployment.
///
/// Keyed by `(tracker_identity, WorkItemReference)`. `tracker_identity` is
/// supplied by the caller on every [`Self::get_or_resolve`] call -- this
/// cache does not derive it itself, since doing so would require knowledge
/// of `TrackerConfig`/`TrackerProfile` resolution this crate's cache module
/// does not need. Per issue-tracker.md §8, callers MUST derive
/// `tracker_identity` from the resolved `TrackerConfig` (profile name plus
/// scoping identifiers) **and the named profile's own `base_url`** so that
/// an operator's `base_url` edit invalidates stale entries (their key no
/// longer matches any freshly-derived identity string).
pub struct WorkItemResolutionCache {
    /// TTL applied to every entry in `entries`. Always [`DEFAULT_TTL`]
    /// through the public [`Self::new`] constructor; only
    /// [`Self::with_ttl`] (test-only) can override it.
    ttl: Duration,
    /// The backing store. A plain `Mutex<HashMap<..>>` is sufficient per
    /// issue-tracker.md §8's own note: no LRU eviction is required because
    /// the cache is framed as fixed-TTL, not size-bounded.
    entries: Mutex<HashMap<(String, WorkItemReference), CacheEntry>>,
}

impl Default for WorkItemResolutionCache {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkItemResolutionCache {
    /// Builds an empty cache using the fixed 60-second TTL mandated by
    /// issue-tracker.md §8.
    pub fn new() -> Self {
        Self::with_ttl(DEFAULT_TTL)
    }

    /// Test-only escape hatch: builds an empty cache with a caller-supplied
    /// TTL, so unit tests can exercise expiry without a real 60-second
    /// sleep. Not part of the public API surface described in
    /// issue-tracker.md §8 (hence `pub(crate)`) -- external callers always
    /// get [`DEFAULT_TTL`] via [`Self::new`].
    pub(crate) fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Returns a cached `Ok` resolution younger than the TTL, or calls
    /// `provider.resolve(reference)` and caches a successful result before
    /// returning it.
    ///
    /// `Err(IssueTrackerError)` results are never cached: a transient
    /// tracker failure must not suppress a retry on the very next event for
    /// the same reference.
    pub async fn get_or_resolve(
        &self,
        tracker_identity: &str,
        provider: &dyn IssueTrackerProvider,
        reference: &WorkItemReference,
    ) -> Result<WorkItemResolution, IssueTrackerError> {
        let key = (tracker_identity.to_string(), reference.clone());

        // Scoped so the lock is released before the `.await` below --
        // holding a `std::sync::Mutex` guard across an await point would
        // block the executor thread for the lock's entire lifetime.
        {
            // Recover from a poisoned mutex rather than propagating the
            // panic, same rationale as `CompiledPatternCache` (ADR-006):
            // this cache holds only immutable, already-computed resolution
            // values, so no invariant depends on the lock's critical
            // section having completed cleanly.
            let entries = self
                .entries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = entries.get(&key) {
                if entry.cached_at.elapsed() < self.ttl {
                    return Ok(entry.resolution.clone());
                }
            }
        }

        let resolution = provider.resolve(reference).await?;

        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.insert(
            key,
            CacheEntry {
                cached_at: Instant::now(),
                resolution: resolution.clone(),
            },
        );

        Ok(resolution)
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
