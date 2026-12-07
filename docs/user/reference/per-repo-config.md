---
title: "Per-repository configuration schema"
description: "Complete field reference for .github/merge-warden.toml."
---

# Per-repository configuration schema

Place this file at `.github/merge-warden.toml` on the **default branch** of any repository
managed by Merge Warden. The server fetches it via the GitHub API on every webhook event —
no server restart is needed when you update it.

If the file is absent, malformed, or specifies an unsupported `schemaVersion`, the server
falls back to application-level defaults. With compiled-in defaults, all validation is
disabled. A missing file is expected and is not treated as a failure. A malformed file or
an unsupported `schemaVersion`, however, is logged with the repository and file path and
recorded in the `config_load_failures_total` metric so operators can alert on it — see
[HTTP endpoints reference](http-endpoints.md#get-metrics--prometheus-metrics). If a pull
request modifies this file, Merge Warden also posts a PR comment describing the problem —
see [How Merge Warden works](../explanation/how-merge-warden-works.md#automatic-configuration-file-validation).

A malformed or unsupported-`schemaVersion` file already present on the default branch (as
opposed to one introduced within a PR) is additionally governed by the operator's
`broken_repo_config_behaviour` application setting, which can surface a PR comment and
optionally block merging. This setting cannot be configured here, in this file — it is
application-level only. See
[`broken_repo_config_behaviour`](app-config.md#broken_repo_config_behaviour).

The top-level `schemaVersion` field is required.

```toml
schemaVersion = 1
```

---

## `[policies.pullRequests.prTitle]`

Controls pull request title validation.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `required` | bool | `false` | When `true`, the PR title must match the pattern. |
| `pattern` | string | *(conventional commits)* | Regular expression the PR title must match. Omit to use the built-in conventional commits pattern. Must be 256 bytes or shorter and compile within a fixed internal size budget — see note below. |
| `label_if_missing` | string | *(none)* | Label applied to the PR when the title is invalid. Removed when the title passes. Omit to disable labeling. |

**Built-in default pattern:**

```
^(build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test)(\([a-z0-9_-]+\))?!?: .+
```

> **Pattern limits:** `pattern` is capped at 256 bytes and must compile within a fixed
> 1 MiB compiled-program size budget. A pattern that exceeds either limit makes the title
> check fail closed with a distinct "the configured pattern is invalid" comment — it does
> not fall back to the built-in pattern and does not disable the check. See
> [How Merge Warden works — regex pattern validation](../explanation/how-merge-warden-works.md#regex-pattern-validation).

---

## `[policies.pullRequests.workItem]`

Controls work item reference validation.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `required` | bool | `false` | When `true`, the PR description must contain a matching work item reference. |
| `pattern` | string | *(GitHub issue patterns)* | Regular expression applied to the PR description. Omit to use the built-in pattern. Must be 256 bytes or shorter and compile within a fixed internal size budget — see note below. |
| `label_if_missing` | string | *(none)* | Label applied when no work item reference is found. Removed when a valid reference is added. |
| `verify_exists` | bool | `false` | When `true`, Merge Warden calls out to the configured issue tracker (see `tracker` below) to confirm the referenced work item **exists and is open**, instead of only checking that `pattern` matched. See [Configure work item validation — verify_exists](../how-to/configure-work-item-validation.md#verifying-the-reference-actually-resolves-verify_exists). |
| `tracker` | table | *(omitted — GitHub, this repository)* | Selects which issue tracker `verify_exists` verifies against. See [`[policies.pullRequests.workItem.tracker]`](#policiespullrequestsworkitemtracker) below. Ignored when `verify_exists = false`. |

**Built-in default pattern** matches:
`fixes #123`, `closes GH-456`, `resolves https://github.com/owner/repo/issues/789`,
`references owner/repo#42`.

> **Pattern limits:** `pattern` is capped at 256 bytes and must compile within a fixed
> 1 MiB compiled-program size budget. A pattern that exceeds either limit makes the work
> item check fail closed with a distinct "the configured pattern is invalid" comment — it
> does not fall back to the built-in pattern and does not disable the check. See
> [How Merge Warden works — regex pattern validation](../explanation/how-merge-warden-works.md#regex-pattern-validation).

### `[policies.pullRequests.workItem.tracker]`

Optional. Selects the issue tracker `verify_exists` resolves references against. Omitting
this table entirely (the default) uses the GitHub tracker, the PR's own repository, and
Merge Warden's existing installation credentials — no additional setup required.

The table is tagged by `kind`; each `kind` requires a different set of fields, and
supplying a field that does not belong to the selected `kind` is rejected as an unknown
field (`deny_unknown_fields`). **None of these fields may ever be `base_url` or
`auth_token_env`** — those connection details live exclusively on an operator-defined
tracker profile in the application configuration (see
[Application configuration schema](app-config.md#policiestracker_profilesname)), never in
this file. This split is deliberate — see
[ADR-007](https://github.com/pvandervelde/merge_warden/blob/master/docs/adr/ADR-007-issue-tracker-abstraction.md).

| `kind` | Additional fields | Needs `profile`? | Notes |
| :--- | :--- | :--- | :--- |
| `github` | *(none)* | No | Default when the table is omitted. Same repository as the PR. |
| `github_repository` | `owner` (string), `repo` (string) | No | A different GitHub repository, still via the installation credential. |
| `azure_devops` | `profile` (string), `organization` (string), `project` (string) | Yes | |
| `jira` | `profile` (string), `project_key` (string) | Yes | |
| `gitlab` | `profile` (string), `project_path` (string, e.g. `"group/project"`) | Yes | |
| `linear` | `profile` (string), `team_key` (string) | Yes | |

`profile` must name a key defined under
[`[policies.tracker_profiles.<name>]`](app-config.md#policiestracker_profilesname) in the
operator's application configuration, and that profile's own tracker kind must match this
table's `kind` — an unknown profile name or a kind mismatch is a configuration error,
reported at config-resolution time, and the work item check is never evaluated against a
partially-resolved tracker.

The project-scoping fields (`organization`/`project`, `project_key`, `project_path`,
`team_key`) are restricted to a safe character set (ASCII letters, digits, and a small set
of punctuation such as `-`, `_`, `.`, and — for `project_path` only — `/`). A value
containing `@`, `:`, a scheme delimiter, or whitespace is rejected.

**Non-GitHub trackers also require a `pattern` that is not the built-in GitHub-shaped
default** — see
[Configure work item validation — tracker and pattern mismatch](../how-to/configure-work-item-validation.md#tracker-and-pattern-mismatch).

**Example — GitHub, a different repository:**

```toml
[policies.pullRequests.workItem]
required = true
verify_exists = true

[policies.pullRequests.workItem.tracker]
kind = "github_repository"
owner = "my-org"
repo = "tracking-repo"
```

**Example — Jira, via an operator-defined profile named `jira_support`:**

```toml
[policies.pullRequests.workItem]
required = true
pattern = "PROJ-\\d+"
verify_exists = true

[policies.pullRequests.workItem.tracker]
kind = "jira"
profile = "jira_support"
project_key = "PROJ"
```

See [Configure work item validation](../how-to/configure-work-item-validation.md) for a
full walkthrough, including the five distinct failure messages Merge Warden posts
(not-found, closed, tracker-unreachable, credential-rejected, invalid tracker
configuration) and the fixed 60-second resolution cache / 20-reference-per-event cap.

---

## `[policies.pullRequests.prSize]`

Controls automatic PR size labeling.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | When `true`, size labels are applied on every PR event. |
| `fail_on_oversized` | bool | `false` | When `true`, the check fails for XXL PRs (above the `xl` threshold). |
| `excluded_file_patterns` | array of strings | `[]` | Glob patterns for files to exclude from the line count. |
| `ignore_deletions` | bool | `false` | When `true`, only additions are counted; deleted lines do not contribute to the PR size. |
| `label_prefix` | string | `"size/"` | Prefix prepended to size tier names to form the label (e.g. `size/XS`). |
| `add_comment` | bool | `true` | When `true`, an educational comment is posted on XXL PRs. |

### `[policies.pullRequests.prSize.thresholds]`

Optional. Override the default line-count boundaries for each size tier.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `xs` | integer | `10` | Maximum line count for the XS tier (1 – `xs`). |
| `s` | integer | `50` | Maximum line count for the S tier (`xs+1` – `s`). |
| `m` | integer | `100` | Maximum line count for the M tier. |
| `l` | integer | `250` | Maximum line count for the L tier. |
| `xl` | integer | `500` | Maximum line count for the XL tier. Above this is XXL. |

---

## `[policies.pullRequests.wip]`

Controls WIP (Work In Progress) detection.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enforce_wip_blocking` | bool | `false` | When `true`, PRs whose title or description match a WIP pattern have their check set to failure. |
| `wip_label` | string | *(none)* | Label applied to WIP pull requests. Omit or leave empty to disable WIP labeling. |
| `wip_title_patterns` | array of strings | `["WIP", "wip:", "[wip]", "draft:", "Draft:"]` | Case-sensitive substrings searched in the PR title. |
| `wip_description_patterns` | array of strings | `[]` | Case-sensitive substrings searched in the PR description. Empty by default. |

> **WIP blocking cannot be bypassed.** Unlike title or work-item checks, there is no bypass
> mechanism for WIP blocking.

---

## `[policies.pullRequests.prState]`

Controls PR state lifecycle label management.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | When `true`, exactly one state label is maintained on the PR at all times. |
| `draft_label` | string | *(none)* | Label applied when the PR is in draft mode. Omit to skip labeling for this state. |
| `review_label` | string | *(none)* | Label applied when the PR is ready for review but not yet approved. |
| `approved_label` | string | *(none)* | Label applied when the PR has at least one approving review. |

---

## `[policies.pullRequests.issuePropagation]`

Controls propagation of issue metadata onto pull requests.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `sync_milestone_from_issue` | bool | `false` | When `true`, copies the milestone from the first closing-keyword issue reference in the PR body onto the PR. |
| `sync_project_from_issue` | bool | `false` | When `true`, adds the PR to every Projects v2 project linked to the referenced issue. Requires a GitHub organisation. |

---

## `[policies.pullRequests.renovateStability]`

Controls the Renovate stability-days label. When enabled, Merge Warden watches for the
`renovate/stability-days` commit status on the PR's head commit and applies a label while
the status is pending.

This section is **enabled by default**. Omitting it is equivalent to:

```toml
[policies.pullRequests.renovateStability]
enabled = true
pending_stability_label = "pr-validation: pending-stability"
```

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `true` | When `true`, the `pending_stability_label` is applied while the Renovate stability period has not elapsed. The label is removed when the status becomes `success`. |
| `pending_stability_label` | string | `"pr-validation: pending-stability"` | Label applied while the `renovate/stability-days` status is `pending`, `error`, or `failure`. |

> **Note:** The label is purely informational and never affects the Merge Warden check
> result. `enabled` merges via OR rather than plain override — see
> [Configuration precedence — the Renovate-stability `enabled` merge rule](../explanation/config-precedence.md#exception-the-renovate-stability-enabled-merge-rule-is-or-not-override)
> for the full explanation and how to disable the feature for a specific repository.

---

## `[policies.bypassRules.*]`

Each bypass section has the same shape. Three bypass policies are available:

| Section key | What it bypasses |
| :--- | :--- |
| `title_convention` | PR title format validation |
| `work_items` | Work item reference requirement |
| `size` | PR size `fail_on_oversized` check |

**Fields (same for all three):**

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | When `true`, users listed in `users` bypass this policy check. |
| `users` | array of strings | `[]` | GitHub login names that bypass this check. |

**Example:**

```toml
schemaVersion = 1

[policies.bypassRules.title_convention]
enabled = true
users   = ["release-bot", "dependabot[bot]"]
```

---

## `[change_type_labels]`

Controls automatic change-type label detection and application.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | When `true`, Merge Warden maps the PR title's commit type to a repository label. |

### `[change_type_labels.conventional_commit_mappings]`

Maps each conventional commit type to a list of candidate label names. Merge Warden
searches the repository's existing labels for a match.

| Key | Candidate labels (built-in) |
| :--- | :--- |
| `feat` | `enhancement`, `feature`, `new feature` |
| `fix` | `bug`, `bugfix`, `fix` |
| `docs` | `documentation`, `docs` |
| `style` | `style`, `formatting` |
| `refactor` | `refactor`, `refactoring`, `code quality` |
| `perf` | `performance`, `optimization` |
| `test` | `test`, `tests`, `testing` |
| `chore` | `chore`, `maintenance`, `housekeeping` |
| `ci` | `ci`, `continuous integration`, `build` |
| `build` | `build`, `dependencies` |
| `revert` | `revert` |

Override any entry by specifying a new list of strings:

```toml
[change_type_labels.conventional_commit_mappings]
feat = ["new-feature", "enhancement"]
```

### `[change_type_labels.fallback_label_settings]`

Controls label creation when no existing label matches.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `name_format` | string | `"type: {change_type}"` | Template for the created label name. Use `{change_type}` as a placeholder for the commit type. |
| `create_if_missing` | bool | `true` | When `true`, a new label is created in the repository if no existing label matches. |

### `[change_type_labels.fallback_label_settings.color_scheme]`

Hex colour codes used when creating fallback labels. One entry per commit type.

### `[change_type_labels.detection_strategy]`

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `exact_match` | bool | `true` | Match label name exactly against candidate values. |
| `prefix_match` | bool | `true` | Match label name that starts with a common prefix and the candidate (e.g. `type: feat`). |
| `description_match` | bool | `true` | Match label whose description contains one of the candidate values. |
| `common_prefixes` | array of strings | `["type:", "kind:", "category:"]` | Prefixes used when `prefix_match` is enabled. |

### `[change_type_labels.keyword_labels]`

Controls labels that are applied when specific keywords are detected in the PR title or
body. All four fields are optional; omit a field to use the built-in default label name.

| Field | Type | Default | Trigger condition |
| :--- | :--- | :--- | :--- |
| `breaking_change` | string | `"breaking-change"` | PR title contains `!:` (breaking-change conventional commit), or PR body contains the phrase `breaking change` or `breaking-change`. |
| `security` | string | `"security"` | PR body contains the word `security` or `vulnerability`. |
| `hotfix` | string | `"hotfix"` | PR body contains the word `hotfix`. |
| `tech_debt` | string | `"tech-debt"` | PR body contains `tech debt`, `tech-debt`, `technical debt`, or `technical-debt`. |

Keyword matching uses word-boundary detection and is case-insensitive. Negation context
is also detected — phrases such as "no breaking change" or "doesn't introduce a security
issue" do not trigger the corresponding label.

When a keyword label is applied, Merge Warden posts an explanatory comment on the PR.
The comment includes the suppression command that can be used to prevent the label from
being re-applied. See [Suppress keyword-triggered labels](../how-to/configure-label-suppression.md).

**Example — custom label names:**

```toml
schemaVersion = 1

[change_type_labels]
enabled = true

[change_type_labels.keyword_labels]
breaking_change = "semver: breaking"
security        = "sec: vulnerability"
hotfix          = "priority: hotfix"
tech_debt       = "quality: tech-debt"
```

---

## Complete example

See [`samples/merge-warden.sample.toml`](https://github.com/pvandervelde/merge_warden/blob/master/samples/merge-warden.sample.toml)
in the repository for a fully annotated example configuration.

---

## Related

- [Application configuration schema](app-config.md) — server-wide defaults
- [Configuration precedence](../explanation/config-precedence.md)
- [Tutorial: Enforce your first PR policy](../tutorials/02-add-first-policy.md)
