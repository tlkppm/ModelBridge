//! Implements Cursor HTTP endpoints outside the Agent Run stream.
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{DefaultBodyLimit, Extension, State},
    http::{header, HeaderMap, HeaderValue, Request, Response, StatusCode},
    routing::{get, post},
    Router,
};
use tower_http::decompression::RequestDecompressionLayer;

use crate::{
    api::cursor::{
        bidi, diagnostics, health as health_diagnostic,
        proxy::{self, CursorProxy},
        run_sse,
    },
    cursor::{
        inference::{self, side_tools},
        protocol::{
            connect,
            proto::{agent::v1 as agent, aiserver::v1 as ai},
        },
        services::{
            account, analytics, app_update, commit_message, compatibility,
            entitlement::FreeEntitlementCache, knowledge, model_catalog, notices, plan_usage,
            provider_quotas, server_config, tab,
        },
        transport::{TransportParent, TransportRegistry, TransportRoute, UpstreamKind},
    },
    model::OfficialPricingCatalog,
    Result,
};

pub fn router(
    registry: TransportRegistry,
    clients: crate::network::NetworkClients,
) -> Result<Router> {
    router_with_version(registry, clients, env!("CARGO_PKG_VERSION").to_owned())
}

pub fn router_with_version(
    registry: TransportRegistry,
    clients: crate::network::NetworkClients,
    app_version: String,
) -> Result<Router> {
    let updater = app_update::AppUpdateService::new(app_version.clone(), clients.clone());
    let quotas =
        provider_quotas::ProviderQuotaService::new(registry.store().clone(), clients.clone());
    let pricing_catalog = OfficialPricingCatalog::empty(registry.store().clone(), clients.clone());
    router_with_services(
        registry,
        clients,
        app_version,
        updater,
        quotas,
        pricing_catalog,
    )
}

pub fn router_with_services(
    registry: TransportRegistry,
    clients: crate::network::NetworkClients,
    app_version: String,
    updater: app_update::AppUpdateService,
    quotas: provider_quotas::ProviderQuotaService,
    pricing_catalog: OfficialPricingCatalog,
) -> Result<Router> {
    let proxy = CursorProxy::cursor(clients);
    let knowledge = knowledge::KnowledgeService::managed()?;
    Ok(router_with_proxy_and_services(
        registry,
        proxy,
        knowledge,
        notices::NoticesConfig::new(app_version),
        updater,
        quotas,
        pricing_catalog,
    ))
}

#[cfg(test)]
fn router_with_proxy(
    registry: TransportRegistry,
    proxy: CursorProxy,
    knowledge_service: knowledge::KnowledgeService,
) -> Router {
    let clients = crate::network::NetworkClients::new(registry.store().clone());
    let updater = app_update::AppUpdateService::new(env!("CARGO_PKG_VERSION"), clients.clone());
    let quotas =
        provider_quotas::ProviderQuotaService::new(registry.store().clone(), clients.clone());
    let pricing_catalog = OfficialPricingCatalog::empty(registry.store().clone(), clients);
    router_with_proxy_and_services(
        registry,
        proxy,
        knowledge_service,
        notices::NoticesConfig::new(env!("CARGO_PKG_VERSION")),
        updater,
        quotas,
        pricing_catalog,
    )
}

fn router_with_proxy_and_services(
    registry: TransportRegistry,
    proxy: CursorProxy,
    knowledge_service: knowledge::KnowledgeService,
    notices_config: notices::NoticesConfig,
    updater: app_update::AppUpdateService,
    quotas: provider_quotas::ProviderQuotaService,
    pricing_catalog: OfficialPricingCatalog,
) -> Router {
    let web_cache = registry.web_cache().router();
    let free_entitlements = FreeEntitlementCache::default();
    Router::new()
        .route("/favicon.ico", get(health))
        .route("/__byok-api__/healthz", get(health))
        .route("/agent.v1.AgentService/RunSSE", post(run_sse_handler))
        .route(
            "/aiserver.v1.InferenceService/RunInferenceSSE",
            post(run_inference_sse_handler),
        )
        .route(
            side_tools::RUN_WEB_SEARCH_PATH,
            post(side_tools::run_web_search),
        )
        .route(
            side_tools::RUN_WEB_FETCH_PATH,
            post(side_tools::run_web_fetch),
        )
        .route(
            side_tools::RUN_X_SEARCH_PATH,
            post(side_tools::run_x_search),
        )
        .route(
            side_tools::RUN_GENERATE_IMAGE_PATH,
            post(side_tools::run_generate_image),
        )
        .route(
            side_tools::RUN_DESCRIBE_IMAGE_PATH,
            post(side_tools::run_describe_image),
        )
        .route(
            side_tools::START_IMAGE_PRECAPTION_PATH,
            post(side_tools::start_image_precaption),
        )
        .route(
            side_tools::RECORD_FOLLOWUP_CLASSIFICATION_PATH,
            post(side_tools::record_telemetry),
        )
        .route(
            side_tools::RECORD_POST_TURN_LABELING_PATH,
            post(side_tools::record_telemetry),
        )
        .route(
            "/aiserver.v1.AiService/StreamSttSSE",
            post(upstream_bidi_sse_handler),
        )
        .route(
            "/aiserver.v1.AiService/StreamSttPoll",
            post(stt_poll_handler),
        )
        .route(
            "/aiserver.v1.AiService/TextToSpeech",
            post(text_to_speech_handler),
        )
        .route(
            "/aiserver.v1.HealthService/StreamBidiSSE",
            post(health_bidi_sse_handler),
        )
        .route("/aiserver.v1.BidiService/BidiAppend", post(bidi_handler))
        .route(
            "/aiserver.v1.AiService/AvailableDocs",
            post(compatibility::available_docs),
        )
        .route(
            "/aiserver.v1.DashboardService/GetEffectiveUserPlugins",
            post(compatibility::effective_user_plugins),
        )
        .route(
            "/aiserver.v1.DashboardService/GetUserPrivacyMode",
            post(compatibility::user_privacy_mode),
        )
        .route(
            "/agent.v1.AgentService/UpdateConversationMetadata",
            post(compatibility::update_conversation_metadata),
        )
        .route(
            "/aiserver.v1.AiService/GetServerConfig",
            post(server_config::get),
        )
        .route(
            "/aiserver.v1.ServerConfigService/GetServerConfig",
            post(server_config::get),
        )
        .route(
            "/aiserver.v1.AiService/AvailableModels",
            post(model_catalog::available_models),
        )
        .route(
            "/agent.v1.AgentService/GetUsableModels",
            post(model_catalog::usable_models),
        )
        .route(
            "/aiserver.v1.AiService/GetUsableModels",
            post(model_catalog::usable_models),
        )
        .route(
            "/aiserver.v1.AiService/WriteGitCommitMessage",
            post(commit_message::write_git_commit_message),
        )
        .route(
            "/aiserver.v1.NetworkService/IsConnected",
            post(is_connected),
        )
        .route(
            "/agent.v1.AgentService/GetDefaultModelForCli",
            post(model_catalog::default_model_for_cli),
        )
        .route(
            "/aiserver.v1.AiService/GetDefaultModelForCli",
            post(model_catalog::default_model_for_cli),
        )
        .route(
            "/aiserver.v1.AiService/GetDefaultModel",
            post(model_catalog::default_model),
        )
        .route(
            "/aiserver.v1.AiService/GetDefaultModelNudgeData",
            post(model_catalog::default_model_nudge),
        )
        .route(
            "/aiserver.v1.AuthService/GetEmail",
            post(account::get_email),
        )
        .route(
            "/aiserver.v1.AuthService/GetUserMeta",
            post(account::get_user_meta),
        )
        .route("/aiserver.v1.DashboardService/GetMe", post(account::get_me))
        .route(
            "/aiserver.v1.DashboardService/GetTeams",
            post(account::get_teams),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamAdminSettings",
            post(account::get_team_admin_settings),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamAdminSettingsOrEmptyIfNotInTeam",
            post(account::get_team_admin_settings),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamPrivacyModeForced",
            post(account::get_team_privacy_mode_forced),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamRules",
            post(account::get_team_rules),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamRepos",
            post(account::get_team_repos),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamReposOrEmptyIfNotInTeam",
            post(account::get_team_repos),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamHooks",
            post(account::get_team_hooks),
        )
        .route(
            "/aiserver.v1.DashboardService/GetDirectoryGroups",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamGroups",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamPluginPopularity",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamPinnedMarketplacePlugins",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamPluginPrimitiveUsage",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamXaiDataRetention",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamOriginDisabled",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetTeamHasValidPaymentMethod",
            post(account::get_team_has_valid_payment_method),
        )
        .route(
            "/aiserver.v1.DashboardService/ListTeamAvailableMarketplacePlugins",
            post(account::get_team_empty_by_tag1),
        )
        .route(
            "/aiserver.v1.DashboardService/GetUserProfile",
            post(account::get_user_profile),
        )
        .route(
            plan_usage::GET_PLAN_INFO_PATH,
            post(plan_usage::get_plan_info),
        )
        .route(
            plan_usage::GET_CURRENT_PERIOD_USAGE_PATH,
            post(plan_usage::current_period_usage),
        )
        .route(
            plan_usage::GET_MONTHLY_BILLING_CYCLE_PATH,
            post(plan_usage::get_monthly_billing_cycle),
        )
        .route(
            plan_usage::GET_AGGREGATED_USAGE_EVENTS_PATH,
            post(plan_usage::get_aggregated_usage_events),
        )
        .route(
            plan_usage::GET_DAILY_SPEND_BY_CATEGORY_PATH,
            post(plan_usage::get_daily_spend_by_category),
        )
        .route(
            "/aiserver.v1.DashboardService/GetUsageLimitStatusAndActiveGrants",
            post(account::usage_limit_status),
        )
        .route(notices::GET_NOTICES_PATH, post(notices::get_notices))
        .route(
            notices::MARK_AD_AS_SEEN_PATH,
            post(notices::mark_ad_as_seen),
        )
        .route("/updates/{*rest}", get(app_update::check_cursor_updates))
        .route(
            "/aiserver.v1.AiService/KnowledgeBaseAdd",
            post(knowledge::add),
        )
        .route(
            "/aiserver.v1.AiService/KnowledgeBaseList",
            post(knowledge::list),
        )
        .route(
            "/aiserver.v1.AiService/KnowledgeBaseUpdate",
            post(knowledge::update),
        )
        .route(
            "/aiserver.v1.AiService/KnowledgeBaseRemove",
            post(knowledge::remove),
        )
        .route(
            analytics::BOOTSTRAP_STATSIG_PATH,
            post(analytics::bootstrap_statsig),
        )
        .route("/auth/full_stripe_profile", get(account::stripe_profile))
        .route("/auth/stripe_profile", get(account::stripe_profile))
        .merge(tab::router())
        .route_layer(DefaultBodyLimit::disable())
        .route_layer(RequestDecompressionLayer::new())
        .fallback(proxy::forward)
        .method_not_allowed_fallback(proxy::forward)
        .layer(Extension(proxy))
        .layer(Extension(knowledge_service))
        .layer(Extension(free_entitlements))
        .layer(Extension(notices_config))
        .layer(Extension(updater))
        .layer(Extension(quotas))
        .layer(Extension(pricing_catalog))
        .layer(axum::middleware::from_fn(diagnostics::log_request))
        .with_state(registry)
        .merge(web_cache)
}

async fn health() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn text_to_speech_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let service_url = registry.store().cursor_tts_settings().await?.service_url;
    if service_url.is_empty() {
        return proxy::forward(Extension(proxy), request).await;
    }
    proxy::forward_to_service(&proxy, request, &service_url).await
}

/// `NetworkService/IsConnected` probe. Cursor's always-local extension checks
/// connectivity roughly 10s after any slow request starts; a 404/error here is
/// treated as "network disconnected" and aborts in-flight work (e.g. commit
/// message generation) even while the model is still streaming. Always answer
/// connected with an empty `IsConnectedResponse` so local BYOK generation is
/// never cancelled by this probe.
async fn is_connected() -> Result<Response<Body>> {
    let payload = connect::encode_message(&ai::IsConnectedResponse {})?;
    let mut response = Response::new(Body::from(payload));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    Ok(response)
}

async fn run_sse_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request).await?;
    let parent = parent_headers(&parts.headers)?;
    let request: agent::BidiRequestId = connect::decode_unary(&body)?;
    tracing::Span::current().record("request_id", request.request_id.as_str());
    tracing::info!("Cursor diagnostic: waiting for RunSSE route");
    let route = registry.wait_route(&request.request_id).await;
    if matches!(route, TransportRoute::Upstream(route) if route.kind != UpstreamKind::Agent) {
        return Err(crate::Error::Protocol(
            "Agent stream cannot reuse another service's request_id".into(),
        ));
    }
    let trace = registry.trace(&request.request_id);
    trace.resume();
    trace.request(
        "run_sse_request",
        body.clone(),
        serde_json::json!({"request_id": request.request_id}),
    );
    match route {
        crate::cursor::transport::TransportRoute::Local => {
            if let Some(parent) = parent {
                if let Some(handle) = registry.local(&request.request_id).await {
                    handle.set_parent(parent)?;
                }
            }
            tracing::info!(route = "local", "Cursor diagnostic: RunSSE route selected");
            run_sse::stream(&registry, &request.request_id).await
        }
        TransportRoute::Upstream(route) => {
            tracing::info!(
                route = "upstream",
                "Cursor diagnostic: RunSSE route selected"
            );
            let guard =
                run_sse::UpstreamRunGuard::new(registry, request.request_id, route.generation);
            match proxy::forward(
                Extension(proxy),
                Request::from_parts(parts, Body::from(body)),
            )
            .await
            {
                Ok(response) => Ok(run_sse::upstream(guard, response, Some(trace))),
                Err(error) => {
                    trace.finish(Some(&error.to_string()));
                    Err(error)
                }
            }
        }
        crate::cursor::transport::TransportRoute::LocalInference => Err(crate::Error::Protocol(
            "Agent stream cannot reuse a RunInference request_id".into(),
        )),
        crate::cursor::transport::TransportRoute::Health => Err(crate::Error::Protocol(
            "Agent stream cannot reuse a Health request_id".into(),
        )),
    }
}

async fn run_inference_sse_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request).await?;
    let request: ai::BidiRequestId = connect::decode_unary(&body)?;
    tracing::Span::current().record("request_id", request.request_id.as_str());
    tracing::info!("Cursor diagnostic: waiting for RunInferenceSSE route");
    let route = registry.wait_route(&request.request_id).await;
    match route {
        TransportRoute::LocalInference => {
            tracing::info!(
                route = "local_inference",
                "Cursor diagnostic: RunInferenceSSE route selected"
            );
            run_sse::stream_inference(&registry, &request.request_id).await
        }
        TransportRoute::Upstream(route) if route.kind == UpstreamKind::Inference => {
            tracing::info!(
                route = "upstream_inference",
                "Cursor diagnostic: RunInferenceSSE route selected"
            );
            let guard =
                run_sse::UpstreamRunGuard::new(registry, request.request_id, route.generation);
            let response = proxy::forward(
                Extension(proxy),
                Request::from_parts(parts, Body::from(body)),
            )
            .await?;
            Ok(run_sse::upstream(guard, response, None))
        }
        _ => Err(crate::Error::Protocol(
            "RunInference stream cannot reuse another service's request_id".into(),
        )),
    }
}

async fn health_bidi_sse_handler(
    State(registry): State<TransportRegistry>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (_, body) = buffered(request).await?;
    let request: ai::BidiRequestId = connect::decode_unary(&body)?;
    tracing::Span::current().record("request_id", request.request_id.as_str());
    tracing::info!(
        route = "health",
        "Cursor diagnostic: local Health stream selected"
    );
    health_diagnostic::stream(registry, request.request_id).await
}

async fn upstream_bidi_sse_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request).await?;
    let request: agent::BidiRequestId = connect::decode_unary(&body)?;
    tracing::Span::current().record("request_id", request.request_id.as_str());
    let kind = if parts.uri.path() == "/aiserver.v1.AiService/StreamSttSSE" {
        UpstreamKind::SpeechToText
    } else {
        UpstreamKind::Inference
    };
    let route = registry.mark_upstream(&request.request_id, kind).await?;
    let guard = run_sse::UpstreamRunGuard::new(registry, request.request_id, route.generation);
    tracing::info!(
        route = "upstream",
        "Cursor diagnostic: upstream Bidi stream route selected"
    );
    let response = proxy::forward(
        Extension(proxy),
        Request::from_parts(parts, Body::from(body)),
    )
    .await?;
    Ok(run_sse::upstream(guard, response, None))
}

#[derive(Clone, PartialEq, prost::Message)]
struct SttPollRequest {
    #[prost(message, optional, tag = "1")]
    request_id: Option<ai::BidiRequestId>,
}

async fn stt_poll_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request).await?;
    let request: SttPollRequest = connect::decode_unary(&body)?;
    let request_id = request.request_id.unwrap_or_default().request_id;
    tracing::Span::current().record("request_id", request_id.as_str());
    let route = registry
        .mark_upstream(&request_id, UpstreamKind::SpeechToText)
        .await?;
    let guard = run_sse::UpstreamRunGuard::new(registry, request_id, route.generation);
    let response = proxy::forward(
        Extension(proxy),
        Request::from_parts(parts, Body::from(body)),
    )
    .await?;
    Ok(run_sse::upstream_poll(guard, response))
}

async fn bidi_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request).await?;
    let request: ai::BidiAppendRequest = connect::decode_unary(&body)?;
    let request_id = bidi::request_id(&request)?;
    tracing::Span::current().record("request_id", request_id);
    if registry.health(request_id).await {
        health_diagnostic::append(&registry, &request).await?;
        return Ok(append_response());
    }
    if let Some(handle) = registry.local_inference(request_id).await {
        let payload = bidi::payload_bytes(&request)?;
        handle.append(request.append_seqno, payload).await?;
        return Ok(append_response());
    }
    if registry.local(request_id).await.is_none() {
        if let Some(route) = registry.upstream_route(request_id).await {
            return forward_upstream_bidi(&registry, route.kind, proxy, &request, parts, body)
                .await;
        }
        if let Some((payload, run_request)) = bidi::decode_inference_run_request(&request) {
            let model_id = run_request
                .requested_model
                .as_ref()
                .map(|model| model.model_id.as_str())
                .unwrap_or_default();
            if inference::is_local_model_id(model_id, registry.store()).await? {
                tracing::info!(
                    request_id,
                    model_id,
                    "routing Cursor RunInference to BYOK provider"
                );
                let handle = registry.open_local_inference(request_id).await?;
                handle.append(request.append_seqno, payload).await?;
                return Ok(append_response());
            }
            tracing::info!(
                request_id,
                model_id,
                "routing Cursor RunInference to Cursor upstream"
            );
            let route = registry
                .mark_upstream(request_id, UpstreamKind::Inference)
                .await?;
            return forward_upstream_bidi(&registry, route.kind, proxy, &request, parts, body)
                .await;
        }
        if bidi::is_inference_resume(&request) {
            let route = registry
                .mark_upstream(request_id, UpstreamKind::Inference)
                .await?;
            return forward_upstream_bidi(&registry, route.kind, proxy, &request, parts, body)
                .await;
        }
    }
    let decoded = bidi::decode(&request);
    let needs_route = match &decoded {
        Ok(message) => message.model_id().is_none(),
        Err(_) => true,
    };
    if needs_route && registry.local(request_id).await.is_none() {
        match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            registry.wait_route(request_id),
        )
        .await
        {
            Ok(crate::cursor::transport::TransportRoute::Health) => {
                health_diagnostic::append(&registry, &request).await?;
                return Ok(append_response());
            }
            Ok(TransportRoute::LocalInference) => {
                if let Some(handle) = registry.local_inference(request_id).await {
                    let payload = bidi::payload_bytes(&request)?;
                    handle.append(request.append_seqno, payload).await?;
                    return Ok(append_response());
                }
            }
            Ok(TransportRoute::Upstream(route)) => {
                return forward_upstream_bidi(&registry, route.kind, proxy, &request, parts, body)
                    .await;
            }
            _ => {}
        }
    }
    let decoded = decoded?;
    tracing::Span::current().record("request_id", decoded.request_id.as_str());
    diagnostics::log_append(&decoded);
    let first_model = decoded.model_id().map(str::to_owned);
    let conversation_id = decoded.conversation_id().map(str::to_owned);
    let trace_metadata = decoded.trace_metadata();
    let trace = registry.trace(&decoded.request_id);
    let local = if let Some(model_id) = decoded.model_id() {
        // 插件模型 ID 只在本地有意义,永远不转发到 Cursor 官方上游。
        if model_id.starts_with(crate::plugin::ADAPTER_ID_PREFIX)
            || registry.store().model(model_id).await?.is_some()
        {
            tracing::info!(
                request_id = decoded.request_id,
                model_id,
                "routing Cursor Run to BYOK provider"
            );
            true
        } else {
            tracing::info!(
                request_id = decoded.request_id,
                model_id,
                "routing Cursor Run to Cursor upstream"
            );
            false
        }
    } else if registry.local(&decoded.request_id).await.is_some() {
        true
    } else if let Some(route) = registry.upstream_route(&decoded.request_id).await {
        return forward_upstream_bidi(&registry, route.kind, proxy, &request, parts, body).await;
    } else {
        return Err(crate::Error::Protocol(
            "first BidiAppend message must select a model".into(),
        ));
    };
    if !local {
        registry
            .mark_upstream(&decoded.request_id, UpstreamKind::Agent)
            .await?;
    }
    if first_model.is_some() {
        trace.begin(
            conversation_id.as_deref(),
            if local {
                "local_byok"
            } else {
                "cursor_official"
            },
            first_model.as_deref(),
        );
    } else {
        trace.resume();
    }
    if !local {
        trace.request(
            "bidi_request",
            body.clone(),
            trace_outcome(trace_metadata, true, "upstream", None),
        );
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }
    let parent = match parent_headers(&parts.headers) {
        Ok(parent) => parent,
        Err(error) => {
            trace.request(
                "bidi_request",
                body,
                trace_outcome(
                    trace_metadata,
                    false,
                    "invalid_parent",
                    Some(error.to_string()),
                ),
            );
            return Err(error);
        }
    };
    match bidi::append(&registry, decoded, parent).await {
        Ok(_) => trace.request(
            "bidi_request",
            body,
            trace_outcome(trace_metadata, true, "local", None),
        ),
        Err(error) => {
            trace.request(
                "bidi_request",
                body,
                trace_outcome(
                    trace_metadata,
                    false,
                    "command_rejected",
                    Some(error.to_string()),
                ),
            );
            return Err(error);
        }
    }
    Ok(append_response())
}

fn append_response() -> Response<Body> {
    let mut response = Response::new(Body::empty());
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    response
}

async fn forward_upstream_bidi(
    registry: &TransportRegistry,
    kind: UpstreamKind,
    proxy: CursorProxy,
    request: &ai::BidiAppendRequest,
    parts: axum::http::request::Parts,
    body: Bytes,
) -> Result<Response<Body>> {
    let request_id = bidi::request_id(request)?;
    tracing::info!(
        route = "upstream",
        append_seqno = request.append_seqno,
        "Cursor diagnostic: forwarding upstream Bidi payload without Agent decoding"
    );
    if kind != UpstreamKind::SpeechToText {
        let trace = registry.trace(request_id);
        trace.resume();
        trace.request(
            "bidi_request",
            body.clone(),
            trace_outcome(
                serde_json::json!({
                    "append_seqno": request.append_seqno,
                    "message_type": "upstream_payload",
                }),
                true,
                "upstream",
                None,
            ),
        );
    }
    proxy::forward(
        Extension(proxy),
        Request::from_parts(parts, Body::from(body)),
    )
    .await
}

#[cfg(test)]
#[path = "handlers_tests.rs"]
mod tests;

fn trace_outcome(
    mut metadata: serde_json::Value,
    accepted: bool,
    route_outcome: &str,
    error: Option<String>,
) -> serde_json::Value {
    if let Some(metadata) = metadata.as_object_mut() {
        metadata.insert("accepted".into(), accepted.into());
        metadata.insert("route_outcome".into(), route_outcome.into());
        if let Some(error) = error {
            metadata.insert("error".into(), error.into());
        }
    }
    metadata
}

async fn buffered(request: Request<Body>) -> Result<(axum::http::request::Parts, Bytes)> {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| crate::Error::Protocol(format!("cannot read request body: {error}")))?;
    Ok((parts, body))
}

fn parent_headers(headers: &HeaderMap) -> Result<Option<TransportParent>> {
    let request_id = header_text(headers, "x-parent-request-id")?;
    let tool_call_id = header_text(headers, "x-parent-agent-tool-call-id")?;
    match (request_id, tool_call_id) {
        (Some(request_id), Some(tool_call_id)) => Ok(Some(TransportParent {
            request_id: request_id.into(),
            tool_call_id: tool_call_id.into(),
        })),
        (request_id, tool_call_id) => {
            if request_id.is_some() || tool_call_id.is_some() {
                tracing::warn!(
                    has_parent_request_id = request_id.is_some(),
                    has_parent_tool_call_id = tool_call_id.is_some(),
                    "Cursor request carried incomplete parent metadata"
                );
            }
            Ok(None)
        }
    }
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>> {
    headers
        .get(name)
        .map(|value| value.to_str())
        .transpose()
        .map_err(|error| crate::Error::Protocol(format!("invalid {name} header: {error}")))
        .map(|value| value.filter(|value| !value.is_empty()))
}
