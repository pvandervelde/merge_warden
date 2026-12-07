---
title: "How to configure work item validation"
description: "Require pull request descriptions to reference an issue or work item."
---

# How to configure work item validation

Add the `[policies.pullRequests.workItem]` section to `.github/merge-warden.toml` in your
repository.

---

## Minimal configuration

```toml
schemaVersion = 1

[policies.pullRequests.workItem]
required = true
```

This enables work item validation using the built-in pattern. Any PR whose description does
not contain a recognised issue reference fails the check.

---

## With a failure label

```toml
[policies.pullRequests.workItem]
required = true
label_if_missing = "missing-work-item"
```

When validation fails, Merge Warden applies the label `missing-work-item` to the pull
request. The label is removed when the description is updated to include a valid reference.

---

## With a custom pattern

```toml
[policies.pullRequests.workItem]
required = true
pattern = "JIRA-\\d+"
label_if_missing = "missing-work-item"
```

Set `pattern` to any valid regular expression. The PR description must match the pattern
for the check to pass. `pattern` must be 256 bytes or shorter and must compile within a
fixed 1 MiB compiled-program size budget — both limits are fixed and cannot be raised per
repository. See [If the pattern itself is invalid](#if-the-pattern-itself-is-invalid) below.

---

## Default pattern

When `pattern` is omitted, the built-in pattern matches the following formats:

| Format | Example |
| :--- | :--- |
| Short reference | `fixes #123` |
| GH-prefix reference | `closes GH-456` |
| Full GitHub URL | `resolves https://github.com/owner/repo/issues/789` |
| Cross-repo reference | `references owner/other-repo#42` |

Supported closing keywords (case-insensitive): `fixes`, `closes`, `resolves`,
`references`, `relates to`.

---

## Verifying the reference actually resolves (`verify_exists`)

By default, the work item check is **syntactic only** — a PR description containing
`fixes #99999` passes even if issue `#99999` does not exist, is closed, or was never
created. Set `verify_exists = true` to have Merge Warden call out to an issue tracker and
confirm the referenced work item **exists and is open** before the check passes:

```toml
[policies.pullRequests.workItem]
required = true
verify_exists = true
```

This is opt-in and defaults to `false`, so existing repositories are unaffected until a
maintainer or operator turns it on. Once enabled by either this repository's config or a
higher-priority tier (application defaults, org policy), it cannot be turned back off by a
lower tier re-asserting the default — see
[Configuration precedence — verify_exists is OR, not override](../explanation/config-precedence.md#exception-verify_exists-is-or-not-override).

A reference to a **closed** work item behaves exactly like a reference that does not
resolve at all: the check fails either way. Merge Warden distinguishes the two in the PR
comment it posts, but the pass/fail outcome is the same.

### Choosing a tracker

By default, verification uses the **GitHub tracker** — the same repository the PR lives
in, via the credentials Merge Warden already holds. No extra configuration is needed:

```toml
[policies.pullRequests.workItem]
required = true
verify_exists = true
# No [policies.pullRequests.workItem.tracker] table needed — GitHub, this repository,
# is the default.
```

To verify against a work item in a **different** repository (still on GitHub), use the
`github_repository` kind:

```toml
[policies.pullRequests.workItem.tracker]
kind = "github_repository"
owner = "my-org"
repo = "tracking-repo"
```

To verify against a **non-GitHub tracker** (Azure DevOps, Jira, GitLab, or Linear), two
things are required:

1. The server operator must define a **tracker profile** in the server's own application
   configuration — never in this repository's file. See
   [Application configuration schema — tracker profiles](../reference/app-config.md#policiestracker_profilesname).
2. This repository's config selects that tracker `kind`, names the profile, and supplies
   only the project-scoping identifiers that tracker needs (which project/team within the
   connection the profile already fixes).

For example, assuming the operator has already defined a profile named `jira_support`
(see the linked reference above):

```toml
[policies.pullRequests.workItem]
required = true
pattern = "PROJ-\\d+"   # must match Jira's key format, not the GitHub-shaped default
verify_exists = true

[policies.pullRequests.workItem.tracker]
kind = "jira"
profile = "jira_support"   # must name a profile defined in the operator's application config
project_key = "PROJ"
```

Note that `pattern` is also changed in this example — see
[Tracker and pattern mismatch](#tracker-and-pattern-mismatch) below for why this is required.

The `kind`, profile-name field, and project-scoping identifier(s) differ per tracker:

| Tracker | `kind` | Project-scoping field(s) |
| :--- | :--- | :--- |
| GitHub (same repo) | `github` *(default, omit the table entirely)* | *(none)* |
| GitHub (different repo) | `github_repository` | `owner`, `repo` |
| Azure DevOps | `azure_devops` | `organization`, `project` |
| Jira | `jira` | `project_key` |
| GitLab | `gitlab` | `project_path` (e.g. `"my-group/my-project"`) |
| Linear | `linear` | `team_key` |

`github` and `github_repository` never name a `profile` — they always use Merge Warden's
own GitHub App installation credentials. Every other kind **requires** `profile`.

This repository's own config can never set a tracker connection's `base_url` or
credential — those fields do not exist on this table, and supplying either is rejected as
an unknown field. See
[ADR-007](https://github.com/pvandervelde/merge_warden/blob/master/docs/adr/ADR-007-issue-tracker-abstraction.md)
for why that split exists.

### Tracker and pattern mismatch

Selecting a non-GitHub tracker while leaving `pattern` at the built-in GitHub-shaped
default (`fixes #123`, `GH-456`, etc.) is rejected as a configuration error — that pattern
can never match a Jira key, an Azure DevOps ID, a GitLab reference, or a Linear
identifier, so `verify_exists` would always fail. Set `pattern` to something that matches
the selected tracker's own reference format (e.g. `"PROJ-\\d+"` for Jira) whenever
`tracker` is anything other than the default `github`.

### What a failed verification looks like

When `verify_exists = true`, Merge Warden posts one of five distinct PR comments
depending on why verification failed:

| Situation | Comment (summary) |
| :--- | :--- |
| Work item exists but is closed | "The referenced work item exists but is **closed**." |
| Work item does not exist / not accessible | "The referenced work item **could not be found**." |
| Tracker could not be reached (outage, timeout, rate limit) | "The configured issue tracker **could not be reached**... This may be a transient problem — try again shortly." |
| Tracker rejected the credential | "The configured issue tracker **rejected the credential**... A repository maintainer must correct the tracker credential/configuration." |
| Tracker/profile configuration itself is invalid (unknown profile, kind mismatch, invalid project-scoping identifier, or the tracker/pattern mismatch above) | "The configured work-item **tracker configuration is invalid**... A repository maintainer must correct this configuration before this check can run." |

A tracker outage fails the check — it does not pass neutrally. If outages happen often
enough to be disruptive, disable `verify_exists` for this repository (it is opt-in) rather
than leaving the check permanently blocked.

### Resolution caching and per-PR limits

Resolved references are cached in-memory for 60 seconds, so repeated webhook events for
the same PR (e.g. several fixup-commit pushes) do not re-hit the tracker for a reference
that has not changed. At most 20 distinct work-item references are verified per PR event;
any beyond that are treated as not found. Both limits are fixed and not configurable.

---

## If the pattern itself is invalid

If `pattern` (whichever tier set it — this repository's file, an org policy, or the
application default) is longer than 256 bytes or fails to compile, the work item check
does **not** fall back to the built-in pattern and does **not** pass silently. It fails
with a distinct comment, separate from the ordinary "no work item reference found"
message:

> The configured `work_item_reference_pattern` in `.github/merge-warden.toml` is invalid
> and could not be evaluated: *(reason)*. A repository maintainer must correct this
> pattern before this check can run.

To resolve it, find which configuration tier set the broken pattern (check this
repository's `.github/merge-warden.toml` first, then any org policy, then the operator's
application defaults) and fix or remove the `pattern` value there. See
[How Merge Warden works — regex pattern validation](../explanation/how-merge-warden-works.md#regex-pattern-validation)
for how this interacts with each configuration tier.

---

## Disabling work item validation

Set `required = false` to disable validation for a repository even if the application-level
defaults have it enabled.

```toml
[policies.pullRequests.workItem]
required = false
```

---

## Related

- [Full per-repo config schema](../reference/per-repo-config.md#policiespullrequestsworkitem)
- [Application configuration schema — tracker profiles](../reference/app-config.md#policiestracker_profilesname)
- [Configuration precedence — verify_exists is OR, not override](../explanation/config-precedence.md#exception-verify_exists-is-or-not-override)
- [GitHub App permissions](../reference/github-app-permissions.md)
- [Configure issue metadata propagation](configure-issue-propagation.md)
- [Configure bypass rules](configure-bypass-rules.md)
- [How Merge Warden works — regex pattern validation](../explanation/how-merge-warden-works.md#regex-pattern-validation)
