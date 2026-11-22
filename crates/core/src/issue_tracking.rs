//! Tracker-agnostic issue-tracker abstraction, re-exported from the
//! [`merge_warden_issue_trackers`] crate.
//!
//! This module proves the dependency direction `merge_warden_core` ->
//! `merge_warden_issue_trackers` (never the reverse) compiles end to end
//! (Task 3.6, ADR-007). `merge_warden_core` does not yet consume these
//! types for anything beyond this re-export; wiring them into
//! [`crate::config`] fields and the validation pipeline is Task 6 onward.
//!
//! Re-exports [`IssueTrackerProvider`], [`WorkItemReference`],
//! [`CrossProjectHint`], [`WorkItemState`], [`WorkItemResolution`],
//! [`IssueTrackerError`], and [`TrackerKind`] unchanged from
//! `merge_warden_issue_trackers`.

pub use merge_warden_issue_trackers::*;

#[cfg(test)]
#[path = "issue_tracking_tests.rs"]
mod tests;
