//! Smoke test proving `merge_warden_core` can reach the
//! `merge_warden_issue_trackers` contract through [`super`]'s re-export
//! (Task 3.6 acceptance criterion: the dependency direction `core ->
//! issue_trackers` compiles end to end). Not a behavioral test — the
//! tracker-agnostic types themselves are already covered by
//! `merge_warden_issue_trackers`'s own test suite.

use super::*;

#[test]
fn test_issue_tracker_types_are_reachable_through_core_re_export() {
    let reference = WorkItemReference {
        key: "123".to_string(),
        cross_project: Some(CrossProjectHint {
            project: "owner/repo".to_string(),
        }),
    };

    let resolution = WorkItemResolution::Found {
        state: WorkItemState::Open,
    };

    let error = IssueTrackerError::RequestFailed("boom".to_string());

    assert_eq!(reference.key, "123");
    assert_eq!(
        resolution,
        WorkItemResolution::Found {
            state: WorkItemState::Open
        }
    );
    assert_eq!(error.to_string(), "issue tracker request failed: boom");
    assert_eq!(TrackerKind::GitHub, TrackerKind::GitHub);
}
