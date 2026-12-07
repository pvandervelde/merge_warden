---
title: "Application configuration schema"
description: "Complete field reference for the MERGE_WARDEN_CONFIG_FILE application-level defaults file."
---

# Application configuration schema

The application-level configuration file is loaded by the server via the
`MERGE_WARDEN_CONFIG_FILE` environment variable. It defines policy defaults that apply to
**every repository** processed by the server instance.

Per-repository `.github/merge-warden.toml` files take precedence over these defaults.
See [Configuration precedence](../explanation/config-precedence.md).

> **Note:** This file uses the same snake_case field name convention as the per-repository
> config. Pointing `MERGE_WARDEN_CONFIG_FILE` at a per-repo sample file will silently
> produce no enforcement because the top-level structures differ.

See [`samples/app-config.sample.toml`](https://github.com/pvandervelde/merge_warden/blob/master/samples/app-config.sample.toml)
for a fully annotated example.

---

## `[policies]`

Top-level policy defaults.

| Field | Type | Default | Per-repo equivalent |
| :--- | :--- | :--- | :--- |
| `enable_title_validation` | bool | `false` | `[prTitle] required` |
| `default_title_pattern` | string | *(conventional commits)* | `[prTitle] pattern` |
| `default_invalid_title_label` | string | *(none)* | `[prTitle] label_if_missing` |
| `enable_work_item_validation` | bool | `false` | `[workItem] required` |
| `default_work_item_pattern` | string | *(GitHub issue patterns)* | `[workItem] pattern` |
| `default_missing_work_item_label` | string | *(none)* | `[workItem] label_if_missing` |
| `bot_mention` | string | `"@merge-warden"` | *(none — app-level only)* |
| `broken_repo_config_behaviour` | string | `"silent_fallback"` | *(none — app-level only)* |

### `default_title_pattern` and `default_work_item_pattern`

Both fields are capped at 256 bytes and must compile within a fixed 1 MiB compiled-program
size budget, the same limits that apply to the per-repo `pattern` fields — see
[Per-repository configuration schema](per-repo-config.md#policiespullrequestsprtitle).

**Unlike the per-repo fields, an invalid application default is checked at server
startup, not at PR-evaluation time.** `load_config()` validates both patterns before the
server starts accepting connections. If either is too long or fails to compile, the server
logs the error and **exits without starting** — it does not start up with a disabled or
substituted default. See
[Set application-level defaults — startup pattern validation](../how-to/set-app-level-defaults.md#startup-validation-of-default-patterns)
for the exact startup error and how to recover.

### `bot_mention`

The mention prefix that PR participants use to issue bot commands in PR comments.
The only current command is label suppression:

```
@merge-warden suppress: <label-name>
```

If your GitHub App is installed under a different name (for example because you host
your own fork), set `bot_mention` to match your App's mention handle:

```toml
[policies]
bot_mention = "@acme-merge-warden[bot]"
```

This field has no per-repo equivalent. It is controlled solely by the operator.

### `broken_repo_config_behaviour`

Controls how Merge Warden reacts when the `.github/merge-warden.toml` already present on a
repository's **default branch** is present but cannot be loaded — malformed TOML or an
unsupported `schemaVersion`. This is distinct from the PR-diff config check described in
[How Merge Warden works](../explanation/how-merge-warden-works.md#automatic-configuration-file-validation),
which validates a config change proposed *within* a PR; this setting governs the config
that is already live and actually governing every PR.

A transient fetch failure or a config file that is simply absent is **never** treated as
broken and never produces a notice, regardless of this setting — Merge Warden silently
falls back to application defaults in both cases, same as always.

| Value | PR comment | Check conclusion |
| :--- | :--- | :--- |
| `silent_fallback` (default) | None | Unaffected |
| `notify` | Posted — explains the config could not be loaded and that defaults are in use | Unaffected |
| `block` | Posted (same comment as `notify`) | Forced to `failure`, hard-blocking the PR until the config is fixed |

```toml
[policies]
broken_repo_config_behaviour = "silent_fallback"  # or "notify" or "block"
```

**This field is application-level only.** It cannot be set, or overridden, in a repository's
own `.github/merge-warden.toml` or in an org policy file — a broken repository config must
not be able to weaken (or silently strengthen) the operator's chosen reaction to its own
brokenness. In every mode, the existing `config.load.failures_total` metric is still
recorded; only the PR-facing comment and check conclusion change.

See [How to set application-level policy defaults — broken default-branch config policy](../how-to/set-app-level-defaults.md#choosing-a-broken-default-branch-config-policy)
for guidance on choosing between the three values.

---

## `[policies.pr_size_check]`

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | Enable PR size labeling for all repositories. |
| `fail_on_oversized` | bool | `false` | Fail the check for XXL PRs. |
| `excluded_file_patterns` | array of strings | `[]` | Glob patterns excluded from line counts. |
| `ignore_deletions` | bool | `false` | When `true`, only additions are counted; deleted lines do not contribute to the PR size. |
| `label_prefix` | string | `"size/"` | Label prefix (e.g. `size/XS`). |
| `add_comment` | bool | `true` | Post a comment on oversized PRs. |

---

## `[policies.wip_check]`

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enforce_wip_blocking` | bool | `false` | Block merging of WIP-marked PRs. |
| `wip_label` | string | *(none)* | Label applied to WIP PRs. |
| `wip_title_patterns` | array of strings | `["WIP", "wip:", "[wip]", "draft:", "Draft:"]` | Substrings searched in the PR title. |
| `wip_description_patterns` | array of strings | `[]` | Substrings searched in the PR description. |

---

## `[policies.pr_state_labels]`

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | Enable PR state lifecycle label management. |
| `draft_label` | string | *(none)* | Label for draft PRs. |
| `review_label` | string | *(none)* | Label for PRs awaiting review. |
| `approved_label` | string | *(none)* | Label for approved PRs. |

---

## Issue propagation

Issue propagation (`sync_milestone_from_issue`, `sync_project_from_issue`) has no
application-level equivalent. These settings are only configurable in the
per-repository `.github/merge-warden.toml` file under
`[policies.pullRequests.issuePropagation]`. There is no server-wide default for
issue propagation.

See [Per-repository configuration schema](per-repo-config.md#policiespullrequestsissuepropagation)
for details.

---

## `[policies.renovate_stability]`

Controls the Renovate stability-days label management feature at the application level.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `true` | When `true`, the `pending_stability_label` is applied to a PR while its `renovate/stability-days` commit status is `pending`, `error`, or `failure`. Removed when the status becomes `success`. |
| `pending_stability_label` | string | `"pr-validation: pending-stability"` | Name of the label applied during the stability wait period. |

`enabled` merges via OR rather than plain override — see
[Configuration precedence — the Renovate-stability `enabled` merge rule](../explanation/config-precedence.md#exception-the-renovate-stability-enabled-merge-rule-is-or-not-override)
for why setting `enabled = false` here does not disable the feature for repositories that
have their own `.github/merge-warden.toml`.

**Example:**

```toml
[policies.renovate_stability]
enabled = true
pending_stability_label = "renovate: stability-pending"
```

See [Configure Renovate stability labels](../how-to/configure-renovate-stability.md)
and [Per-repository configuration schema — renovateStability](per-repo-config.md#policiespullrequestsrenovatestability).

---

## `[policies.org_policy_source]`

Optional. When present, the server fetches a central org-level policy TOML file on
every PR event and inserts it into the configuration resolution chain.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `owner` | string | *(required)* | GitHub organisation or user name that owns the policy repository. |
| `repo` | string | *(required)* | Name of the repository that holds the org policy file. |
| `path` | string | *(required)* | Path to the org policy TOML file within the repository, relative to the repository root. |
| `fail_if_unreachable` | bool | `false` | When `true`, an unreachable or unparseable org policy file causes PR processing to abort with an error. When `false`, failures degrade gracefully to three-tier resolution. A missing file (`404`) always degrades gracefully regardless of this setting. |

**Example:**

```toml
[policies.org_policy_source]
owner               = "my-org"
repo                = "platform-configs"
path                = "merge-warden/org-policy.toml"
fail_if_unreachable = false
```

The GitHub App must have `Contents: Read` permission on the policy repository.

See [Configure an organisation-level policy](../how-to/configure-org-policy.md) for
setup instructions and the org policy file format.

---

## `[policies.bypass_rules.*]`

Three bypass sections are available: `title_convention`, `work_items`, `size`.

Each section has:

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `enabled` | bool | `false` | Activate the bypass list. |
| `users` | array of strings | `[]` | GitHub login names that bypass this check. |

Bypass rules in the application config apply across all repositories and cannot be
overridden by per-repo configs.

---

## `[policies.tracker_profiles.<name>]`

Optional. Defines named, operator-controlled connections to non-GitHub issue trackers,
used when a repository's `.github/merge-warden.toml` sets
`[policies.pullRequests.workItem.tracker]` with a matching `profile` name and
`verify_exists = true`. See
[Configure work item validation](../how-to/configure-work-item-validation.md#verifying-the-reference-actually-resolves-verify_exists).

**This section is application-level only.** A repository or org policy file can never set
`base_url` or `auth_token_env` directly — doing so would let a repository (or anyone whose
config change merges) point Merge Warden's outbound request at an attacker-controlled host
while also naming which environment variable to send as a credential to that host, which
is strictly worse than SSRF. Repositories can only *select* a profile by name and supply
project-scoping identifiers; see
[Per-repository configuration schema — tracker](per-repo-config.md#policiespullrequestsworkitemtracker).

Each profile is tagged by `kind`. The fields required depend on the kind:

| `kind` | Fields | Description |
| :--- | :--- | :--- |
| `azure_devops` | `base_url`, `auth_token_env` | `base_url` is the Azure DevOps Services or Server URL (e.g. `https://dev.azure.com/my-collection` or an on-premises Server URL). |
| `jira` | `base_url`, `auth_token_env` | `base_url` is the Jira Cloud or Jira Server/Data Center URL (e.g. `https://my-team.atlassian.net`). See the Jira auth limitation note below. |
| `gitlab` | `base_url`, `auth_token_env` | `base_url` is `https://gitlab.com` or a self-managed GitLab URL. |
| `linear` | `auth_token_env` | No `base_url` — Linear is cloud-only and the adapter uses Linear's fixed API endpoint. |

**Jira auth limitation.** Merge Warden sends the Jira profile's token as
`Authorization: Bearer <token>`. This matches Jira Server/Data Center's
Personal Access Token auth, but **not** classic Jira Cloud REST API v3, which
requires HTTP Basic auth with an `email:api_token` pair instead — there is no
way to supply an email/username through this profile shape today. If your
`base_url` points at an `atlassian.net` (Jira Cloud) tenant, verify your token
actually authenticates against Bearer auth for your tenant before relying on
`verify_exists = true`; Jira Server/Data Center deployments are unaffected.

`auth_token_env` is the **name** of an environment variable the server process has
access to — never the credential itself. Merge Warden reads the named environment
variable's value at verification time. Consider naming these variables with a dedicated
prefix (e.g. `MERGE_WARDEN_TRACKER_*`) so a tracker credential can never be confused, by
name, with an unrelated secret such as the app's private key or webhook secret.

**`base_url` must be `https://`.** This is validated eagerly for every profile when the
server starts — not lazily the first time a repository's config names that profile. A
profile with a non-`https://` `base_url` (or any other scheme, including no scheme at
all) causes the server to log the problem and **exit without starting**, the same
fail-closed behaviour as an invalid `default_title_pattern`/`default_work_item_pattern`.
See
[Set application-level defaults — startup validation](../how-to/set-app-level-defaults.md#startup-validation-of-tracker-profiles).

**Example:**

```toml
[policies.tracker_profiles.jira_support]
kind = "jira"
base_url = "https://my-team.atlassian.net"
auth_token_env = "MERGE_WARDEN_TRACKER_JIRA_TOKEN"

[policies.tracker_profiles.ado_internal]
kind = "azure_devops"
base_url = "https://my-ado-server.internal.example.com"
auth_token_env = "MERGE_WARDEN_TRACKER_ADO_PAT"

[policies.tracker_profiles.company_linear]
kind = "linear"
auth_token_env = "MERGE_WARDEN_TRACKER_LINEAR_KEY"
```

A repository then selects one of these by name:

```toml
# .github/merge-warden.toml
[policies.pullRequests.workItem.tracker]
kind = "jira"
profile = "jira_support"
project_key = "PROJ"
```

**No GitHub App permission is required for non-GitHub trackers.** Verification against
Azure DevOps, Jira, GitLab, or Linear uses the credential named by `auth_token_env`, not
the GitHub App installation token. See
[GitHub App permissions](github-app-permissions.md).

---

## `[policies.repository_scope]`

Optional. Restricts which repositories Merge Warden actively processes, independent of
which repositories the GitHub App installation can technically access. Has no per-repo
equivalent — this is an operator-only, application-level setting.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `include_patterns` | array of strings | *(section omitted)* | Glob patterns (`*`, `?`, plus literal letters, digits, `-`, `_`, `.`) matched case-insensitively against the bare repository name. A repository must match at least one entry to be processed. An explicit empty list (`[]`) processes **no** repositories — a fail-closed "pause everything" lever. |
| `exclude_patterns` | array of strings | `[]` | Glob patterns that take precedence over `include_patterns`. A repository matching an exclude pattern is never processed, even if it also matches an include pattern. |

**Behaviour when the section is absent:** every repository the GitHub App is installed on
is processed — full backward compatibility with deployments that predate this feature.

**Example:**

```toml
[policies.repository_scope]
include_patterns = ["payments-*", "checkout", "billing-?"]
exclude_patterns = ["payments-legacy"]
```

This is evaluated as a webhook-ingress-level gate **before** the configuration resolution
chain runs — it is not one of the tiers described in
[Configuration precedence](../explanation/config-precedence.md), and a repository excluded
here cannot re-include itself via its own `.github/merge-warden.toml` (that file is never
fetched for an out-of-scope repository).

See [Configure repository scope filtering](../how-to/configure-repository-scope.md) for
worked examples and pattern syntax details.

---

## Complete example

```toml
# Optional — enable org-level policy from a central repository.
# [policies.org_policy_source]
# owner               = "my-org"
# repo                = "platform-configs"
# path                = "merge-warden/org-policy.toml"
# fail_if_unreachable = false

[policies]
enable_title_validation       = true
default_invalid_title_label   = "pr-issue: invalid-title-format"

enable_work_item_validation      = true
default_missing_work_item_label  = "pr-issue: missing-work-item"

# Bot mention prefix for label-suppression commands posted in PR comments.
# Change this if your GitHub App is installed under a different name.
# bot_mention = "@merge-warden"

# Reaction to a broken (malformed/unsupported schemaVersion) default-branch config.
# Application-level only — cannot be set per-repo or per-org.
# broken_repo_config_behaviour = "silent_fallback"  # or "notify" or "block"

[policies.pr_size_check]
enabled           = false
fail_on_oversized = false
label_prefix      = "size/"
add_comment       = true
ignore_deletions  = false

[policies.wip_check]
enforce_wip_blocking     = true
wip_label                = "WIP"
wip_title_patterns       = ["WIP", "wip:", "[wip]", "draft:", "Draft:"]
wip_description_patterns = []

[policies.pr_state_labels]
enabled        = true
draft_label    = "status: draft"
review_label   = "status: in-review"
approved_label = "status: approved"

[policies.renovate_stability]
enabled                = true
pending_stability_label = "pr-validation: pending-stability"

[policies.bypass_rules.title_convention]
enabled = false
users   = []

[policies.bypass_rules.work_items]
enabled = false
users   = []

[policies.bypass_rules.size]
enabled = false
users   = []

# Optional — tracker profiles for non-GitHub issue trackers. Only needed when a
# repository sets verify_exists = true with a non-default tracker kind. Never
# readable or settable from a repository's own .github/merge-warden.toml.
# [policies.tracker_profiles.jira_support]
# kind           = "jira"
# base_url       = "https://my-team.atlassian.net"
# auth_token_env = "MERGE_WARDEN_TRACKER_JIRA_TOKEN"

# Optional — restrict which repositories Merge Warden actively processes.
# Omit this section entirely to process every repository the GitHub App is
# installed on (the pre-existing, backward-compatible behaviour).
# [policies.repository_scope]
# include_patterns = ["payments-*", "checkout", "billing-?"]
# exclude_patterns = ["payments-legacy"]
```

---

## Related

- [Per-repository configuration schema](per-repo-config.md)
- [Configure work item validation](../how-to/configure-work-item-validation.md)
- [Set application-level defaults](../how-to/set-app-level-defaults.md)
- [Configure repository scope filtering](../how-to/configure-repository-scope.md)
- [Configuration precedence](../explanation/config-precedence.md)
- [Why there are two configuration files](../explanation/two-config-files.md)
