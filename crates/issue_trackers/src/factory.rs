//! Non-GitHub `IssueTrackerProvider` factory (Task 8.1 of the issue-tracker
//! abstraction, ADR-007 / `docs/spec/interfaces/issue-tracker.md` §7).
//!
//! # Placement rationale
//!
//! This factory lives in `issue_trackers`, not `core`, because it needs
//! nothing beyond data this crate already owns: a [`TrackerConfig`] and the
//! operator's `HashMap<String, TrackerProfile>`. No concrete external SDK
//! client is required to build any of the four non-GitHub adapters (unlike
//! `github`, whose adapter needs a live `github_bot_sdk::InstallationClient`
//! — see `crate::github::select_github_adapter` and
//! `merge_warden_core::tracker_provider` for how `core` handles that case
//! without ever importing a concrete SDK type itself). Keeping this
//! function here means `core` calls a single free function with plain,
//! already-owned data and never has to reach back into this crate's
//! per-adapter modules individually.
//!
//! # Why this function returns `None` for GitHub/GitHubRepository
//!
//! Selecting the GitHub adapter is [`crate::github::select_github_adapter`]'s
//! job (Task 7.6) — it needs a live `InstallationClient` this function is
//! never given. Returning `None` (rather than, say, an `Err`) lets a caller
//! cheaply distinguish "this isn't my job, ask the GitHub path" from "I
//! tried and failed" without inspecting the config a second time.
//!
//! # Why the non-GitHub arms currently return a placeholder `Err`
//!
//! Task 9 has not yet landed `azure_devops`/`jira`/`gitlab`/`linear` adapter
//! implementations. Per tasks.md's own note for Task 8's factory, each of
//! those four arms is expected, transient WIP: it returns
//! `Some(Err(IssueTrackerError::RequestFailed(_)))` rather than constructing
//! a real adapter. `RequestFailed` (not `InvalidConfiguration`) is the
//! deliberate choice here: "the adapter for this kind doesn't exist yet" is
//! an operational/transient condition from the caller's perspective (retrying
//! later, after a deploy that lands Task 9, resolves it), not a malformed
//! configuration — the `TrackerConfig`/`TrackerProfile` pairing itself may be
//! perfectly valid. `profiles` is already accepted by this signature (even
//! though today's placeholder body does not need to inspect it) so Task 9's
//! landing does not have to change this function's signature — only its body
//! — which is exactly the forward-compatibility Task 8.5 asks for.

use std::collections::HashMap;

use crate::config::{TrackerConfig, TrackerProfile};
use crate::{IssueTrackerError, IssueTrackerProvider};

/// Builds the non-GitHub [`IssueTrackerProvider`] adapter selected by
/// `config`, from `config` and the operator's `profiles` map alone.
///
/// # Returns
///
/// - `None` — `config` is [`TrackerConfig::GitHub`] or
///   [`TrackerConfig::GitHubRepository`]; this function never handles the
///   GitHub case. Callers must fall back to the GitHub-specific selection
///   path for those two variants.
/// - `Some(Err(IssueTrackerError::RequestFailed(_)))` — `config` named one of
///   the four non-GitHub kinds, but the real adapter does not exist yet
///   (Task 9). Expected, transient WIP state; see the module doc comment.
/// - `Some(Ok(Box<dyn IssueTrackerProvider>))` — reserved for Task 9's actual
///   adapter construction; never produced by this function's current body.
pub fn build_non_github_provider(
    config: &TrackerConfig,
    profiles: &HashMap<String, TrackerProfile>,
) -> Option<Result<Box<dyn IssueTrackerProvider>, IssueTrackerError>> {
    // Task 9 will need `profiles` to resolve the named profile into a real
    // adapter's connection details; today's placeholder arms don't inspect
    // it yet (see the module doc comment), but it is already threaded
    // through so Task 9's landing only has to change this function's body.
    let _ = profiles;

    match config {
        TrackerConfig::GitHub | TrackerConfig::GitHubRepository { .. } => None,
        TrackerConfig::AzureDevOps { .. }
        | TrackerConfig::Jira { .. }
        | TrackerConfig::GitLab { .. }
        | TrackerConfig::Linear { .. } => Some(Err(IssueTrackerError::RequestFailed(
            "adapter not yet implemented".to_string(),
        ))),
    }
}

#[cfg(test)]
#[path = "factory_tests.rs"]
mod tests;
