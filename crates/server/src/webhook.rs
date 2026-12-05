// See docs/spec/interfaces/server-ingress.md    — AppState
// See docs/spec/interfaces/developer-platforms-sdk.md — MergeWardenWebhookHandler
// See docs/spec/design/containerisation.md       — HTTP routes

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use github_bot_sdk::{
    auth::{GitHubAppId, InstallationId, PrivateKey, SecretProvider},
    client::{GitHubClient, InstallationClient},
    error::SecretError,
    events::{EventEnvelope, EventProcessor, ProcessorConfig},
    webhook::{WebhookHandler, WebhookReceiver, WebhookRequest},
};
use merge_warden_core::{
    config::{
        is_repository_in_scope, resolve_pull_request_config, ApplicationDefaults,
        CurrentPullRequestValidationConfiguration,
    },
    errors::ConfigLoadError,
    MergeWarden,
};
use merge_warden_developer_platforms::github::GitHubProvider;
use merge_warden_developer_platforms::PullRequestProvider as _;
use merge_warden_issue_trackers::{github::GitHubAdapter, IssueTrackerProvider};
use tokio::sync::mpsc;
use tracing::{debug, error, info, instrument, warn};

use crate::errors::ServerError;

#[cfg(test)]
#[path = "webhook_tests.rs"]
mod tests;

// ---------------------------------------------------------------------------
// WebhookSecretProvider
// ---------------------------------------------------------------------------

/// [`SecretProvider`] backed by a webhook secret already loaded at startup.
///
/// The [`WebhookReceiver`] uses this only for HMAC-SHA256 signature validation.
/// The `get_private_key` and `get_app_id` methods are not called in this path.
struct WebhookSecretProvider {
    /// The webhook signing secret used for HMAC-SHA256 validation.
    ///
    /// Stored as a plain `String` (not `SecretString`) because:
    /// 1. This struct is private and never derived `Debug`, so the value
    ///    cannot leak into log output inadvertently.
    /// 2. The SDK's `SecretProvider::get_webhook_secret` returns `String`,
    ///    so a `SecretString` would need to be exposed immediately anyway.
    /// 3. The struct is short-lived: created once at startup and then moved
    ///    into `Arc<dyn SecretProvider>` inside `WebhookReceiver`.
    webhook_secret: String,
}

#[async_trait]
impl SecretProvider for WebhookSecretProvider {
    async fn get_private_key(&self) -> Result<PrivateKey, SecretError> {
        // Not invoked by SignatureValidator.
        Err(SecretError::NotFound {
            key: "private_key".to_string(),
        })
    }

    async fn get_app_id(&self) -> Result<GitHubAppId, SecretError> {
        // Not invoked by SignatureValidator.
        Err(SecretError::NotFound {
            key: "app_id".to_string(),
        })
    }

    async fn get_webhook_secret(&self) -> Result<String, SecretError> {
        Ok(self.webhook_secret.clone())
    }

    fn cache_duration(&self) -> chrono::Duration {
        chrono::Duration::hours(1)
    }
}

// ---------------------------------------------------------------------------
// AppState
// ---------------------------------------------------------------------------

/// Shared state threaded through the Axum router and the event-processor task.
///
/// Constructed once in `main()` from [`crate::config::ServerSecrets`] and
/// [`crate::config::ServerConfig`] and then wrapped in `Arc` before passing
/// to [`build_router`].
///
/// See docs/spec/interfaces/server-ingress.md — `AppState`
pub struct AppState {
    /// SDK webhook receiver: validates HMAC signatures and dispatches validated
    /// events to registered [`WebhookHandler`]s asynchronously (fire-and-forget).
    ///
    /// `None` in queue mode — the server does not receive GitHub webhooks in that
    /// mode; a separate service owns reception and enqueueing.
    pub receiver: Option<WebhookReceiver>,
    /// GitHub App client for creating installation-scoped API clients.
    ///
    /// `Clone` is cheap — it shares `Arc<dyn AuthenticationProvider>` internally.
    pub github_client: GitHubClient,
    /// Application policy defaults loaded from configuration.
    pub policies: ApplicationDefaults,
    /// Metric recording handles. Always present; recording is a no-op sink
    /// when neither OTLP nor Prometheus export is configured.
    ///
    /// See `crate::metrics`.
    pub metrics: crate::metrics::Metrics,
    /// Effective metrics configuration. Primarily consulted by
    /// [`build_router`] / [`build_queue_router`] to decide whether `GET
    /// /metrics` should be registered.
    pub metrics_config: crate::metrics::MetricsConfig,
    /// Effective health-check configuration (basic vs. full dependency probing).
    ///
    /// See `crate::health`.
    pub health_check_config: crate::health::HealthCheckConfig,
    /// Queue client, present only in queue mode. Used by the health check to
    /// probe queue connectivity/depth in "full" mode. `None` in webhook mode.
    pub queue_client: Option<Arc<dyn queue_runtime::QueueClient>>,
    /// Queue name paired with `queue_client`. `None` in webhook mode.
    ///
    /// Not read anywhere yet: today, the health check's `queue` component
    /// (see `crate::health::queue_health`) only reports whether a queue
    /// client was constructed at startup, not a depth broken down by queue
    /// name. Kept in `AppState` for a future depth-metric label
    /// (`ingress.queue.depth` per-queue-name) once `queue-runtime` exposes a
    /// depth-query API — see `crate::metrics::Metrics::set_queue_depth`.
    #[allow(dead_code)]
    pub queue_name: Option<queue_runtime::QueueName>,
}

// ---------------------------------------------------------------------------
// MergeWardenWebhookHandler
// ---------------------------------------------------------------------------

/// Dispatches validated GitHub webhook events into the Merge Warden processing
/// pipeline.
///
/// Registered on [`WebhookReceiver`] during startup. Implements the SDK's
/// [`WebhookHandler`] trait, which fires the handler asynchronously after the
/// HTTP response is sent to GitHub, satisfying GitHub's 10-second timeout.
///
/// See docs/spec/interfaces/developer-platforms-sdk.md — `MergeWardenWebhookHandler`
pub struct MergeWardenWebhookHandler {
    /// GitHub App client. `Clone` is cheap (Arc-backed internally).
    github_client: GitHubClient,
    /// Policy defaults used when no per-repo config file is found.
    policies: ApplicationDefaults,
    /// Metric recording handles threaded into every [`MergeWarden`] instance
    /// this handler constructs. Defaults to an inert, no-op-observable sink
    /// (see [`crate::metrics::Metrics`]'s `Default` impl) so existing callers
    /// that only need [`MergeWardenWebhookHandler::new`]'s original two
    /// parameters keep working; [`Self::with_metrics`] attaches the real
    /// instance built at startup.
    metrics: crate::metrics::Metrics,
}

/// Builds the GitHub-backed [`IssueTrackerProvider`] handed to
/// [`MergeWarden::with_github_tracker_provider`] for `(owner, repo)`,
/// reusing the given installation-scoped `installation_client`.
///
/// Centralises the one construction site duplicated across
/// [`MergeWardenWebhookHandler::handle_pull_request`] (called once) and
/// [`MergeWardenWebhookHandler::handle_status_event`] (called once per PR
/// re-evaluated in its loop) — both need a fresh [`GitHubAdapter`] wired to
/// the same credential already powering their [`GitHubProvider`].
fn build_github_tracker_provider(
    installation_client: InstallationClient,
    owner: &str,
    repo: &str,
) -> Box<dyn IssueTrackerProvider> {
    Box::new(GitHubAdapter::new(installation_client, owner, repo))
}

impl MergeWardenWebhookHandler {
    /// Creates a new handler from the given client and policy defaults.
    pub fn new(github_client: GitHubClient, policies: ApplicationDefaults) -> Self {
        MergeWardenWebhookHandler {
            github_client,
            policies,
            metrics: crate::metrics::Metrics::default(),
        }
    }

    /// Attaches real metric-recording instruments to this handler (builder
    /// pattern). Every [`MergeWarden`] instance subsequently constructed by
    /// [`Self::handle_pull_request`] / [`Self::handle_status_event`] records
    /// `pr.validation.duration_ms` and `pr.bypass.activations_total` through
    /// `metrics`.
    pub fn with_metrics(mut self, metrics: crate::metrics::Metrics) -> Self {
        self.metrics = metrics;
        self
    }

    /// Processes a `pull_request` webhook event.
    ///
    /// Validates the action, extracts PR metadata, builds a per-installation
    /// GitHub client, loads the repo-level config, and delegates to
    /// [`MergeWarden::process_pull_request`].
    pub async fn handle_pull_request(&self, envelope: &EventEnvelope) -> Result<(), ServerError> {
        let action = envelope.payload.raw()["action"].as_str().unwrap_or("");
        // For pull_request_review events (action = "submitted"/"dismissed") the
        // review approval state may have changed, so we always re-evaluate.
        // For pull_request events we only process the subset of actions that
        // indicate a meaningful state change.
        if envelope.event_type == "pull_request" {
            match action {
                "opened" | "edited" | "ready_for_review" | "converted_to_draft" | "reopened"
                | "unlocked" | "synchronize" => {}
                _ => {
                    info!(action, "Pull request action does not require processing");
                    return Ok(());
                }
            }
        }

        let pr_number = envelope
            .entity_id
            .as_deref()
            .and_then(|id| id.parse::<u32>().ok())
            .or_else(|| {
                envelope.payload.raw()["pull_request"]["number"]
                    .as_u64()
                    .map(|n| n as u32)
            });

        let pr_number = match pr_number {
            Some(n) => n,
            None => {
                error!(
                    repository = envelope.repository.full_name.as_str(),
                    "Webhook payload missing pull request number"
                );
                return Err(ServerError::ProcessingError(
                    "Missing pull request number in webhook payload".to_string(),
                ));
            }
        };

        let installation_id = match envelope.payload.raw()["installation"]["id"].as_u64() {
            Some(id) => id,
            None => {
                error!(
                    repository = envelope.repository.full_name.as_str(),
                    pull_request = pr_number,
                    "Webhook payload missing installation ID"
                );
                return Err(ServerError::ProcessingError(
                    "Missing installation ID in webhook payload".to_string(),
                ));
            }
        };

        let repo_owner = &envelope.repository.owner.login;
        let repo_name = &envelope.repository.name;

        info!(
            repository_owner = repo_owner.as_str(),
            repository = repo_name.as_str(),
            pull_request = pr_number,
            action,
            "Processing pull request"
        );

        let installation_client = self
            .github_client
            .installation_by_id(InstallationId::new(installation_id))
            .await
            .map_err(|e| {
                error!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    pull_request = pr_number,
                    error = %e,
                    "Failed to create installation client"
                );
                ServerError::AuthError(format!("Failed to create installation client: {}", e))
            })?;

        // Clone the installation client before it is consumed by
        // `GitHubProvider::new`, so the same installation-scoped credential
        // can also back the GitHub issue-tracker provider below. The clone
        // is cheap: `InstallationClient` wraps an `Arc<GitHubClient>`.
        let tracker_installation_client = installation_client.clone();

        let provider = GitHubProvider::new(installation_client);
        // Clone the provider before moving it into MergeWarden, so the same
        // installation-scoped client can also serve as the IssueMetadataProvider.
        // The clone is cheap: InstallationClient wraps an Arc<GitHubClient>.
        let issue_provider = provider.clone();

        let merge_warden_config_path = ".github/merge-warden.toml";

        let config_metrics_recorder =
            crate::metrics::CoreMetricsRecorder::new(self.metrics.clone());
        let validation_config = match resolve_pull_request_config(
            repo_owner,
            repo_name,
            merge_warden_config_path,
            &provider,
            &self.policies,
            Some(&provider),
            &config_metrics_recorder,
        )
        .await
        {
            Ok(config) => {
                info!(
                    "Loaded merge-warden config from {}",
                    merge_warden_config_path
                );
                config
            }
            Err(ConfigLoadError::OrgPolicyUnavailable(ref msg)) => {
                error!(
                    merge_warden_config_path,
                    org_policy_error = msg.as_str(),
                    "Org policy unreachable and fail_if_unreachable = true; aborting PR processing"
                );
                return Err(ServerError::ProcessingError(format!(
                    "Org policy unavailable: {}",
                    msg
                )));
            }
            Err(e) => {
                warn!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    config_path = merge_warden_config_path,
                    error = %e,
                    "Failed to resolve PR config; using compiled-in defaults"
                );
                CurrentPullRequestValidationConfiguration::from_app_defaults(&self.policies)
            }
        };

        let github_tracker_provider =
            build_github_tracker_provider(tracker_installation_client, repo_owner, repo_name);

        let warden = MergeWarden::with_config(provider, validation_config)
            .with_issue_provider(Box::new(issue_provider))
            .with_github_tracker_provider(github_tracker_provider)
            .with_metrics_recorder(Arc::new(crate::metrics::CoreMetricsRecorder::new(
                self.metrics.clone(),
            )));

        warden
            .process_pull_request(repo_owner, repo_name, pr_number.into())
            .await
            .map_err(|e| {
                error!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    pull_request = pr_number,
                    error = %e,
                    "Failed to process pull request"
                );
                ServerError::ProcessingError(format!("Failed to process pull request: {}", e))
            })?;

        info!(
            repository_owner = repo_owner.as_str(),
            repository = repo_name.as_str(),
            pull_request = pr_number,
            "Pull request processing completed"
        );

        Ok(())
    }

    /// Processes a `status` webhook event.
    ///
    /// When a commit status changes (e.g. `renovate/stability-days` transitions
    /// from `pending` → `success`), GitHub fires a `status` event. This handler:
    ///
    /// 1. Ignores events whose `context` is not `renovate/stability-days`.
    /// 2. Resolves the installation client from the payload `installation.id`.
    /// 3. Calls [`merge_warden_developer_platforms::PullRequestProvider::find_pull_requests_for_commit`]
    ///    to discover all open PRs whose HEAD points at the updated SHA.
    /// 4. For each PR, loads its config and re-runs
    ///    [`MergeWarden::process_pull_request`] so the stability label is
    ///    applied or removed as appropriate.
    ///
    /// Errors for individual PRs are logged at `warn` and do not abort
    /// processing of remaining PRs.
    pub async fn handle_status_event(&self, envelope: &EventEnvelope) -> Result<(), ServerError> {
        let payload = envelope.payload.raw();

        let context = payload["context"].as_str().unwrap_or("");
        if context != merge_warden_core::config::RENOVATE_STABILITY_CHECK_CONTEXT {
            debug!(
                context = %context,
                "Ignoring status event with non-renovate context"
            );
            return Ok(());
        }

        let sha = match payload["sha"].as_str() {
            Some(s) => s.to_string(),
            None => {
                error!("Status event payload missing 'sha' field");
                return Err(ServerError::ProcessingError(
                    "Missing sha in status payload".to_string(),
                ));
            }
        };

        let installation_id = match payload["installation"]["id"].as_u64() {
            Some(id) => id,
            None => {
                error!("Status event payload missing 'installation.id' field");
                return Err(ServerError::ProcessingError(
                    "Missing installation ID in status payload".to_string(),
                ));
            }
        };

        let repo_owner = &envelope.repository.owner.login;
        let repo_name = &envelope.repository.name;

        info!(
            repository_owner = repo_owner.as_str(),
            repository = repo_name.as_str(),
            sha = %sha,
            context = %context,
            "Processing renovate stability status event"
        );

        let installation_client = self
            .github_client
            .installation_by_id(InstallationId::new(installation_id))
            .await
            .map_err(|e| {
                error!(error = %e, "Failed to create installation client for status event");
                ServerError::AuthError(format!("Failed to create installation client: {e}"))
            })?;

        // Clone the installation client before it is consumed by
        // `GitHubProvider::new`, so the same installation-scoped credential
        // can also back the GitHub issue-tracker provider constructed below.
        // The clone is cheap: `InstallationClient` wraps an `Arc<GitHubClient>`.
        let tracker_installation_client = installation_client.clone();

        let provider = GitHubProvider::new(installation_client);

        let pr_numbers = provider
            .find_pull_requests_for_commit(repo_owner, repo_name, &sha)
            .await
            .map_err(|e| {
                error!(error = %e, "Failed to find PRs for commit SHA");
                ServerError::ProcessingError(format!("Failed to find PRs for commit: {e}"))
            })?;

        if pr_numbers.is_empty() {
            debug!(
                repository_owner = repo_owner.as_str(),
                repository = repo_name.as_str(),
                sha = %sha,
                "No open PRs found for commit SHA — nothing to do"
            );
            return Ok(());
        }

        let merge_warden_config_path = ".github/merge-warden.toml";

        // All PRs in the loop share the same repository, so the config is
        // identical for each.  Load it once before entering the loop to avoid
        // redundant API calls (including the org-policy fetch).
        let config_metrics_recorder =
            crate::metrics::CoreMetricsRecorder::new(self.metrics.clone());
        let validation_config = match resolve_pull_request_config(
            repo_owner,
            repo_name,
            merge_warden_config_path,
            &provider,
            &self.policies,
            Some(&provider),
            &config_metrics_recorder,
        )
        .await
        {
            Ok(config) => config,
            Err(ConfigLoadError::OrgPolicyUnavailable(ref msg)) => {
                warn!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    org_policy_error = msg.as_str(),
                    "Org policy unreachable during status event processing; using defaults"
                );
                CurrentPullRequestValidationConfiguration::from_app_defaults(&self.policies)
            }
            Err(e) => {
                warn!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    config_path = merge_warden_config_path,
                    error = %e,
                    "Failed to resolve config during status event; using defaults"
                );
                CurrentPullRequestValidationConfiguration::from_app_defaults(&self.policies)
            }
        };

        for pr_number in pr_numbers {
            let issue_provider = provider.clone();
            let github_tracker_provider = build_github_tracker_provider(
                tracker_installation_client.clone(),
                repo_owner,
                repo_name,
            );

            let warden = MergeWarden::with_config(provider.clone(), validation_config.clone())
                .with_issue_provider(Box::new(issue_provider))
                .with_github_tracker_provider(github_tracker_provider)
                .with_metrics_recorder(Arc::new(crate::metrics::CoreMetricsRecorder::new(
                    self.metrics.clone(),
                )));

            if let Err(e) = warden
                .process_pull_request(repo_owner, repo_name, pr_number)
                .await
            {
                warn!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    pull_request = pr_number,
                    error = %e,
                    "Failed to process PR during status event"
                );
            } else {
                info!(
                    repository_owner = repo_owner.as_str(),
                    repository = repo_name.as_str(),
                    pull_request = pr_number,
                    "PR re-evaluated after renovate stability status change"
                );
            }
        }

        Ok(())
    }
}

#[async_trait]
impl WebhookHandler for MergeWardenWebhookHandler {
    async fn handle_event(
        &self,
        envelope: &EventEnvelope,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // FR-009: Repository Scope Filtering.
        //
        // Extracted from the RAW webhook JSON body (`envelope.payload.raw()`),
        // not the SDK-populated `envelope.repository.name` structured field —
        // the scope gate is defined as inspecting the wire payload before any
        // SDK interpretation of it. See docs/spec/architecture/event-processing.md
        // ("Repository Scope Filtering").
        let raw_repo_name = envelope.payload.raw()["repository"]["name"].as_str();
        let repo_name = match raw_repo_name {
            Some(name) if !name.is_empty() => name,
            _ => {
                warn!(
                    repo_name = ?raw_repo_name,
                    event_type = %envelope.event_type,
                    delivery_id = ?envelope.metadata.delivery_id,
                    "repository name unparseable in webhook payload; skipping"
                );
                return Ok(());
            }
        };

        if !is_repository_in_scope(&self.policies.repository_scope, repo_name) {
            info!(
                repo_name,
                event_type = %envelope.event_type,
                delivery_id = ?envelope.metadata.delivery_id,
                "repository not in configured scope; skipping"
            );
            return Ok(());
        }

        if envelope.event_type == "status" {
            return self
                .handle_status_event(envelope)
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>);
        }

        if envelope.event_type != "pull_request" && envelope.event_type != "pull_request_review" {
            debug!(event_type = %envelope.event_type, "Ignoring non-pull-request event");
            return Ok(());
        }

        self.handle_pull_request(envelope)
            .await
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)
    }
}

// ---------------------------------------------------------------------------
// ChannelForwardingHandler
// ---------------------------------------------------------------------------

/// [`WebhookHandler`] for webhook mode.
///
/// Forwards validated [`EventEnvelope`]s into an in-process `mpsc` channel so
/// the shared [`crate::ingress::run_event_processor`] loop can process them
/// through [`crate::ingress::WebhookIngress`].
///
/// The channel capacity provides back-pressure: if the processing loop falls
/// behind, sends will yield until a slot is available.
pub(crate) struct ChannelForwardingHandler {
    sender: mpsc::Sender<crate::ingress::EventEnvelope>,
}

#[async_trait]
impl WebhookHandler for ChannelForwardingHandler {
    async fn handle_event(
        &self,
        envelope: &EventEnvelope,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.sender
            .send(envelope.clone())
            .await
            .map_err(|e| format!("Failed to forward event to processing channel: {e}").into())
    }
}

// ---------------------------------------------------------------------------
// HTTP route handlers
// ---------------------------------------------------------------------------

/// `POST /api/github/webhook` — receives a raw GitHub webhook POST.
///
/// The SDK [`WebhookReceiver`] validates the HMAC-SHA256 signature and
/// dispatches the event asynchronously. Only active in webhook mode;
/// not registered in queue mode.
///
/// # Responses
/// - `202 Accepted` — event accepted for processing.
/// - `400 Bad Request` — missing required headers or malformed body.
/// - `401 Unauthorized` — HMAC signature validation failed.
/// - `500 Internal Server Error` — unexpected processing error.
///
/// See docs/spec/design/containerisation.md — HTTP routes
#[instrument(
    skip(state, headers, body),
    fields(event_type = tracing::field::Empty, delivery_id = tracing::field::Empty)
)]
pub async fn handle_webhook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    debug!("Received webhook POST");

    // SAFETY: `handle_webhook` is only reachable via `build_router`, which is
    // only called in webhook mode where `state.receiver` is always `Some`.
    let receiver = state
        .receiver
        .as_ref()
        .expect("receiver is Some in webhook mode");

    let header_map: HashMap<String, String> = headers
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|v| (k.as_str().to_lowercase(), v.to_string()))
        })
        .collect();

    // Record the two fields declared on `#[instrument]` above now that the
    // headers have been parsed, so this span carries the same event-type /
    // delivery-id correlation identifiers already used in structured logs
    // elsewhere (see docs/spec/operations/monitoring.md's "Structured Log
    // Fields" table). Both are attacker-influenced but pre-signature-
    // validation-adjacent header values, so they are recorded as-is (bounded
    // by HTTP header size limits) rather than sanitised further — this
    // matches the existing `event_type` label already used unsanitised on
    // the `ingress.webhook.requests_total` metric.
    let span = tracing::Span::current();
    if let Some(event_type) = header_map.get("x-github-event") {
        span.record("event_type", event_type.as_str());
    }
    if let Some(delivery_id) = header_map.get("x-github-delivery") {
        span.record("delivery_id", delivery_id.as_str());
    }

    let request = WebhookRequest::new(header_map, body);
    let response = receiver.receive_webhook(request).await;

    match response.status_code() {
        200 => (StatusCode::ACCEPTED, response.message().to_string()),
        401 => (StatusCode::UNAUTHORIZED, response.message().to_string()),
        500 => (
            StatusCode::INTERNAL_SERVER_ERROR,
            response.message().to_string(),
        ),
        _ => (StatusCode::BAD_REQUEST, response.message().to_string()),
    }
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// Builds the Axum [`Router`] for **webhook mode**.
///
/// Routes:
/// - `GET  /health`               → [`crate::health::health_check_handler`]
/// - `POST /api/github/webhook`   → [`handle_webhook`]
/// - `GET  /metrics`               → [`crate::metrics::metrics_handler`] — registered
///   only when `state.metrics_config.prometheus_enabled` is `true`.
///
/// See docs/spec/design/containerisation.md — HTTP routes
pub fn build_router(state: Arc<AppState>) -> Router {
    let router = Router::new()
        .route("/health", get(crate::health::health_check_handler))
        .route("/api/github/webhook", post(handle_webhook));
    let router = with_metrics_route(router, &state);

    router.with_state(state)
}

/// Builds the Axum [`Router`] for **queue mode**.
///
/// Only the health-check route (and, when enabled, the metrics route) is
/// registered — merge-warden in queue mode is a pure queue consumer and does
/// not receive GitHub webhook POSTs.
///
/// Routes:
/// - `GET /health` → [`crate::health::health_check_handler`]
/// - `GET /metrics` → [`crate::metrics::metrics_handler`] — registered only
///   when `state.metrics_config.prometheus_enabled` is `true`.
///
/// See docs/spec/design/containerisation.md — HTTP routes
pub fn build_queue_router(state: Arc<AppState>) -> Router {
    let router = Router::new().route("/health", get(crate::health::health_check_handler));
    let router = with_metrics_route(router, &state);

    router.with_state(state)
}

/// Registers `GET /metrics` on `router` when `state.metrics_config.prometheus_enabled`
/// is `true`; returns `router` unchanged otherwise.
///
/// Shared by [`build_router`] and [`build_queue_router`] — both modes expose
/// the same conditional Prometheus scrape endpoint on top of otherwise
/// different route sets.
fn with_metrics_route(router: Router<Arc<AppState>>, state: &AppState) -> Router<Arc<AppState>> {
    if state.metrics_config.prometheus_enabled {
        router.route("/metrics", get(crate::metrics::metrics_handler))
    } else {
        router
    }
}

// ---------------------------------------------------------------------------
// Startup helpers
// ---------------------------------------------------------------------------

/// Builds the [`WebhookReceiver`] for webhook mode.
///
/// Registers a [`ChannelForwardingHandler`] that pushes validated
/// [`EventEnvelope`]s into an in-process `mpsc` channel (capacity 64).
/// The returned `Receiver` end is handed to [`crate::ingress::WebhookIngress`]
/// running inside the shared `run_event_processor` loop.
///
/// The SDK [`WebhookReceiver`] performs HMAC-SHA256 signature validation before
/// calling the handler.
///
/// Only called in webhook mode. Queue mode has no webhook receiver.
pub async fn build_webhook_receiver(
    webhook_secret: &str,
) -> (
    WebhookReceiver,
    mpsc::Receiver<crate::ingress::EventEnvelope>,
) {
    let secret_provider = Arc::new(WebhookSecretProvider {
        webhook_secret: webhook_secret.to_string(),
    });
    let processor = EventProcessor::new(ProcessorConfig::default());
    let mut receiver = WebhookReceiver::new(secret_provider, processor);

    let (tx, rx) = mpsc::channel(64);
    let handler = Arc::new(ChannelForwardingHandler { sender: tx });
    receiver.add_handler(handler).await;
    (receiver, rx)
}
