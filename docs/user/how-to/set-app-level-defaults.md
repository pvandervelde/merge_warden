---
title: "How to set application-level policy defaults"
description: "Configure default policies that apply to all repositories processed by a Merge Warden server instance."
---

# How to set application-level policy defaults

Merge Warden supports two configuration files with different scopes:

| File | Scope | Who controls it |
| :--- | :--- | :--- |
| `MERGE_WARDEN_CONFIG_FILE` | All repositories on this server instance | Operator (platform team) |
| `.github/merge-warden.toml` | One specific repository | Repository maintainer |

This guide covers the application-level file. For the per-repository file, see
[Per-repository configuration schema](../reference/per-repo-config.md).

---

## Creating the application config file

Copy `samples/app-config.sample.toml` as a starting point:

```bash
cp samples/app-config.sample.toml /etc/merge-warden/app-config.toml
```

Edit it to match your organisation's defaults. The full schema is documented in
[Application configuration schema](../reference/app-config.md).

---

## Supplying the file to the server

### Docker

Mount the file into the container and set `MERGE_WARDEN_CONFIG_FILE`:

```bash
docker run --rm \
  -e MERGE_WARDEN_GITHUB_APP_ID=12345 \
  -e MERGE_WARDEN_GITHUB_APP_PRIVATE_KEY="$(cat private-key.pem)" \
  -e GITHUB_WEBHOOK_SECRET=supersecret \
  -e MERGE_WARDEN_CONFIG_FILE=/etc/merge-warden/app-config.toml \
  -v /etc/merge-warden:/etc/merge-warden:ro \
  -p 3000:3000 \
  ghcr.io/pvandervelde/merge-warden-server:latest
```

### Azure Container Apps

See the environment variable section in
[Deploy on Azure Container Apps](deploy-on-azure.md). Store the config file content as
a Key Vault secret and mount it as a volume, then set `MERGE_WARDEN_CONFIG_FILE`.

### AWS ECS

Mount the config file from S3 (via a init container) or EFS, then set
`MERGE_WARDEN_CONFIG_FILE` in the task definition's environment section.

---

## Field name differences

The application config uses `ApplicationDefaults` field names, which differ from the
per-repository config. The most common ones:

| Application config field | Per-repo equivalent | Purpose |
| :--- | :--- | :--- |
| `enable_title_validation` | `required` (under `prTitle`) | Enable title validation |
| `default_title_pattern` | `pattern` (under `prTitle`) | Title regex |
| `default_invalid_title_label` | `label_if_missing` (under `prTitle`) | Label when title invalid |
| `enable_work_item_validation` | `required` (under `workItem`) | Enable work item validation |
| `default_work_item_pattern` | `pattern` (under `workItem`) | Work item reference regex |
| `default_missing_work_item_label` | `label_if_missing` (under `workItem`) | Label when work item missing |

For the complete field list, see [Application configuration schema](../reference/app-config.md).

---

## Startup validation of default patterns

`default_title_pattern` and `default_work_item_pattern` are validated when the server
starts, before it accepts any connections — not lazily the first time a pull request is
evaluated. Validation checks two things, both fixed and not configurable:

- The pattern is **256 bytes or shorter**.
- The pattern **compiles** within a fixed 1 MiB compiled-program size budget.

**If either default pattern fails validation, the server logs the problem and exits
immediately instead of starting.** This is a deliberate behaviour change: an operator-level
default pattern that cannot be evaluated must not be allowed to silently run with title or
work-item validation disabled for every repository on the instance. The startup log line
looks like one of:

```text
Invalid default_title_pattern: pattern length 310 exceeds the maximum of 256 characters
Invalid default_work_item_pattern: pattern failed to compile: <regex syntax/size-limit detail>
```

To recover, fix the offending pattern in the file pointed to by `MERGE_WARDEN_CONFIG_FILE`
(or remove the field entirely to fall back to the compiled-in default) and restart the
server.

This check only applies to `default_title_pattern`/`default_work_item_pattern` in the
application config. A per-repository `pattern` in `.github/merge-warden.toml`, or a
`title_pattern`/`work_item_reference_pattern` in an org policy file, is validated
separately and does **not** stop the server — see
[How Merge Warden works — regex pattern validation](../explanation/how-merge-warden-works.md#regex-pattern-validation)
for how those failures are handled instead.

---

## Startup validation of tracker profiles

If you define any `[policies.tracker_profiles.<name>]` entries (operator-defined
connections to Azure DevOps, Jira, GitLab, or Linear — see
[Application configuration schema — tracker profiles](../reference/app-config.md#policiestracker_profilesname)),
each profile's `base_url` (where applicable) is validated at server startup, the same
fail-fast treatment as `default_title_pattern`/`default_work_item_pattern` above:

- `base_url` **must** be an `https://` URL. `linear` profiles have no `base_url` field and
  are always valid in this respect.

**If any profile fails this check, the server logs the problem, naming the profile, and
exits immediately instead of starting:**

```text
Invalid tracker profile: profile "ado_internal": issue tracker configuration is invalid: tracker profile base_url must start with "https://", got: "http://my-ado-server.internal.example.com"
```

To recover, fix the offending profile's `base_url` in the file pointed to by
`MERGE_WARDEN_CONFIG_FILE` and restart the server. This check runs once at startup, over
every entry in `tracker_profiles`, not just the first malformed one encountered —
correcting one profile may still leave the server failing to start if another profile is
also misconfigured.

This check only validates the connection (`base_url`); it does not validate that any
repository referencing a given profile name by `profile` actually exists yet — an unknown
or mismatched `profile` reference in a repository's own `.github/merge-warden.toml` is a
separate, per-repository configuration error (see
[Per-repository configuration schema — tracker](../reference/per-repo-config.md#policiespullrequestsworkitemtracker)).

---

## Choosing a broken default-branch config policy

If a repository's `.github/merge-warden.toml` on its **default branch** becomes malformed
or specifies an unsupported `schemaVersion`, Merge Warden falls back to application
defaults for that repository on every PR. By default this fallback is silent — set
`broken_repo_config_behaviour` under `[policies]` if you want it surfaced or enforced:

```toml
[policies]
broken_repo_config_behaviour = "silent_fallback"  # or "notify" or "block"
```

- **`silent_fallback`** (default) — no PR comment, check conclusion unchanged. Choose this
  if you'd rather rely solely on the `config_load_failures_total` metric (see
  [HTTP endpoints reference](../reference/http-endpoints.md#get-metrics--prometheus-metrics))
  and don't want PR authors to see operator-internal config problems.
- **`notify`** — posts a PR comment explaining the default-branch config is broken and that
  defaults are in effect, without blocking. Choose this for most deployments: it gives
  contributors (who may not realise the repository's own config, not theirs, is at fault)
  visibility without stopping their work.
- **`block`** — posts the same comment and forces the check conclusion to `failure`. Choose
  this only if a broken default-branch config represents a policy gap you are not willing to
  run with even temporarily — for example, a repository where title/work-item validation is
  mandatory and must never silently fall back to disabled defaults.

This setting is **application-level only** — it cannot be set or overridden by a
repository's own `.github/merge-warden.toml` or by an org policy file. A transient fetch
failure or a config file that is simply absent is never treated as "broken" and never
triggers a notice, under any value of this setting.

See [`broken_repo_config_behaviour`](../reference/app-config.md#broken_repo_config_behaviour)
for the full field reference.

---

## Precedence

When both files set the same policy, the per-repository file takes precedence:

```
per-repo .github/merge-warden.toml  (highest priority)
    ↓ overrides
MERGE_WARDEN_CONFIG_FILE             (application defaults)
    ↓ overrides
Compiled-in defaults                 (lowest priority, always present)
```

See [Configuration precedence](../explanation/config-precedence.md) for a detailed
explanation.

---

## If no config file is provided

When `MERGE_WARDEN_CONFIG_FILE` is unset, compiled-in defaults apply. With compiled-in
defaults, title and work item validation are both **disabled** — the server runs but
enforces no policies until repositories provide their own `.github/merge-warden.toml`.

---

## Related

- [Application configuration schema](../reference/app-config.md)
- [Configure work item validation](configure-work-item-validation.md)
- [Configuration precedence](../explanation/config-precedence.md)
- [Why there are two configuration files](../explanation/two-config-files.md)
