---
"merge_warden_core": minor
"merge_warden_server": minor
"merge_warden_cli": minor
---

Added opt-in live verification of work-item references, and support for verifying
against issue trackers other than GitHub.

**What changed for repository maintainers:** a new field,
`verify_exists`, on `[policies.pullRequests.workItem]` in `.github/merge-warden.toml`.
It defaults to `false`, which preserves today's behaviour exactly — the work-item check
still passes on any PR description matching `pattern`, regardless of whether the
reference resolves to anything real. Setting `verify_exists = true` makes Merge Warden
call out to the configured issue tracker and confirm the referenced work item **exists
and is open** before the check passes. A reference to a closed work item fails the check
exactly like a reference that does not exist at all; a tracker outage also fails the
check (closed, not neutral), with a message distinct from both "not found" and "closed"
so the difference is visible in the PR comment.

**Five trackers are now supported:** GitHub (the zero-config default — verifies against
the PR's own repository, or another repository via `tracker = { kind =
"github_repository", owner = ..., repo = ... }`, using the existing installation
credential), Azure DevOps, Jira, GitLab, and Linear. Selecting a non-GitHub tracker is a
two-step process by design: the server operator first defines a named "tracker profile"
(connection URL and credential) in the server's own application configuration — never in
a repository's file — and a repository then selects that profile by name and supplies
only project-scoping identifiers (e.g. a Jira `project_key` or a GitLab `project_path`).
This split keeps a repository's config from ever being able to point Merge Warden's
outbound requests at an arbitrary host while also naming which credential to send it.

Resolved references are cached in-memory for 60 seconds to avoid re-querying the tracker
on repeated webhook events for the same PR, and at most 20 distinct references are
verified per PR event.

**What changed for operators:** a new, optional `[policies.tracker_profiles.<name>]`
section in the application configuration file (`MERGE_WARDEN_CONFIG_FILE`), used only when
a repository opts into a non-GitHub tracker. Every profile's `base_url` is validated as
`https://`-only at server startup — a malformed profile now prevents the server from
starting, the same fail-closed treatment already applied to invalid default title/work-item
patterns.

Both `verify_exists` and `tracker` are purely additive: every existing field on
`[policies.pullRequests.workItem]` and every existing `ApplicationDefaults` field keeps
its previous shape and default, so no existing `.github/merge-warden.toml` or application
config file requires any change. There is no migration step — repositories and operators
that do nothing keep today's syntactic-only work-item check.

See [ADR-007](../docs/adr/ADR-007-issue-tracker-abstraction.md) and
[Configure work item validation](../docs/user/how-to/configure-work-item-validation.md)
for the full design rationale and setup instructions.
