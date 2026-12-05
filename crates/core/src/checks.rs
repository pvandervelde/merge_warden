//! # Validation Checks
//!
//! This module contains the validation checks that are performed on pull requests.
//!
//! The checks are organized into submodules:
//! - `title`: Validates that PR titles follow the Conventional Commits format
//! - `work_item`: Validates that PR descriptions reference a work item or issue
//!
//! These checks are used by the `MergeWarden` to determine if a PR is valid
//! and can be merged.

use crate::{
    config::{BypassRule, CurrentPullRequestValidationConfiguration, VALID_PR_TYPES},
    issue_tracking::{
        CrossProjectHint, IssueTrackerError, IssueTrackerProvider, WorkItemReference,
        WorkItemResolution, WorkItemState,
    },
    size::PrSizeInfo,
    validation_result::{BypassInfo, BypassRuleType, ValidationResult},
};
use merge_warden_developer_platforms::models::{PullRequest, PullRequestFile, User};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

/// Compiled once at first use. Handles all four supported closing-keyword formats:
/// `#NNN`, `GH-NNN`, full GitHub URL, and `owner/repo#NNN` (including dots in names).
static CLOSING_ISSUE_REGEX: OnceLock<Regex> = OnceLock::new();

/// Returns the compiled closing-issue regex, initialising it on first call.
fn closing_issue_regex() -> &'static Regex {
    CLOSING_ISSUE_REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)(fixes|closes|resolves)\s+(#(\d+)|GH-(\d+)|https://github\.com/([^/\s]+)/([^/\s]+)/issues/(\d+)|([a-zA-Z0-9_.-]+)/([a-zA-Z0-9_.-]+)#(\d+))",
        )
        .expect("CLOSING_ISSUE_REGEX is a valid regex")
    })
}

/// Compiled once at first use. Matches any issue reference keyword — both closing
/// (`fixes`, `closes`, `resolves`) and informational (`references`, `relates to`) —
/// in all four supported reference formats.
static ANY_ISSUE_REGEX: OnceLock<Regex> = OnceLock::new();

/// Returns the compiled any-issue regex, initialising it on first call.
fn any_issue_regex() -> &'static Regex {
    ANY_ISSUE_REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)(fixes|closes|resolves|references|relates\s+to)\s+(#(\d+)|GH-(\d+)|https://github\.com/([^/\s]+)/([^/\s]+)/issues/(\d+)|([a-zA-Z0-9_.-]+)/([a-zA-Z0-9_.-]+)#(\d+))",
        )
        .expect("ANY_ISSUE_REGEX is a valid regex")
    })
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;

/// A parsed issue reference extracted from a pull request body.
///
/// Carries enough information to fetch the issue from the appropriate repository,
/// which may differ from the repository the PR lives in.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::IssueReference;
///
/// let same = IssueReference::SameRepo { issue_number: 42 };
/// assert_eq!(same.issue_number(), 42);
///
/// let cross = IssueReference::CrossRepo {
///     owner: "acme".to_string(),
///     repo: "widgets".to_string(),
///     issue_number: 7,
/// };
/// assert_eq!(cross.issue_number(), 7);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueReference {
    /// Issue in the same repository as the PR.
    SameRepo {
        /// Issue number.
        issue_number: u64,
    },
    /// Issue in a different repository.
    CrossRepo {
        /// Repository owner.
        owner: String,
        /// Repository name.
        repo: String,
        /// Issue number.
        issue_number: u64,
    },
}

impl IssueReference {
    /// Returns the issue number regardless of reference kind.
    ///
    /// # Examples
    ///
    /// ```
    /// use merge_warden_core::checks::IssueReference;
    ///
    /// let r = IssueReference::SameRepo { issue_number: 99 };
    /// assert_eq!(r.issue_number(), 99);
    /// ```
    pub fn issue_number(&self) -> u64 {
        match self {
            Self::SameRepo { issue_number } | Self::CrossRepo { issue_number, .. } => *issue_number,
        }
    }
}

/// A structured diagnosis of why a PR title failed conventional-commit validation.
///
/// Contains the list of specific issues detected in the title and, when possible,
/// a best-effort corrected title string.
///
/// `issues` may contain multiple entries when several problems are observed
/// simultaneously (e.g. [`TitleIssue::LeadingWhitespace`] and
/// [`TitleIssue::UppercaseType`] on `" FEAT: add login"`).
///
/// `suggested_fix` is `None` when no actionable correction can be inferred,
/// for example when [`TitleIssue::NoTypePrefix`] or [`TitleIssue::EmptyDescription`]
/// is reported.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::{TitleDiagnosis, TitleIssue};
///
/// let diagnosis = TitleDiagnosis {
///     issues: vec![TitleIssue::UppercaseType { found: "FEAT".to_string() }],
///     suggested_fix: Some("feat: add login".to_string()),
/// };
/// assert_eq!(diagnosis.issues.len(), 1);
/// assert!(diagnosis.suggested_fix.is_some());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleDiagnosis {
    /// The specific issues detected in the PR title.
    ///
    /// May contain multiple entries when several problems are present simultaneously.
    pub issues: Vec<TitleIssue>,

    /// A best-effort corrected title string, or `None` when no fix can be inferred.
    pub suggested_fix: Option<String>,
}

/// The result of validating a PR title, combining the validation outcome with
/// an optional structured diagnosis.
///
/// This type is returned by [`check_pr_title`] and `MergeWarden::check_title`.
/// It replaces the plain [`crate::validation_result::ValidationResult`] for title
/// checks so that call sites can surface actionable feedback to PR authors.
///
/// `diagnosis` is:
/// - `Some` when the title is **invalid** and not bypassed — contains the specific issues
/// - `None` when the title is valid, or when validation was bypassed
///
/// The delegation methods [`is_valid`], [`was_bypassed`], and [`bypass_info`] forward
/// to the inner [`crate::validation_result::ValidationResult`] so that existing call
/// sites in `lib.rs` do not need to change.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::TitleValidationResult;
/// use merge_warden_core::validation_result::ValidationResult;
///
/// let result = TitleValidationResult {
///     validation: ValidationResult::valid(),
///     diagnosis: None,
/// };
/// assert!(result.is_valid());
/// assert!(!result.was_bypassed());
/// assert!(result.bypass_info().is_none());
/// ```
///
/// [`is_valid`]: TitleValidationResult::is_valid
/// [`was_bypassed`]: TitleValidationResult::was_bypassed
/// [`bypass_info`]: TitleValidationResult::bypass_info
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleValidationResult {
    /// The underlying validation outcome (valid, invalid, or bypassed).
    pub validation: ValidationResult,

    /// Structured diagnosis, present only when the title is invalid and not bypassed.
    pub diagnosis: Option<TitleDiagnosis>,
}

impl TitleValidationResult {
    /// Returns `true` if validation passed (either valid content or bypassed).
    ///
    /// Delegates to [`ValidationResult::is_valid`][crate::validation_result::ValidationResult::is_valid].
    ///
    /// # Examples
    ///
    /// ```
    /// use merge_warden_core::checks::TitleValidationResult;
    /// use merge_warden_core::validation_result::ValidationResult;
    ///
    /// let result = TitleValidationResult { validation: ValidationResult::valid(), diagnosis: None };
    /// assert!(result.is_valid());
    /// ```
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.validation.is_valid()
    }

    /// Returns `true` if validation passed due to a bypass rule.
    ///
    /// Delegates to [`ValidationResult::was_bypassed`][crate::validation_result::ValidationResult::was_bypassed].
    ///
    /// # Examples
    ///
    /// ```
    /// use merge_warden_core::checks::TitleValidationResult;
    /// use merge_warden_core::validation_result::{BypassInfo, BypassRuleType, ValidationResult};
    ///
    /// let bypass_info = BypassInfo {
    ///     rule_type: BypassRuleType::TitleConvention,
    ///     user: "release-bot".to_string(),
    /// };
    /// let result = TitleValidationResult {
    ///     validation: ValidationResult::bypassed(bypass_info),
    ///     diagnosis: None,
    /// };
    /// assert!(result.was_bypassed());
    /// ```
    #[must_use]
    pub fn was_bypassed(&self) -> bool {
        self.validation.was_bypassed()
    }

    /// Returns the bypass information if a bypass was used, or `None` otherwise.
    ///
    /// Delegates to [`ValidationResult::bypass_info`][crate::validation_result::ValidationResult::bypass_info].
    ///
    /// # Examples
    ///
    /// ```
    /// use merge_warden_core::checks::TitleValidationResult;
    /// use merge_warden_core::validation_result::{BypassInfo, BypassRuleType, ValidationResult};
    ///
    /// let bypass_info = BypassInfo {
    ///     rule_type: BypassRuleType::TitleConvention,
    ///     user: "release-bot".to_string(),
    /// };
    /// let result = TitleValidationResult {
    ///     validation: ValidationResult::bypassed(bypass_info.clone()),
    ///     diagnosis: None,
    /// };
    /// assert_eq!(result.bypass_info(), Some(&bypass_info));
    /// ```
    #[must_use]
    pub fn bypass_info(&self) -> Option<&BypassInfo> {
        self.validation.bypass_info()
    }
}

/// A specific issue found in a PR title that explains why the title does not conform
/// to the Conventional Commits format.
///
/// Each variant carries the data needed to produce a specific human-readable message
/// and, in many cases, a suggested corrected title.
///
/// Several variants can apply simultaneously; for example a title of `" FEAT: add login"`
/// produces both [`LeadingWhitespace`][TitleIssue::LeadingWhitespace] and
/// [`UppercaseType`][TitleIssue::UppercaseType].
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::TitleIssue;
///
/// let issue = TitleIssue::UppercaseType { found: "FEAT".to_string() };
/// assert!(matches!(issue, TitleIssue::UppercaseType { .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TitleIssue {
    /// The description portion of the title is absent or whitespace-only.
    ///
    /// Triggered when the title contains a valid type and colon (e.g. `"feat: "`)
    /// but no non-whitespace description follows.  No `suggested_fix` is produced
    /// because the user must supply meaningful content.
    ///
    /// # Examples
    ///
    /// - `"feat: "` — colon with trailing space only
    /// - `"feat:  "` — colon with multiple trailing spaces
    EmptyDescription,

    /// The scope is empty.
    ///
    /// Triggered when parentheses are present but contain no scope name, e.g. `feat():`.
    /// The `suggested_fix` removes the empty parentheses entirely.
    ///
    /// # Examples
    ///
    /// - `"feat(): add login"` — parentheses with no scope name
    EmptyScope,

    /// The scope contains characters outside `[a-z0-9_-]`.
    ///
    /// The `suggested_fix` lowercases the scope and replaces spaces with `-`.
    ///
    /// # Examples
    ///
    /// - `"feat(Auth): add login"` — uppercase letters in scope
    /// - `"feat(user service): x"` — space inside scope
    InvalidScope {
        /// The raw scope string as extracted from the title (without surrounding parentheses).
        scope: String,
    },

    /// The title begins with one or more whitespace characters.
    ///
    /// Detection trims the title before applying all subsequent checks, so this
    /// variant may appear alongside others such as [`UppercaseType`][TitleIssue::UppercaseType].
    ///
    /// # Examples
    ///
    /// - `" feat: add login"` — one leading space
    LeadingWhitespace,

    /// A recognised type is present but is not followed by `:`.
    ///
    /// The `suggested_fix` inserts `:` after the type token.
    ///
    /// # Examples
    ///
    /// - `"feat add login"` — type without colon separator
    MissingColon,

    /// The `:` separator is present but the character immediately after it is not a space.
    ///
    /// The `suggested_fix` inserts the missing space.
    ///
    /// # Examples
    ///
    /// - `"feat:add login"` — no space after colon
    MissingSpaceAfterColon,

    /// No recognisable type prefix was found at the start of the title.
    ///
    /// This is the fallback variant emitted when none of the other patterns match.
    /// No `suggested_fix` is produced.
    ///
    /// # Examples
    ///
    /// - `"Add login functionality"` — plain sentence, no type prefix
    /// - `""` — empty title
    /// - `"   "` — whitespace-only title
    NoTypePrefix,

    /// The type token does not appear in the approved list and did not match a known synonym.
    ///
    /// `nearest_valid` is `Some` when the token is a known typo or synonym (e.g.
    /// `"feature"` → `"feat"`), and `None` when the token is completely unrecognised.
    /// When `nearest_valid` is `Some`, the `suggested_fix` replaces the token; otherwise
    /// `suggested_fix` is `None`.
    ///
    /// # Examples
    ///
    /// - `"feature: add login"` → `found: "feature"`, `nearest_valid: Some("feat")`
    /// - `"xyz: add login"` → `found: "xyz"`, `nearest_valid: None`
    UnrecognizedType {
        /// The unrecognised type token as extracted from the title.
        found: String,
        /// The nearest valid type from the approved list, if a known synonym mapping exists.
        nearest_valid: Option<String>,
    },

    /// The type token is a correctly-spelled conventional commit type but is not lowercase.
    ///
    /// The `suggested_fix` lowercases the type token.
    ///
    /// # Examples
    ///
    /// - `"FEAT: add login"` → `found: "FEAT"`
    /// - `"Fix: bug"` → `found: "Fix"`
    UppercaseType {
        /// The type token as it appears in the title (wrong case).
        found: String,
    },

    /// There is whitespace between the type/scope token and the `:` separator.
    ///
    /// The `suggested_fix` removes the extra whitespace.
    ///
    /// # Examples
    ///
    /// - `"feat : add login"` — space before colon
    /// - `"feat(auth) : add login"` — space before colon with scope present
    WhitespaceBeforeColon {
        /// The prefix (type + optional scope) including the trailing whitespace, as extracted.
        found: String,
    },
}

impl fmt::Display for TitleIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LeadingWhitespace => write!(
                f,
                "The title starts with whitespace \u{2014} please remove the leading spaces."
            ),
            Self::WhitespaceBeforeColon { found } => write!(
                f,
                "There is whitespace before the `:` separator (found `{found}`) \u{2014} remove the extra space."
            ),
            Self::UppercaseType { found } => write!(
                f,
                "The type `{found}` must be lowercase (e.g. use `{}` instead).",
                found.to_lowercase()
            ),
            Self::UnrecognizedType {
                found,
                nearest_valid: Some(nv),
            } => write!(
                f,
                "The type `{found}` is not a recognized conventional commit type \u{2014} did you mean `{nv}`?"
            ),
            Self::UnrecognizedType {
                found,
                nearest_valid: None,
            } => write!(
                f,
                "The type `{found}` is not a recognized conventional commit type."
            ),
            Self::MissingColon => write!(
                f,
                "A `:` separator is required between the type/scope and the description (e.g. `feat: ...`)."
            ),
            Self::MissingSpaceAfterColon => write!(
                f,
                "A space is required after the `:` separator (e.g. `feat: description`)."
            ),
            Self::EmptyDescription => write!(
                f,
                "The description after `:` is missing or blank \u{2014} please add a short summary."
            ),
            Self::EmptyScope => write!(
                f,
                "The scope is empty \u{2014} either add a scope name (e.g. `feat(auth): ...`) or remove the parentheses completely (e.g. `feat: ...`)."
            ),
            Self::InvalidScope { scope } => write!(
                f,
                "The scope `{scope}` contains invalid characters; scopes must only use lowercase letters, digits, `_`, and `-`."
            ),
            Self::NoTypePrefix => write!(
                f,
                "No conventional commit type prefix was found at the start of the title."
            ),
        }
    }
}

/// Common typo / synonym mappings from a known-wrong type word to the correct one.
///
/// Used by [`diagnose_pr_title`] to populate [`TitleIssue::UnrecognizedType::nearest_valid`]
/// and to build `suggested_fix` strings.
const TYPE_TYPO_MAP: &[(&str, &str)] = &[
    ("bug", "fix"),
    ("bugfix", "fix"),
    ("dep", "chore"),
    ("dependencies", "chore"),
    ("enhancement", "feat"),
    ("feature", "feat"),
    ("hotfix", "fix"),
];

/// Constructs a best-effort corrected title from the working (trimmed) title and the
/// list of issues that were diagnosed.
///
/// Returns `None` when the problems are unresolvable (e.g. `NoTypePrefix`,
/// `EmptyDescription`).
fn build_suggested_fix(working: &str, issues: &[TitleIssue]) -> Option<String> {
    // Unresolvable issues: no fix possible.
    // UnrecognizedType without a nearest_valid is also unresolvable — we don't know
    // what type the author intended, so we cannot suggest a corrected title.
    let unresolvable = issues.iter().any(|i| {
        matches!(
            i,
            TitleIssue::NoTypePrefix
                | TitleIssue::EmptyDescription
                | TitleIssue::UnrecognizedType {
                    nearest_valid: None,
                    ..
                }
        )
    });
    if unresolvable {
        return None;
    }

    let mut result = working.to_string();

    // Apply corrections in reverse order of their lexical position so that
    // index-based mutations don't invalidate later positions.

    // Fix UppercaseType or UnrecognizedType — replace the type token at the start.
    let token_end = result.find(['(', '!', ':', ' ']).unwrap_or(result.len());
    let replacement_token: Option<String> = issues.iter().find_map(|i| match i {
        TitleIssue::UppercaseType { found } => Some(found.to_lowercase()),
        TitleIssue::UnrecognizedType { nearest_valid, .. } => nearest_valid.clone(),
        _ => None,
    });
    if let Some(ref rep) = replacement_token {
        result = format!("{}{}", rep, &result[token_end..]);
    }

    // Fix WhitespaceBeforeColon — remove whitespace directly before the colon.
    if issues
        .iter()
        .any(|i| matches!(i, TitleIssue::WhitespaceBeforeColon { .. }))
    {
        // After possibly replacing the type token, find and strip whitespace before `:`.
        if let Some(colon_pos) = result.find(':') {
            let trimmed_prefix = result[..colon_pos].trim_end().to_string();
            let after_colon = result[colon_pos..].to_string();
            result = format!("{trimmed_prefix}{after_colon}");
        }
    }

    // Fix EmptyScope — remove the empty parentheses `()`.
    if issues.iter().any(|i| matches!(i, TitleIssue::EmptyScope)) {
        result = result.replacen("()", "", 1);
    }

    // Fix InvalidScope — lowercase the scope and replace spaces with `-`.
    if let Some(TitleIssue::InvalidScope { scope }) = issues
        .iter()
        .find(|i| matches!(i, TitleIssue::InvalidScope { .. }))
    {
        let fixed_scope = scope.to_lowercase().replace(' ', "-");
        // Replace only the first occurrence of `(<scope>)` in the result.
        let needle = format!("({scope})");
        let replacement = format!("({fixed_scope})");
        result = result.replacen(&needle, &replacement, 1);
    }

    // Fix MissingColon — insert `:` after the type token (and optional scope/!).
    if issues.iter().any(|i| matches!(i, TitleIssue::MissingColon)) {
        // Find the end of the type+scope+! prefix.
        let prefix_end = result.find(' ').unwrap_or(result.len());
        result = format!("{}:{}", &result[..prefix_end], &result[prefix_end..]);
    }

    // Fix MissingSpaceAfterColon — insert a space after the colon.
    if issues
        .iter()
        .any(|i| matches!(i, TitleIssue::MissingSpaceAfterColon))
    {
        if let Some(colon_pos) = result.find(':') {
            let after = &result[colon_pos + 1..];
            if !after.starts_with(' ') {
                result = format!("{}: {}", &result[..colon_pos], after);
            }
        }
    }

    Some(result)
}

/// Checks for missing-colon, missing-space-after-colon, and empty-description issues.
///
/// `MissingColon` is reported whenever there is no `:` in the title, regardless of any other
/// type issues already recorded (e.g. `UppercaseType` or `UnrecognizedType`). This allows the
/// caller to receive a complete picture of all problems at once.
///
/// Appends the relevant [`TitleIssue`] variant(s) found in the working title.
fn check_colon_issues(working: &str, colon_pos: Option<usize>, issues: &mut Vec<TitleIssue>) {
    if colon_pos.is_none() {
        // ── Step 5: Missing colon ─────────────────────────────────────────────
        issues.push(TitleIssue::MissingColon);
    } else if let Some(colon) = colon_pos {
        let after_colon = &working[colon + 1..];
        if !after_colon.is_empty() && !after_colon.starts_with(' ') {
            // ── Step 6: Missing space after colon ─────────────────────────────
            issues.push(TitleIssue::MissingSpaceAfterColon);
        } else if after_colon.trim().is_empty() {
            // ── Step 7: Empty description ──────────────────────────────────────
            issues.push(TitleIssue::EmptyDescription);
        }
    }
}

/// Checks for an empty or invalid scope in the working title.
///
/// Appends [`TitleIssue::EmptyScope`] when the parentheses contain no scope name, or
/// [`TitleIssue::InvalidScope`] when the scope contains characters outside `[a-z0-9_-]`.
fn check_scope(working: &str, issues: &mut Vec<TitleIssue>) {
    if let Some(scope_start) = working.find('(') {
        let scope_end = working[scope_start..].find(')').map(|i| scope_start + i);
        if let Some(end) = scope_end {
            let scope_content = &working[scope_start + 1..end];
            if scope_content.is_empty() {
                // Empty parentheses: e.g. `feat(): add login`
                issues.push(TitleIssue::EmptyScope);
            } else {
                let scope_invalid = scope_content
                    .chars()
                    .any(|c| !matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'));
                if scope_invalid {
                    issues.push(TitleIssue::InvalidScope {
                        scope: scope_content.to_string(),
                    });
                }
            }
        }
    }
}

/// Analyses a PR title that is known to be invalid and returns a structured diagnosis
/// describing every detected problem and, where possible, a suggested corrected title.
///
/// This is a pure function with no I/O or mutable state.  It is called by
/// [`check_pr_title`] on the failure path.
///
/// Multiple [`TitleIssue`] entries may be returned simultaneously when the title
/// exhibits several problems at once (e.g. leading whitespace **and** an uppercase type).
/// Detection continues after each non-fatal check so that the caller receives a
/// complete picture.
///
/// # Arguments
///
/// * `title` - The raw PR title string, exactly as received from the provider.
///
/// # Returns
///
/// A [`TitleDiagnosis`] containing the list of issues found and, when possible,
/// a best-effort corrected title string.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::{diagnose_pr_title, TitleIssue};
///
/// let diagnosis = diagnose_pr_title(" FEAT: add login");
/// assert!(diagnosis.issues.contains(&TitleIssue::LeadingWhitespace));
/// assert!(diagnosis.issues.contains(&TitleIssue::UppercaseType { found: "FEAT".to_string() }));
/// assert_eq!(diagnosis.suggested_fix.as_deref(), Some("feat: add login"));
/// ```
#[must_use]
pub fn diagnose_pr_title(title: &str) -> TitleDiagnosis {
    let mut issues: Vec<TitleIssue> = Vec::new();

    // ── Step 1: Leading whitespace ────────────────────────────────────────────
    let leading_ws = title.starts_with(|c: char| c.is_whitespace());
    if leading_ws {
        issues.push(TitleIssue::LeadingWhitespace);
    }
    // All subsequent work is performed on the trimmed title.
    let working = title.trim();

    // If the working string is empty after trimming, there is no prefix at all.
    if working.is_empty() {
        issues.push(TitleIssue::NoTypePrefix);
        return TitleDiagnosis {
            issues,
            suggested_fix: None,
        };
    }

    // ── Extract the candidate type token (chars before `(`, `!`, `:`, or space) ──
    let token_end = working.find(['(', '!', ':', ' ']).unwrap_or(working.len());
    let raw_token = &working[..token_end];

    // ── Step 2: Whitespace before colon ──────────────────────────────────────
    // Look for whitespace immediately before the first `:` in the prefix region
    // (the part before the description, i.e. up to and including the colon).
    let colon_pos = working.find(':');
    if let Some(pos) = colon_pos {
        if pos > 0 {
            let char_before = working[..pos]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
            if char_before {
                let prefix_with_space = &working[..pos];
                issues.push(TitleIssue::WhitespaceBeforeColon {
                    found: prefix_with_space.to_string(),
                });
            }
        }
    }

    // ── Step 3 & 4: UnrecognizedType / UppercaseType ─────────────────────────
    let token_lower = raw_token.to_lowercase();
    let is_valid_exact = VALID_PR_TYPES.contains(&raw_token);
    let is_valid_lower = VALID_PR_TYPES.contains(&token_lower.as_str());

    if !raw_token.is_empty() && !is_valid_exact {
        if is_valid_lower {
            // ── Step 4: Uppercase type ────────────────────────────────────────
            issues.push(TitleIssue::UppercaseType {
                found: raw_token.to_string(),
            });
        } else {
            // ── Step 3: Unrecognised type ─────────────────────────────────────
            // Only diagnose as UnrecognizedType when there is a colon (indicating a
            // conventional-commit attempt) or the token is a known synonym/typo.
            // Otherwise the title is plain prose and will fall through to NoTypePrefix.
            let nearest_valid = TYPE_TYPO_MAP
                .iter()
                .find(|(typo, _)| *typo == token_lower.as_str())
                .map(|(_, correct)| (*correct).to_string());
            if colon_pos.is_some() || nearest_valid.is_some() {
                issues.push(TitleIssue::UnrecognizedType {
                    found: raw_token.to_string(),
                    nearest_valid,
                });
            }
        }
    }

    // ── Steps 5–8 only make sense when we have a potentially-valid type token ──
    // (i.e. the token is valid lowercase, or we are past the UppercaseType branch)
    let effective_token = if is_valid_lower || is_valid_exact {
        Some(token_lower.as_str().to_string())
    } else {
        // Unrecognised type — look it up in the typo map to get a correctable form.
        TYPE_TYPO_MAP
            .iter()
            .find(|(typo, _)| *typo == token_lower.as_str())
            .map(|(_, correct)| (*correct).to_string())
    };

    if let Some(ref _eff_token) = effective_token {
        check_scope(working, &mut issues);
        check_colon_issues(working, colon_pos, &mut issues);
    }

    // ── Step 9: NoTypePrefix fallback ────────────────────────────────────────
    // Only push NoTypePrefix when we genuinely could not identify any recognisable
    // conventional-commit structure.  Guarding on `effective_token.is_none()` prevents
    // valid titles (where `effective_token` is `Some`) from being misidentified as
    // having no prefix just because they raised no issues.
    if (issues.is_empty() && effective_token.is_none())
        || (issues.len() == 1
            && issues[0] == TitleIssue::LeadingWhitespace
            && effective_token.is_none())
    {
        issues.push(TitleIssue::NoTypePrefix);
        return TitleDiagnosis {
            issues,
            suggested_fix: None,
        };
    }

    // ── Build suggested_fix ───────────────────────────────────────────────────
    // If no issues were found, the title is valid and no fix is needed.
    if issues.is_empty() {
        return TitleDiagnosis {
            issues,
            suggested_fix: None,
        };
    }
    let suggested_fix = build_suggested_fix(working, &issues);

    TitleDiagnosis {
        issues,
        suggested_fix,
    }
}

/// Validates that the PR title follows the Conventional Commits format with bypass support.
///
/// This function checks if the PR title follows the Conventional Commits format.
/// If bypass rules are provided and the PR author is allowed to bypass title validation,
/// the function will return a successful result with bypass information.
///
/// # Arguments
///
/// * `pr` - The pull request to validate
/// * `bypass_rule` - The bypass rule for title validation
/// * `current_configuration` - The current validation configuration
///
/// # Returns
///
/// A [`TitleValidationResult`] whose `diagnosis` field is:
/// - `None` when the title is valid or validation was bypassed
/// - `Some` when the title is invalid, containing structured feedback and an optional
///   suggested-fix string
///
/// # Examples
///
/// ```
/// use merge_warden_developer_platforms::models::{PullRequest, User};
/// use merge_warden_core::checks::check_pr_title;
/// use merge_warden_core::config::{BypassRule, CurrentPullRequestValidationConfiguration};
///
/// // Regular validation — valid title
/// let pr = PullRequest {
///     number: 123,
///     title: "feat(auth): add GitHub login".to_string(),
///     draft: false,
///     body: Some("This PR adds GitHub login functionality.".to_string()),
///     author: None,
///     milestone_number: None,
///     head_sha: String::new(),
/// };
///
/// let bypass_rule = BypassRule::default();
/// let config = CurrentPullRequestValidationConfiguration::default();
/// let result = check_pr_title(&pr, &bypass_rule, &config);
/// assert!(result.is_valid());
/// assert!(!result.was_bypassed());
/// assert!(result.diagnosis.is_none());
///
/// // Bypass validation for authorized user with invalid title
/// let pr_with_bad_title = PullRequest {
///     number: 124,
///     title: "fix urgent bug".to_string(),
///     draft: false,
///     body: Some("Emergency fix".to_string()),
///     author: Some(User {
///         id: 123,
///         login: "emergency-bot".to_string(),
///     }),
///     milestone_number: None,
///     head_sha: String::new(),
/// };
///
/// let bypass_rule = BypassRule::new(true, vec!["emergency-bot".to_string()]);
/// let result = check_pr_title(&pr_with_bad_title, &bypass_rule, &config);
/// assert!(result.is_valid());
/// assert!(result.was_bypassed());
/// assert!(result.diagnosis.is_none());
/// ```
#[must_use]
pub fn check_pr_title(
    pr: &PullRequest,
    bypass_rule: &BypassRule,
    current_configuration: &CurrentPullRequestValidationConfiguration,
) -> TitleValidationResult {
    let user = pr.author.as_ref();

    // Check if user can bypass title validation
    if bypass_rule.can_bypass_validation(user) {
        let bypass_info = BypassInfo {
            rule_type: BypassRuleType::TitleConvention,
            user: user.unwrap().login.clone(), // Safe unwrap since can_bypass_validation checks user existence
        };

        return TitleValidationResult {
            validation: ValidationResult::bypassed(bypass_info),
            diagnosis: None,
        };
    }

    // Otherwise, perform normal validation.
    // The configured title_pattern is validated and compiled through the
    // process-wide CompiledPatternCache (ADR-006) rather than a raw
    // `Regex::new` call: this bounds compile cost/length up front and avoids
    // recompiling the same pattern string on every pull-request evaluation.
    let regex = match crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(&current_configuration.title_pattern)
    {
        Ok(r) => r,
        Err(e) => {
            // A broken pattern is a configuration problem, not a title
            // content problem: fail closed with `config_error` and do NOT
            // run `diagnose_pr_title`, since the title was never actually
            // evaluated against anything.
            //
            // Store ONLY the underlying `PatternValidationError` detail here
            // (via its `Display` impl) — the maintainer-facing framing
            // ("The configured `{field}`... is invalid and could not be
            // evaluated: ...") is applied exactly once, by
            // `config_error_comment_body` in `lib.rs`. Duplicating that
            // framing here would double-wrap the rendered PR comment.
            return TitleValidationResult {
                validation: ValidationResult::config_error(e.to_string()),
                diagnosis: None,
            };
        }
    };

    if regex.is_match(&pr.title) {
        TitleValidationResult {
            validation: ValidationResult::valid(),
            diagnosis: None,
        }
    } else {
        let diagnosis = diagnose_pr_title(&pr.title);
        TitleValidationResult {
            validation: ValidationResult::invalid(),
            diagnosis: Some(diagnosis),
        }
    }
}

/// The reason a `verify_exists = true` work-item check failed, once at least
/// one reference was extracted from the PR body and submitted for
/// resolution against the configured issue tracker.
///
/// This is a five-way distinction. ADR-007 point 8 requires the first four
/// variants ([`Closed`][Self::Closed], [`NotFound`][Self::NotFound],
/// [`TrackerUnreachable`][Self::TrackerUnreachable],
/// [`AuthenticationFailed`][Self::AuthenticationFailed]) to "remain a
/// required, user-visible distinction in every implementation and every
/// test suite." [`ConfigurationInvalid`][Self::ConfigurationInvalid] is a
/// Task-10 addition on top of that mandated set: it separates "the
/// tracker/profile *configuration itself* was rejected before any network
/// attempt" (unknown profile, profile/tracker kind mismatch, invalid
/// project-scoping identifier, or a non-GitHub tracker left at the
/// GitHub-shaped default pattern — see
/// [`crate::config::validate_tracker_configuration`]) from
/// [`AuthenticationFailed`][Self::AuthenticationFailed], which the task's own
/// binding design note reserves for a credential the tracker itself
/// rejected (or a resolvable-but-unavailable GitHub default). Flagged for
/// Security Reviewer: this fifth case is an interpretive addition, not a
/// literal requirement of ADR-007 point 8's four-way list.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::WorkItemOutcome;
///
/// let outcome = WorkItemOutcome::TrackerUnreachable("connection timed out".to_string());
/// assert!(matches!(outcome, WorkItemOutcome::TrackerUnreachable(_)));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkItemOutcome {
    /// At least one resolved reference exists but none is open — the
    /// first-encountered reference (in extraction order) resolved to
    /// `WorkItemResolution::Found { state: WorkItemState::Closed }`.
    Closed,

    /// No resolved reference matched a real work item — the
    /// first-encountered reference resolved to `WorkItemResolution::NotFound`
    /// (does not exist, inaccessible, or beyond the per-event cap).
    NotFound,

    /// The configured tracker could not be reached at all while resolving
    /// the first-encountered reference whose resolution failed this way —
    /// `IssueTrackerError::RequestFailed`'s message, verbatim.
    TrackerUnreachable(String),

    /// The configured tracker rejected the credential presented
    /// (`IssueTrackerError::AuthenticationFailed`), or `resolve_tracker_provider`
    /// itself could not produce a provider for a resolvable identity (its own
    /// `IssueTrackerError::InvalidConfiguration`, e.g. a `GitHub`-kind tracker
    /// selected with no GitHub default provider injected) — the underlying
    /// message, verbatim.
    AuthenticationFailed(String),

    /// The tracker/profile *configuration itself* was rejected by
    /// [`crate::config::validate_tracker_configuration`] before any
    /// resolution attempt was made. Never reflects a tracker response — see
    /// this enum's own doc comment for why this is distinct from
    /// [`AuthenticationFailed`][Self::AuthenticationFailed].
    ConfigurationInvalid(String),
}

/// The result of validating a PR's work-item reference(s), combining the
/// underlying pass/fail/bypass/config-error outcome with, when relevant, a
/// structured [`WorkItemOutcome`] diagnosing *why* a `verify_exists = true`
/// resolution attempt failed.
///
/// Mirrors [`TitleValidationResult`]'s shape exactly — see that type's own
/// doc comment for the precedent this type follows. `outcome` is:
///
/// - `None` when the check passed (valid content or bypassed), when the
///   configured `work_item_reference_pattern` itself failed to compile
///   (`validation.config_error`), when no reference-shaped text was found in
///   the PR body at all (the pre-existing "missing reference" path, left
///   byte-for-byte unchanged), or whenever `verify_exists` is `false` (the
///   default — syntactic-only behaviour, identical to pre-Task-10 behaviour).
/// - `Some(_)` only when `verify_exists = true`, at least one reference was
///   extracted from the PR body, and resolution did not produce an aggregate
///   pass. See [`check_work_item_reference`]'s own doc comment for the
///   extraction and aggregation rules.
///
/// The delegation methods [`is_valid`], [`was_bypassed`], and [`bypass_info`]
/// forward to the inner [`crate::validation_result::ValidationResult`] so
/// that existing call sites do not need invasive changes.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::{WorkItemOutcome, WorkItemValidationResult};
/// use merge_warden_core::validation_result::ValidationResult;
///
/// let result = WorkItemValidationResult {
///     validation: ValidationResult::invalid(),
///     outcome: Some(WorkItemOutcome::NotFound),
/// };
/// assert!(!result.is_valid());
/// assert!(!result.was_bypassed());
/// assert_eq!(result.outcome, Some(WorkItemOutcome::NotFound));
/// ```
///
/// [`is_valid`]: WorkItemValidationResult::is_valid
/// [`was_bypassed`]: WorkItemValidationResult::was_bypassed
/// [`bypass_info`]: WorkItemValidationResult::bypass_info
#[derive(Debug, Clone, PartialEq)]
pub struct WorkItemValidationResult {
    /// The underlying validation outcome (valid, invalid, bypassed, or config_error).
    pub validation: ValidationResult,

    /// Structured diagnosis, present only per the rules documented above.
    pub outcome: Option<WorkItemOutcome>,
}

impl WorkItemValidationResult {
    /// Returns `true` if validation passed (either valid content or bypassed).
    ///
    /// Delegates to [`ValidationResult::is_valid`][crate::validation_result::ValidationResult::is_valid].
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.validation.is_valid()
    }

    /// Returns `true` if validation passed due to a bypass rule.
    ///
    /// Delegates to [`ValidationResult::was_bypassed`][crate::validation_result::ValidationResult::was_bypassed].
    #[must_use]
    pub fn was_bypassed(&self) -> bool {
        self.validation.was_bypassed()
    }

    /// Returns the bypass information if a bypass was used, or `None` otherwise.
    ///
    /// Delegates to [`ValidationResult::bypass_info`][crate::validation_result::ValidationResult::bypass_info].
    #[must_use]
    pub fn bypass_info(&self) -> Option<&BypassInfo> {
        self.validation.bypass_info()
    }
}

/// Extracts every distinct, non-overlapping work-item reference from `body`,
/// in order of first appearance, deduplicating identical keys.
///
/// # Key derivation (Task 10 design decision)
///
/// `regex`'s own capture group 2 is used as the key when present —
/// [`crate::config::WORK_ITEM_REGEX`]'s own group 2 isolates the
/// reference-identifier token (e.g. `"#123"`, `"GH-456"`, a full URL, or
/// `"owner/repo#789"`) from its keyword-prefix group 1 (`"fixes"`,
/// `"closes"`, ...). A custom operator-configured pattern with no capture
/// groups at all falls back to the whole match (group 0).
///
/// Task 11.2: every matched reference's text is additionally run through
/// [`parse_cross_project_shape`], which classifies an `owner/repo#N` or full
/// GitHub issue URL shape and splits it into a [`CrossProjectHint`] plus the
/// bare issue-number key — populating [`WorkItemReference::cross_project`]
/// instead of always leaving it `None`.
///
/// Task 12 bug-fix: [`parse_cross_project_shape`] also strips a bare
/// `#`/case-insensitive `GH-` prefix down to the bare numeral for the
/// plain `#N`/`GH-N` shapes (no `cross_project` hint for these — they carry
/// no project-scoping information at all). [`WorkItemReference::key`] is
/// therefore always a bare numeral for every `WORK_ITEM_REGEX`-matched
/// shape; only a custom operator-configured pattern whose own capture is
/// shaped differently (e.g. Jira's `"PROJ-789"`) is used as-is, unmodified.
/// This matches [`WorkItemReference::key`]'s own documented contract and
/// [`merge_warden_issue_trackers::github::GitHubAdapter::resolve`]'s
/// bare-`u64`-parsing expectation, which has no prefix-stripping of its own.
///
/// Deduplication happens on the **raw matched text** (group 2, or group 0
/// for a group-less custom pattern) — never on the derived bare key. Two
/// distinct matches can coincidentally share a bare key (`"#42"` and
/// `"owner/repo#42"` both derive bare key `"42"`) while remaining genuinely
/// different references; deduping post-derivation would incorrectly
/// collapse them.
fn extract_work_item_references(regex: &Regex, body: &str) -> Vec<WorkItemReference> {
    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for caps in regex.captures_iter(body) {
        let matched_text = caps
            .get(2)
            .or_else(|| caps.get(0))
            .map(|m| m.as_str())
            .unwrap_or_default();
        if seen.insert(matched_text.to_string()) {
            let (cross_project, bare_key) = parse_cross_project_shape(matched_text);
            refs.push(WorkItemReference {
                key: bare_key.to_string(),
                cross_project,
            });
        }
    }
    refs
}

/// Checks if the PR body contains a reference to a work item or GitHub issue,
/// with support for bypass rules and, when `verify_exists` is enabled,
/// live verification against a configured issue tracker (ADR-007).
///
/// This function first checks if the PR author can bypass work item validation
/// according to the configured bypass rules. If bypass is allowed, the function
/// returns a successful result with bypass information. Otherwise, it performs
/// the standard work item reference validation.
///
/// # `verify_exists = false` (the default)
///
/// Absolute no-op path, byte-for-byte unchanged from pre-Task-10 behaviour: a
/// reference-shaped match (`regex.is_match(body)`) is sufficient. This branch
/// NEVER constructs a tracker provider, NEVER touches
/// [`crate::tracker_provider::resolve_tracker_provider`] or the per-event
/// resolution cache, and never even inspects `current_configuration.tracker`.
///
/// # `verify_exists = true`
///
/// 1. [`crate::config::validate_tracker_configuration`] runs first, before any
///    resolution attempt — an unknown profile, a profile/tracker kind
///    mismatch, an invalid project-scoping identifier, or a non-GitHub
///    tracker left at the GitHub-shaped default pattern short-circuits with
///    [`WorkItemOutcome::ConfigurationInvalid`] and never reaches a
///    partially-resolved tracker call.
/// 2. Every distinct work-item reference is extracted from `pr.body` via
///    [`extract_work_item_references`]. An empty extraction (no
///    reference-shaped text at all) falls back to the pre-existing
///    "missing reference" outcome (`outcome: None`) — `verify_exists` never
///    changes the message for a PR body with no candidate reference text.
/// 3. Extracted references are capped at
///    [`crate::config::MAX_WORK_ITEM_REFERENCES_PER_EVENT`] via
///    [`crate::tracker_provider::cap_work_item_references`]; references
///    beyond the cap are treated as `WorkItemResolution::NotFound` without
///    ever being sent to the tracker.
/// 4. **Aggregation rule**: the check passes when **at least one** resolved
///    reference is `WorkItemResolution::Found { state: WorkItemState::Open }`.
///    Otherwise it fails, and the reported [`WorkItemOutcome`] reflects the
///    **first** non-`Open` outcome encountered, in extraction order — not
///    the "worst" or "best" outcome among several. This mirrors the
///    pre-Task-10 single-reference semantics (`regex.is_match` — any one
///    match passes) extended naturally to the multi-reference case.
///
/// # Arguments
///
/// * `pr` - The pull request to check
/// * `bypass_rules` - The bypass rules configuration
/// * `current_configuration` - The resolved validation configuration for this PR
/// * `repo_owner` - Owner of the repository the PR lives in. Used only to
///   derive the tracker-resolution-cache identity for a bare
///   `TrackerConfig::GitHub` selection (which carries no owner/repo of its
///   own — it implicitly means "this PR's own repository").
/// * `repo_name` - Name of the repository the PR lives in. See `repo_owner`.
/// * `github_tracker_provider` - The caller-supplied GitHub-default
///   [`IssueTrackerProvider`], if one was injected via
///   [`crate::MergeWarden::with_github_tracker_provider`]. Only consulted
///   when `verify_exists = true` and the resolved tracker kind is `GitHub`.
///
/// # Returns
///
/// A [`WorkItemValidationResult`] indicating whether a work item reference
/// was found (and, when `verify_exists = true`, resolved to an open work
/// item), or if the validation was bypassed.
///
/// # Examples
///
/// ```
/// use merge_warden_developer_platforms::models::{PullRequest, User};
/// use merge_warden_core::checks::check_work_item_reference;
/// use merge_warden_core::config::{BypassRule, CurrentPullRequestValidationConfiguration};
///
/// # async fn example() {
/// // PR author who can bypass validation
/// let bypass_user = User {
///     id: 123,
///     login: "bypass-user".to_string(),
/// };
///
/// let pr_with_bypass = PullRequest {
///     number: 123,
///     title: "feat: emergency fix".to_string(),
///     draft: false,
///     body: Some("Emergency fix without work item".to_string()),
///     author: Some(bypass_user),
///     milestone_number: None,
///     head_sha: String::new(),
/// };
///
/// let bypass_rule = BypassRule::new(true, vec!["bypass-user".to_string()]);
/// let config = CurrentPullRequestValidationConfiguration::default();
///
/// let result = check_work_item_reference(
///     &pr_with_bypass,
///     &bypass_rule,
///     &config,
///     "owner",
///     "repo",
///     None,
/// )
/// .await;
/// assert!(result.is_valid()); // Bypassed, so returns true
/// assert!(result.was_bypassed()); // Indicates bypass was used
/// # }
/// # tokio::runtime::Runtime::new().unwrap().block_on(example());
/// ```
pub async fn check_work_item_reference(
    pr: &PullRequest,
    bypass_rules: &BypassRule,
    current_configuration: &CurrentPullRequestValidationConfiguration,
    repo_owner: &str,
    repo_name: &str,
    github_tracker_provider: Option<&dyn IssueTrackerProvider>,
) -> WorkItemValidationResult {
    // Check if the user can bypass work item validation
    let user = pr.author.as_ref();
    if bypass_rules.can_bypass_validation(user) {
        let bypass_info = BypassInfo {
            rule_type: BypassRuleType::WorkItemReference,
            user: user.unwrap().login.clone(), // Safe unwrap since can_bypass_validation checks user existence
        };

        return WorkItemValidationResult {
            validation: ValidationResult::bypassed(bypass_info),
            outcome: None,
        };
    }

    // Validate/compile the configured pattern through the process-wide
    // CompiledPatternCache (ADR-006) BEFORE branching on `pr.body`: a broken
    // pattern must surface as `config_error` unconditionally, regardless of
    // whether the PR has a body to evaluate against.
    let regex = match crate::config::COMPILED_PATTERN_CACHE
        .get_or_compile(current_configuration.work_item_reference_pattern.as_str())
    {
        Ok(r) => r,
        Err(e) => {
            // Store ONLY the underlying `PatternValidationError` detail here
            // (via its `Display` impl) — the maintainer-facing framing is
            // applied exactly once, by `config_error_comment_body` in
            // `lib.rs`. See the matching comment in `check_pr_title` above.
            return WorkItemValidationResult {
                validation: ValidationResult::config_error(e.to_string()),
                outcome: None,
            };
        }
    };

    // `verify_exists = false` (the default): absolute no-op path, identical
    // to pre-Task-10 behaviour. Deliberately does NOT touch
    // `current_configuration.tracker`, the tracker-provider factory, or the
    // resolution cache.
    if !current_configuration.verify_exists {
        return match &pr.body {
            Some(body) => {
                if regex.is_match(body) {
                    WorkItemValidationResult {
                        validation: ValidationResult::valid(),
                        outcome: None,
                    }
                } else {
                    WorkItemValidationResult {
                        validation: ValidationResult::invalid(),
                        outcome: None,
                    }
                }
            }
            None => WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: None,
            },
        };
    }

    // `verify_exists = true`: validate the tracker/profile configuration
    // itself BEFORE any extraction or resolution attempt (issue-tracker.md
    // §9.2: "unknown-profile / kind-mismatch / pattern-misalignment configs
    // never reach a partially-resolved tracker call").
    let synthetic_work_item_policy = crate::config::WorkItemPolicyConfig {
        required: current_configuration.enforce_work_item_references,
        pattern: current_configuration.work_item_reference_pattern.clone(),
        label_if_missing: current_configuration.missing_work_item_label.clone(),
        verify_exists: true,
        tracker: current_configuration.tracker.clone(),
    };
    if let Err(e) = crate::config::validate_tracker_configuration(
        &synthetic_work_item_policy,
        &current_configuration.tracker_profiles,
    ) {
        return WorkItemValidationResult {
            validation: ValidationResult::invalid(),
            outcome: Some(WorkItemOutcome::ConfigurationInvalid(e.to_string())),
        };
    }

    let extracted = extract_work_item_references(&regex, pr.body.as_deref().unwrap_or(""));
    if extracted.is_empty() {
        // No reference-shaped text at all: identical to the pre-existing
        // "missing reference" path. `verify_exists` never changes this
        // message — there is nothing to verify.
        return WorkItemValidationResult {
            validation: ValidationResult::invalid(),
            outcome: None,
        };
    }

    // Task 10.4: resolve the configured tracker provider once for this
    // call, before resolving any individual reference. A failure here (no
    // GitHub default injected for a GitHub-kind tracker, or the
    // non-GitHub factory rejecting the tracker/profile combination) is
    // reference-independent — every extracted reference would hit the
    // identical error — so it is mapped and returned immediately rather
    // than attempted once per reference.
    let resolved_provider = match crate::tracker_provider::resolve_tracker_provider(
        &current_configuration.tracker,
        &current_configuration.tracker_profiles,
        github_tracker_provider,
    ) {
        Ok(provider) => provider,
        Err(e) => {
            return WorkItemValidationResult {
                validation: ValidationResult::invalid(),
                outcome: Some(tracker_error_to_outcome(&e)),
            };
        }
    };
    let provider = resolved_provider.as_provider();

    // Task 10.4: enforce the per-event reference-count cap, then resolve
    // every capped reference in extraction order. `ToResolve` entries are
    // resolved through the process-wide resolution cache; `PreResolvedNotFound`
    // entries never touch the cache or the tracker at all.
    let capped = crate::tracker_provider::cap_work_item_references(&extracted);
    let identity = crate::tracker_provider::tracker_identity(
        &current_configuration.tracker,
        &current_configuration.tracker_profiles,
        repo_owner,
        repo_name,
    );

    resolve_and_aggregate_references(&capped, &identity, provider).await
}

/// Resolves every [`CappedReference`][crate::tracker_provider::CappedReference]
/// in `capped` (Task 10.4), in order, then applies Task 10.5's aggregation
/// rule to produce the final [`WorkItemValidationResult`].
///
/// A [`CappedReference::ToResolve`][crate::tracker_provider::CappedReference::ToResolve]
/// entry is resolved through the process-wide
/// [`crate::tracker_provider::WORK_ITEM_RESOLUTION_CACHE`]; a
/// [`CappedReference::PreResolvedNotFound`][crate::tracker_provider::CappedReference::PreResolvedNotFound]
/// entry never touches the cache or the tracker — its deterministic
/// `WorkItemResolution::NotFound` outcome is read via
/// [`CappedReference::pre_resolved`][crate::tracker_provider::CappedReference::pre_resolved]
/// instead of being re-derived here.
///
/// **Aggregation rule**: the check passes when **at least one** resolution
/// is `Found { state: Open }`. Otherwise it fails, and the reported
/// [`WorkItemOutcome`] reflects the **first** non-`Open` outcome encountered,
/// in extraction order — never the "worst" or "best" outcome among several.
async fn resolve_and_aggregate_references(
    capped: &[crate::tracker_provider::CappedReference],
    identity: &str,
    provider: &dyn IssueTrackerProvider,
) -> WorkItemValidationResult {
    let mut resolutions: Vec<Result<WorkItemResolution, IssueTrackerError>> =
        Vec::with_capacity(capped.len());
    for capped_reference in capped {
        let resolution = match capped_reference.pre_resolved() {
            Some(pre) => Ok(pre),
            None => {
                crate::tracker_provider::WORK_ITEM_RESOLUTION_CACHE
                    .get_or_resolve(identity, provider, capped_reference.reference())
                    .await
            }
        };
        resolutions.push(resolution);
    }

    let passes = resolutions.iter().any(|resolution| {
        matches!(
            resolution,
            Ok(WorkItemResolution::Found {
                state: WorkItemState::Open
            })
        )
    });

    if passes {
        return WorkItemValidationResult {
            validation: ValidationResult::valid(),
            outcome: None,
        };
    }

    let outcome = resolutions
        .into_iter()
        .find_map(|resolution| match resolution {
            Ok(WorkItemResolution::Found {
                state: WorkItemState::Open,
            }) => None,
            Ok(WorkItemResolution::Found {
                state: WorkItemState::Closed,
            }) => Some(WorkItemOutcome::Closed),
            Ok(WorkItemResolution::NotFound) => Some(WorkItemOutcome::NotFound),
            Err(e) => Some(tracker_error_to_outcome(&e)),
        });

    WorkItemValidationResult {
        validation: ValidationResult::invalid(),
        outcome,
    }
}

/// Maps an [`IssueTrackerError`] surfaced either by
/// [`crate::tracker_provider::resolve_tracker_provider`] itself or by a
/// resolved provider's own [`IssueTrackerProvider::resolve`] call to the
/// [`WorkItemOutcome`] variant [`check_work_item_reference`] reports for it.
///
/// [`IssueTrackerError::RequestFailed`] maps to
/// [`WorkItemOutcome::TrackerUnreachable`]. Both
/// [`IssueTrackerError::AuthenticationFailed`] and
/// [`IssueTrackerError::InvalidConfiguration`] map to
/// [`WorkItemOutcome::AuthenticationFailed`] — per this task's own binding
/// design note, [`WorkItemOutcome::ConfigurationInvalid`] is reserved
/// exclusively for [`crate::config::validate_tracker_configuration`]'s
/// pre-flight check (step a of the `verify_exists = true` path) and is
/// never produced from a tracker-side response.
fn tracker_error_to_outcome(error: &IssueTrackerError) -> WorkItemOutcome {
    match error {
        IssueTrackerError::RequestFailed(message) => {
            WorkItemOutcome::TrackerUnreachable(message.clone())
        }
        IssueTrackerError::AuthenticationFailed(message)
        | IssueTrackerError::InvalidConfiguration(message) => {
            WorkItemOutcome::AuthenticationFailed(message.clone())
        }
    }
}

/// Validates PR size based on file changes and configuration.
///
/// This function analyzes the size of a pull request by examining the files changed
/// and calculating the total lines modified. It supports file exclusion patterns,
/// can optionally fail the check for oversized PRs, and supports bypass rules for
/// automated tools that may legitimately create large PRs.
///
/// # Arguments
///
/// * `pr_files` - List of files changed in the pull request
/// * `user` - The user who created the pull request (for bypass checking)
/// * `bypass_rule` - Bypass rule for size validation (allows specific users to bypass size checks)
/// * `config` - Current validation configuration containing size check settings
///
/// # Returns
///
/// A `ValidationResult` indicating the size validation status
///
/// # Examples
///
/// ```
/// use merge_warden_developer_platforms::models::{PullRequestFile, User};
/// use merge_warden_core::checks::check_pr_size;
/// use merge_warden_core::config::{BypassRule, CurrentPullRequestValidationConfiguration, PrSizeCheckConfig};
///
/// let files = vec![
///     PullRequestFile {
///         filename: "src/main.rs".to_string(),
///         additions: 10,
///         deletions: 5,
///         changes: 15,
///         status: "modified".to_string(),
///     },
///     PullRequestFile {
///         filename: "README.md".to_string(),
///         additions: 2,
///         deletions: 1,
///         changes: 3,
///         status: "modified".to_string(),
///     },
/// ];
///
/// let user = User {
///     login: "developer".to_string(),
///     id: 123,
/// };
/// let bypass_rule = BypassRule::default();
/// let mut config = CurrentPullRequestValidationConfiguration::default();
/// config.pr_size_check.enabled = true;
/// config.pr_size_check.excluded_file_patterns = vec!["*.md".to_string()];
///
/// let result = check_pr_size(&files, Some(&user), &bypass_rule, &config);
/// // Only src/main.rs counts (15 lines), README.md is excluded
/// assert!(result.is_valid()); // 15 lines is XS, should be valid
/// ```
pub fn check_pr_size(
    pr_files: &[PullRequestFile],
    user: Option<&User>,
    bypass_rule: &BypassRule,
    config: &CurrentPullRequestValidationConfiguration,
) -> ValidationResult {
    // If size checking is disabled, always return valid
    if !config.pr_size_check.enabled {
        return ValidationResult::valid();
    }

    // Check if the user can bypass size validation
    if bypass_rule.can_bypass_validation(user) {
        return ValidationResult::valid();
    }

    // Calculate size info with file exclusions
    let size_info = PrSizeInfo::from_files_with_exclusions(
        pr_files,
        &config.pr_size_check.get_effective_thresholds(),
        &config.pr_size_check.excluded_file_patterns,
        config.pr_size_check.ignore_deletions,
    );

    // Check if we should fail for oversized PRs
    if config.pr_size_check.fail_on_oversized && size_info.is_oversized() {
        ValidationResult::invalid()
    } else {
        ValidationResult::valid()
    }
}

/// Extracts the first closing-keyword issue reference from a pull request body.
///
/// Scans `body` for `fixes`, `closes`, or `resolves` references in all supported
/// formats. Returns the first match found, or `None` if no closing reference is
/// present. Informational keywords (`references`, `relates to`) are intentionally
/// excluded — they satisfy the work-item link check but are not used for metadata
/// propagation.
///
/// # Arguments
///
/// * `body` - The pull request body text to scan.
///
/// # Returns
///
/// The first closing-keyword issue reference found, or `None`.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::{extract_closing_issue_reference, IssueReference};
///
/// assert_eq!(
///     extract_closing_issue_reference("fixes #42"),
///     Some(IssueReference::SameRepo { issue_number: 42 }),
/// );
///
/// // Informational keywords are not closing references
/// assert_eq!(extract_closing_issue_reference("relates to #99"), None);
/// ```
pub fn extract_closing_issue_reference(body: &str) -> Option<IssueReference> {
    // Capture group layout:
    //   1: keyword  (fixes|closes|resolves)
    //   2: full reference text
    //   3: issue number from #NNN            (same-repo)
    //   4: issue number from GH-NNN          (same-repo)
    //   5: owner from full GitHub URL        (cross-repo; retained in the
    //      compiled pattern but no longer read directly here — see below)
    //   6: repo  from full GitHub URL        (cross-repo; ditto)
    //   7: issue number from full GitHub URL (cross-repo; ditto)
    //   8: owner from owner/repo#NNN         (cross-repo, dots allowed; ditto)
    //   9: repo  from owner/repo#NNN         (cross-repo, dots allowed; ditto)
    //  10: issue number from owner/repo#NNN  (cross-repo; ditto)
    //
    // Task 11.1 refactor: the full-GitHub-URL and owner/repo#NNN branches
    // (previously reconstructed from their own dedicated subgroup triples,
    // groups 5-7 and 8-10 respectively) are now BOTH classified by calling
    // the shared `parse_cross_project_shape` helper on group 2's whole
    // matched text instead. Groups 5-10 remain part of the compiled pattern
    // (the regex itself is unchanged) but are intentionally no longer read
    // here. This is a pure internal refactor: observable behaviour —
    // including the `(?i)`-driven case-insensitive matching of the
    // `https://github.com/`/`/issues/` literals — is unchanged. See
    // `check_tests.rs`'s `extract_closing_issue_reference` test block
    // (left byte-for-byte unmodified) for the behavioural contract this
    // refactor must not break.
    let regex = closing_issue_regex();

    for cap in regex.captures_iter(body) {
        // #NNN — same-repo hash reference
        if let Some(n) = cap.get(3) {
            if let Ok(issue_number) = n.as_str().parse::<u64>() {
                return Some(IssueReference::SameRepo { issue_number });
            }
        }

        // GH-NNN — same-repo GH-prefixed reference
        if let Some(n) = cap.get(4) {
            if let Ok(issue_number) = n.as_str().parse::<u64>() {
                return Some(IssueReference::SameRepo { issue_number });
            }
        }

        // Full GitHub URL or owner/repo#NNN — both cross-repo shapes,
        // classified via the shared helper on the whole matched reference
        // text (group 2).
        if let Some(full_text) = cap.get(2) {
            let (hint, bare_key) = parse_cross_project_shape(full_text.as_str());
            if let Some(hint) = hint {
                if let (Ok(issue_number), Some((owner, repo))) =
                    (bare_key.parse::<u64>(), hint.project.split_once('/'))
                {
                    return Some(IssueReference::CrossRepo {
                        owner: owner.to_string(),
                        repo: repo.to_string(),
                        issue_number,
                    });
                }
            }
        }
    }

    None
}

/// Parses the cross-project shape (if any) out of an isolated work-item
/// reference token — text already isolated by a regex's own "full
/// reference text" capture group (group 2 of [`closing_issue_regex`],
/// [`any_issue_regex`], and [`crate::config::WORK_ITEM_REGEX`] alike), never
/// raw unstructured prose.
///
/// Reuses the same `owner/repo#N` / full-GitHub-URL recognition heuristic
/// already shipped for issue-metadata propagation's
/// [`IssueReference::CrossRepo`] (the branches both [`extract_closing_issue_reference`]
/// and [`extract_any_issue_reference`] now delegate to this function),
/// shared with [`extract_work_item_references`]'s `WorkItemReference.cross_project`
/// population (Task 11.1, `docs/spec/interfaces/issue-tracker.md` §5).
///
/// Recognises exactly two cross-project shapes:
/// - a full GitHub issue URL: `https://github.com/{owner}/{repo}/issues/{n}`,
///   matched case-insensitively on the `https://github.com/`/`/issues/`
///   literals — mirroring the `(?i)` flag the calling regexes above already
///   apply to the whole pattern, including this shape.
/// - the short form: `{owner}/{repo}#{n}`.
///
/// Both shapes require a non-empty `owner` and a non-empty `repo` segment,
/// with no further `/` inside either.
///
/// Additionally recognises (Task 12 bug-fix) the bare, non-cross-project
/// `#N` / case-insensitive `GH-N` shapes — anchored to the WHOLE isolated
/// token — stripping the `#`/`GH-` prefix down to the bare numeral with no
/// [`CrossProjectHint`] (there is no project-scoping information in this
/// shape at all). This is required for
/// [`merge_warden_issue_trackers::github::GitHubAdapter::resolve`], which
/// parses [`WorkItemReference::key`] as a bare `u64` with no prefix
/// stripping of its own — leaving the verbatim `"#N"`/`"GH-N"` text in the
/// key, as this function did before Task 12, made `verify_exists = true`
/// against the default (zero-config) GitHub tracker hard-fail every
/// plain-shaped reference. Classification here is driven purely by the
/// SHAPE of the already-isolated token, not by which [`TrackerKind`] is
/// configured — a custom, non-GitHub operator pattern whose own capture
/// happens to look like `#42` is stripped identically; one that looks like
/// Jira's `PROJ-789` never matches either shape and is unaffected.
///
/// # Deliberately NOT unified with `parse_cross_project_reference`
///
/// `merge_warden_issue_trackers::github::parse_cross_project_reference`
/// full-matches an already fully-isolated external token and, because that
/// token carries no other structural guarantee, defends itself with a
/// strict ASCII-alphanumeric-plus-`_.-` charset check. This function's
/// inputs, by contrast, always arrive pre-shaped by one of the three regexes
/// named above — each of which already constrains (or, for the full-URL
/// owner/repo segments, deliberately WIDENS: `[^/\s]+`/`[^/]+`, broader than
/// the owner/repo#N alternative's `[a-zA-Z0-9_.-]+`/`[a-zA-Z0-9_-]+`) the
/// permitted charset per shape at the regex level. Re-imposing a single
/// uniform charset filter here would either silently narrow
/// `extract_closing_issue_reference`'s existing, already-shipped full-URL
/// owner/repo acceptance (a forbidden behavioural change for this refactor)
/// or fail to match `parse_cross_project_reference`'s own stricter,
/// full-match-only contract — neither direction is correct for both
/// call sites simultaneously. This divergence in input shape/invariants is
/// this module's documented reason (Task 11.1) for NOT unifying all three
/// functions into one shared implementation. `split_owner_repo`-style
/// splitting logic is intentionally duplicated here rather than shared with
/// `github.rs`, for the same reason — core must not depend on
/// `issue_trackers`' private helpers, and the shapes differ enough that a
/// shared private helper would need its own leaky abstraction.
///
/// # Returns
///
/// `(Some(CrossProjectHint { project: "owner/repo" }), "N")` for either
/// cross-project shape — the second element is the bare issue-number text,
/// with the `owner/repo` (and, for the URL shape, scheme/host/path) portion
/// stripped.
///
/// `(None, "N")` for the bare `#N`/`GH-N` shape (Task 12 bug-fix) — the
/// second element is the bare numeral text with the `#`/`GH-` prefix
/// stripped, and no cross-project hint, since this shape carries no
/// project-scoping information at all.
///
/// `(None, text)` — `text` returned verbatim — for every other shape (an
/// operator-configured pattern's own, differently shaped capture, e.g.
/// Jira's `PROJ-789`). This is the final fallback path, and matches the
/// pre-Task-11 behaviour of using the matched text as the key unmodified
/// for any shape not recognised above.
fn parse_cross_project_shape(text: &str) -> (Option<CrossProjectHint>, &str) {
    if let Some(result) = parse_full_github_url_shape(text) {
        return result;
    }
    if let Some(result) = parse_owner_repo_hash_shape(text) {
        return result;
    }
    if let Some(result) = parse_bare_numeral_shape(text) {
        return result;
    }
    (None, text)
}

/// Classifies `text` as a full GitHub issue URL
/// (`https://github.com/{owner}/{repo}/issues/{n}`), matched
/// case-insensitively on the `https://github.com/`/`/issues/` literals —
/// see [`parse_cross_project_shape`]'s own doc comment for why no further
/// charset validation is applied to `owner`/`repo` here. Returns `None` when
/// `text` does not have this shape at all.
fn parse_full_github_url_shape(text: &str) -> Option<(Option<CrossProjectHint>, &str)> {
    const PREFIX: &str = "https://github.com/";
    let rest = strip_prefix_case_insensitive(text, PREFIX)?;

    const MARKER: &str = "/issues/";
    let marker_index = rest.to_ascii_lowercase().find(MARKER)?;
    let path = &rest[..marker_index];
    let issue_number = &rest[marker_index + MARKER.len()..];

    build_cross_project_hint(path, issue_number)
}

/// Classifies `text` as the short cross-project form (`{owner}/{repo}#{n}`).
/// Returns `None` when `text` does not have this shape at all (including
/// plain `#N`, where there is no `/` before the `#`, and `GH-N`, which has
/// no `#` at all).
fn parse_owner_repo_hash_shape(text: &str) -> Option<(Option<CrossProjectHint>, &str)> {
    let hash_index = text.find('#')?;
    let (before, after) = (&text[..hash_index], &text[hash_index + 1..]);

    build_cross_project_hint(before, after)
}

/// Classifies `text` as the bare `#N` or case-insensitive `GH-N` shape —
/// anchored to the WHOLE input, start to end — stripping the recognised
/// prefix down to the bare numeral. Returns `None` for anything else,
/// including a non-digit suffix, no digits at all, or any extra leading
/// character before the prefix (e.g. `"XGH-456"`).
///
/// Never produces a [`CrossProjectHint`]: by construction, this shape has
/// no project-scoping component at all.
///
/// Only called once both [`parse_full_github_url_shape`] and
/// [`parse_owner_repo_hash_shape`] have already returned `None` — see
/// [`parse_cross_project_shape`].
///
/// # Security / panic-safety
///
/// The `"GH-"` prefix candidate is probed via [`strip_prefix_case_insensitive`]
/// (never direct byte-index slicing), so arbitrary non-ASCII `text` (e.g. a
/// custom operator-pattern capture containing a multibyte character
/// immediately after a `"GH"`-looking prefix) can never land a slice index
/// off a UTF-8 char boundary and panic — it instead falls through to `None`.
/// The digit check uses `char::is_ascii_digit`, not a locale-aware/Unicode-digit
/// predicate, so non-ASCII numerals (e.g. Arabic-Indic digits) are never
/// misclassified as this shape.
fn parse_bare_numeral_shape(text: &str) -> Option<(Option<CrossProjectHint>, &str)> {
    if let Some(rest) = text.strip_prefix('#') {
        return is_bare_digits(rest).then_some((None, rest));
    }

    const GH_PREFIX: &str = "GH-";
    let rest = strip_prefix_case_insensitive(text, GH_PREFIX)?;
    is_bare_digits(rest).then_some((None, rest))
}

/// Case-insensitively strips `prefix` from the start of `text`, returning the
/// remainder, or `None` when `text` does not start with `prefix` at all.
///
/// Uses `str::get` (never direct byte-index slicing) to probe the candidate
/// prefix, so a `text` shorter than `prefix`, or one whose byte length
/// happens to exceed `prefix.len()` without `prefix.len()` itself landing on
/// a UTF-8 char boundary (possible for arbitrary non-ASCII `text` — e.g. a
/// custom operator pattern's own capture), can never panic — both cases fall
/// through to `None` instead. Shared by [`parse_full_github_url_shape`]
/// (`PREFIX = "https://github.com/"`) and [`parse_bare_numeral_shape`]
/// (`GH_PREFIX = "GH-"`) — the only two shapes recognised by
/// [`parse_cross_project_shape`] that match on a literal, case-insensitive
/// prefix rather than a delimiter search (`parse_owner_repo_hash_shape`'s
/// `#`) or a single-byte ASCII literal (`parse_bare_numeral_shape`'s own `#`
/// branch, handled by plain `str::strip_prefix` since a one-byte ASCII
/// prefix can never land off a char boundary).
fn strip_prefix_case_insensitive<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let candidate = text.get(..prefix.len())?;
    if !candidate.eq_ignore_ascii_case(prefix) {
        return None;
    }
    Some(&text[prefix.len()..])
}

/// Returns `true` when `text` is non-empty and every character is an ASCII
/// digit (`'0'..='9'`) — never a locale-aware/Unicode-digit predicate, so
/// non-ASCII numerals are rejected.
fn is_bare_digits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// Shared tail of both [`parse_full_github_url_shape`] and
/// [`parse_owner_repo_hash_shape`]: validates an already-split `owner/repo`
/// candidate (not yet divided on `/`) together with an already-isolated
/// issue-number candidate, and — only if both are well-formed — builds the
/// `(Some(CrossProjectHint), bare_key)` pair both callers return.
///
/// `owner_repo` must split on its *first* `/` into two non-empty halves with
/// no further `/` inside the second half (`repo`); `number_text` must be
/// non-empty and every byte an ASCII digit. Returns `None` the moment either
/// check fails — callers propagate that `None` as their own "not this
/// shape" result via `?`/an `if let`.
///
/// # Security (Task 11.0 audit — confused-deputy dot-segment traversal)
///
/// Also rejects `owner`/`repo` when either is a WHOLE `.` or `..` segment.
/// Without this, a PR body such as `"fixes https://github.com/../../issues/5"`
/// or `"fixes ../..#5"` would produce a non-`None`
/// `CrossProjectHint { project: "../.." }` that flows unchecked into
/// `GitHubAdapter::resolve`, where `github_bot_sdk`'s own request-path
/// construction (`format!` followed by `reqwest::Url::parse`) applies
/// RFC3986 dot-segment normalisation, redirecting the bot's authenticated
/// GitHub API request to a different endpoint entirely. Only a WHOLE segment
/// match is rejected — a literal `.` WITHIN a longer segment (e.g.
/// `"my.org"`) remains a valid, pre-existing naming convention and must
/// continue to be accepted.
fn build_cross_project_hint<'a>(
    owner_repo: &str,
    number_text: &'a str,
) -> Option<(Option<CrossProjectHint>, &'a str)> {
    if number_text.is_empty() || !number_text.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    let (owner, repo) = owner_repo.split_once('/')?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return None;
    }
    if owner == "." || owner == ".." || repo == "." || repo == ".." {
        return None;
    }

    Some((
        Some(CrossProjectHint {
            project: format!("{owner}/{repo}"),
        }),
        number_text,
    ))
}

/// Extracts the first issue reference from a pull request body, matching **any** supported
/// keyword — both closing (`fixes`, `closes`, `resolves`) and informational
/// (`references`, `relates to`).
///
/// Use this when the intent is to propagate issue metadata (milestone, project) onto a PR,
/// where an issue may require multiple PRs and all keyword forms should trigger propagation.
///
/// Use [`extract_closing_issue_reference`] instead when you specifically need a reference
/// that will close the issue on merge.
///
/// # Arguments
///
/// * `body` - The pull request body text to scan.
///
/// # Returns
///
/// The first issue reference found (closing or informational), or `None`.
///
/// # Examples
///
/// ```
/// use merge_warden_core::checks::{extract_any_issue_reference, IssueReference};
///
/// assert_eq!(
///     extract_any_issue_reference("references #42"),
///     Some(IssueReference::SameRepo { issue_number: 42 }),
/// );
///
/// assert_eq!(
///     extract_any_issue_reference("fixes #7"),
///     Some(IssueReference::SameRepo { issue_number: 7 }),
/// );
///
/// assert_eq!(extract_any_issue_reference("no reference here"), None);
/// ```
pub fn extract_any_issue_reference(body: &str) -> Option<IssueReference> {
    // Capture group layout (same as closing regex, but broader keyword set):
    //   1: keyword  (fixes|closes|resolves|references|relates to)
    //   2: full reference text
    //   3: issue number from #NNN            (same-repo)
    //   4: issue number from GH-NNN          (same-repo)
    //   5: owner from full GitHub URL        (cross-repo; retained in the
    //      compiled pattern but no longer read directly here — see below)
    //   6: repo  from full GitHub URL        (cross-repo; ditto)
    //   7: issue number from full GitHub URL (cross-repo; ditto)
    //   8: owner from owner/repo#NNN         (cross-repo, dots allowed; ditto)
    //   9: repo  from owner/repo#NNN         (cross-repo, dots allowed; ditto)
    //  10: issue number from owner/repo#NNN  (cross-repo; ditto)
    //
    // Refactor pass (Task 11 Refactor): mirrors `extract_closing_issue_reference`'s
    // own Task 11.1 refactor — the full-GitHub-URL and owner/repo#NNN branches
    // are now BOTH classified by calling the shared `parse_cross_project_shape`
    // helper on group 2's whole matched text, instead of reconstructing from
    // their own dedicated subgroup triples (groups 5-7 and 8-10
    // respectively). This closes the gap Task 11.1's own quality checklist
    // ("confirm no duplicate parsing logic exists between the
    // issue-metadata-propagation path and the new `WorkItemReference.cross_project`
    // path") flagged but left unaddressed for this function specifically —
    // see the Refactor pass notes in `.llm/findings/multiple-issue-trackers.md`.
    // Groups 5-10 remain part of the compiled pattern (the regex itself is
    // unchanged) but are intentionally no longer read here. Pure internal
    // refactor: observable behaviour is unchanged — see `check_tests.rs`'s
    // `extract_any_issue_reference` test block for the behavioural contract
    // this refactor must not break.
    let regex = any_issue_regex();

    for cap in regex.captures_iter(body) {
        // #NNN — same-repo hash reference
        if let Some(n) = cap.get(3) {
            if let Ok(issue_number) = n.as_str().parse::<u64>() {
                return Some(IssueReference::SameRepo { issue_number });
            }
        }

        // GH-NNN — same-repo GH-prefixed reference
        if let Some(n) = cap.get(4) {
            if let Ok(issue_number) = n.as_str().parse::<u64>() {
                return Some(IssueReference::SameRepo { issue_number });
            }
        }

        // Full GitHub URL or owner/repo#NNN — both cross-repo shapes,
        // classified via the shared helper on the whole matched reference
        // text (group 2).
        if let Some(full_text) = cap.get(2) {
            let (hint, bare_key) = parse_cross_project_shape(full_text.as_str());
            if let Some(hint) = hint {
                if let (Ok(issue_number), Some((owner, repo))) =
                    (bare_key.parse::<u64>(), hint.project.split_once('/'))
                {
                    return Some(IssueReference::CrossRepo {
                        owner: owner.to_string(),
                        repo: repo.to_string(),
                        issue_number,
                    });
                }
            }
        }
    }

    None
}
