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
//! # Real adapter construction (Task 9.6)
//!
//! Each non-GitHub arm now looks up its named `profile` in the operator's
//! `profiles` map and constructs the matching adapter:
//!
//! - An unknown profile name is [`IssueTrackerError::InvalidConfiguration`],
//!   raised directly by this function (there is no adapter to delegate the
//!   check to — the profile does not exist at all).
//! - A profile that exists but is the wrong [`TrackerProfile`] variant for
//!   the selected [`TrackerConfig`] kind (e.g. a `Jira` config naming a
//!   profile that is actually `TrackerProfile::AzureDevOps`), or a profile
//!   whose `base_url` is not `https://`, surfaces as
//!   [`IssueTrackerError::InvalidConfiguration`] too — but that check is
//!   performed by the adapter's own `new()` (and, beneath it,
//!   `build_hardened_client`), never reimplemented here. This function only
//!   resolves the profile name; it trusts the adapter constructor to reject
//!   a mismatched or malformed profile.

use std::collections::HashMap;

use crate::azure_devops::AzureDevOpsAdapter;
use crate::config::{TrackerConfig, TrackerProfile};
use crate::gitlab::GitLabAdapter;
use crate::jira::JiraAdapter;
use crate::linear::LinearAdapter;
use crate::{IssueTrackerError, IssueTrackerProvider};

/// Looks up `profile_name` in `profiles`, returning
/// [`IssueTrackerError::InvalidConfiguration`] (naming the unknown profile)
/// if absent. Shared by every non-GitHub arm of
/// [`build_non_github_provider`] so the "unknown profile" error message and
/// classification stay consistent across all four tracker kinds.
fn resolve_profile<'a>(
    profiles: &'a HashMap<String, TrackerProfile>,
    profile_name: &str,
) -> Result<&'a TrackerProfile, IssueTrackerError> {
    profiles.get(profile_name).ok_or_else(|| {
        IssueTrackerError::InvalidConfiguration(format!("unknown tracker profile {profile_name:?}"))
    })
}

/// Upcasts any concrete adapter to the `Box<dyn IssueTrackerProvider>` every
/// arm of [`build_non_github_provider`] returns on success, so the
/// `Box::new(adapter) as Box<dyn IssueTrackerProvider>` cast is written once
/// instead of once per adapter's `new()` call.
fn boxed_provider<P: IssueTrackerProvider + 'static>(adapter: P) -> Box<dyn IssueTrackerProvider> {
    Box::new(adapter)
}

/// Builds the non-GitHub [`IssueTrackerProvider`] adapter selected by
/// `config`, from `config` and the operator's `profiles` map alone.
///
/// # Returns
///
/// - `None` — `config` is [`TrackerConfig::GitHub`] or
///   [`TrackerConfig::GitHubRepository`]; this function never handles the
///   GitHub case. Callers must fall back to the GitHub-specific selection
///   path for those two variants.
/// - `Some(Err(IssueTrackerError::InvalidConfiguration(_)))` — `config` named
///   one of the four non-GitHub kinds, but the named `profile` does not
///   exist in `profiles`, is the wrong [`TrackerProfile`] kind, or has a
///   non-`https://` `base_url`. See the module doc comment for which checks
///   this function performs directly versus which it delegates to the
///   adapter's own `new()`.
/// - `Some(Ok(Box<dyn IssueTrackerProvider>))` — `config` named one of the
///   four non-GitHub kinds and its `profile` resolved to a matching,
///   well-formed [`TrackerProfile`]; the constructed adapter is returned.
pub fn build_non_github_provider(
    config: &TrackerConfig,
    profiles: &HashMap<String, TrackerProfile>,
) -> Option<Result<Box<dyn IssueTrackerProvider>, IssueTrackerError>> {
    match config {
        TrackerConfig::GitHub | TrackerConfig::GitHubRepository { .. } => None,
        TrackerConfig::AzureDevOps {
            profile,
            organization,
            project,
        } => Some(
            resolve_profile(profiles, profile).and_then(|tracker_profile| {
                AzureDevOpsAdapter::new(tracker_profile, organization.clone(), project.clone())
                    .map(boxed_provider)
            }),
        ),
        TrackerConfig::Jira {
            profile,
            project_key,
        } => Some(
            resolve_profile(profiles, profile).and_then(|tracker_profile| {
                JiraAdapter::new(tracker_profile, project_key.clone()).map(boxed_provider)
            }),
        ),
        TrackerConfig::GitLab {
            profile,
            project_path,
        } => Some(
            resolve_profile(profiles, profile).and_then(|tracker_profile| {
                GitLabAdapter::new(tracker_profile, project_path.clone()).map(boxed_provider)
            }),
        ),
        TrackerConfig::Linear { profile, team_key } => Some(
            resolve_profile(profiles, profile).and_then(|tracker_profile| {
                LinearAdapter::new(tracker_profile, team_key.clone()).map(boxed_provider)
            }),
        ),
    }
}

#[cfg(test)]
#[path = "factory_tests.rs"]
mod tests;
