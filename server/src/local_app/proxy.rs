//! Configures the local application proxy.
use std::{net::SocketAddr, sync::Arc};

use hudsucker::{
    certificate_authority::{CertificateAuthority, RcgenAuthority},
    hyper::{header, http::uri::Authority, Request, Response, StatusCode, Uri},
    rustls::{crypto::aws_lc_rs, ServerConfig},
    Body, HttpContext, HttpHandler, Proxy, RequestOrResponse,
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

use parking_lot::RwLock;

use crate::{
    api::cursor::proxy::UPSTREAM_URL_HEADER, cursor::services::tab::is_tab_path, store::TabMode,
    Error, Result,
};

use super::ca::LoadedCa;

#[derive(Default)]
pub struct ProxyRuntime {
    url: Option<String>,
    port: Option<u16>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl ProxyRuntime {
    pub fn running(&self) -> bool {
        self.task.as_ref().is_some_and(|task| !task.is_finished())
    }
    pub fn url(&self) -> Option<String> {
        self.running().then(|| self.url.clone()).flatten()
    }
    pub fn port(&self) -> Option<u16> {
        if self.running() {
            self.port
        } else {
            None
        }
    }

    pub async fn start(
        &mut self,
        backend: SocketAddr,
        ca: LoadedCa,
        requested_port: u16,
        tab_mode: Arc<RwLock<TabMode>>,
    ) -> Result<(String, u16)> {
        if let Some(url) = self.url() {
            return Ok((url, self.port.unwrap_or_default()));
        }
        let listener = bind_proxy_listener(requested_port).await?;
        let address = listener.local_addr()?;
        let (stop, done) = oneshot::channel();
        let authority = Http1Authority(RcgenAuthority::new(
            ca.issuer,
            1_000,
            aws_lc_rs::default_provider(),
        ));
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(authority)
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(CursorRelay { backend, tab_mode })
            .with_graceful_shutdown(async move {
                let _ = done.await;
            })
            .build()
            .map_err(|error| Error::Store(format!("build Cursor proxy: {error}")))?;
        self.stop = Some(stop);
        self.url = Some(format!("http://{address}"));
        self.port = Some(address.port());
        self.task = Some(tokio::spawn(async move {
            if let Err(error) = proxy.start().await {
                tracing::error!(%error, "Cursor proxy stopped unexpectedly");
            }
        }));
        Ok((self.url.clone().unwrap(), address.port()))
    }

    pub async fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(mut task) = self.task.take() {
            if tokio::time::timeout(std::time::Duration::from_secs(2), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
        self.url = None;
        self.port = None;
    }
}

async fn bind_proxy_listener(requested_port: u16) -> Result<TcpListener> {
    let requested = SocketAddr::from(([127, 0, 0, 1], requested_port));
    match TcpListener::bind(requested).await {
        Ok(listener) => Ok(listener),
        Err(error) if requested_port != 0 => {
            tracing::warn!(%requested, %error, "configured proxy port unavailable; selecting a random port");
            Ok(TcpListener::bind("127.0.0.1:0").await?)
        }
        Err(error) => Err(error.into()),
    }
}

struct Http1Authority(RcgenAuthority);

impl CertificateAuthority for Http1Authority {
    async fn gen_server_config(&self, authority: &Authority) -> Arc<ServerConfig> {
        let mut config = (*self.0.gen_server_config(authority).await).clone();
        config.alpn_protocols.clear();
        Arc::new(config)
    }
}

#[derive(Clone)]
struct CursorRelay {
    backend: SocketAddr,
    tab_mode: Arc<RwLock<TabMode>>,
}

impl HttpHandler for CursorRelay {
    async fn handle_request(
        &mut self,
        _ctx: &HttpContext,
        mut request: Request<Body>,
    ) -> RequestOrResponse {
        let original = request.uri().clone();
        let host = original.host().unwrap_or_default();
        if is_cursor_host(host) && is_agent_websocket_upgrade(&request) {
            tracing::info!(
                method = %request.method(),
                path = original.path(),
                http_version = ?request.version(),
                "Cursor diagnostic: proxy rejected Cursor agent WebSocket upgrade"
            );
            return Response::builder()
                .status(StatusCode::NOT_IMPLEMENTED)
                .body(Body::empty())
                .expect("static WebSocket rejection response is valid")
                .into();
        }
        let locally_routed = should_route_locally(original.path(), *self.tab_mode.read());
        if is_cursor_host(host)
            && (original.path().starts_with("/agent.v1.")
                || original
                    .path()
                    .starts_with("/aiserver.v1.InferenceService/")
                || original.path().starts_with("/aiserver.v1.BidiService/"))
        {
            tracing::info!(
                method = %request.method(),
                path = original.path(),
                http_version = ?request.version(),
                has_authorization = request.headers().contains_key("authorization"),
                locally_routed,
                "Cursor diagnostic: proxy observed Agent request"
            );
        }
        if is_cursor_host(host) && locally_routed {
            if let Ok(value) = original.to_string().parse() {
                request.headers_mut().insert(UPSTREAM_URL_HEADER, value);
            }
            let path = original
                .path_and_query()
                .map(|value| value.as_str())
                .unwrap_or("/");
            if let Ok(uri) = format!("http://{}{}", self.backend, path).parse::<Uri>() {
                *request.uri_mut() = uri;
            }
        }
        request.into()
    }

    async fn should_intercept_connect(
        &mut self,
        _ctx: &HttpContext,
        request: &Request<Body>,
    ) -> bool {
        request
            .uri()
            .authority()
            .is_some_and(|authority| is_cursor_host(authority.host()))
    }

    async fn should_intercept_tls(
        &mut self,
        _ctx: &HttpContext,
        hello: hudsucker::rustls::server::ClientHello<'_>,
    ) -> bool {
        hello.server_name().is_some_and(is_cursor_host)
    }
}

pub fn is_cursor_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    matches!(host.as_str(), "api2.cursor.sh" | "api3.cursor.sh") || host.ends_with(".cursor.sh")
}

fn is_local_path(path: &str) -> bool {
    if path.starts_with("/updates/") {
        return true;
    }
    matches!(
        path,
        "/agent.v1.AgentService/RunSSE"
            | "/aiserver.v1.InferenceService/RunInferenceSSE"
            | "/aiserver.v1.AiService/StreamSttSSE"
            | "/aiserver.v1.AiService/StreamSttPoll"
            | "/aiserver.v1.AiService/TextToSpeech"
            | "/aiserver.v1.HealthService/StreamBidiSSE"
            | "/aiserver.v1.BidiService/BidiAppend"
            | "/aiserver.v1.AiService/AvailableDocs"
            | "/aiserver.v1.DashboardService/GetEffectiveUserPlugins"
            | "/aiserver.v1.DashboardService/GetUserPrivacyMode"
            | "/agent.v1.AgentService/UpdateConversationMetadata"
            | "/aiserver.v1.AiService/GetServerConfig"
            | "/aiserver.v1.ServerConfigService/GetServerConfig"
            | "/aiserver.v1.AiService/AvailableModels"
            | "/agent.v1.AgentService/GetUsableModels"
            | "/aiserver.v1.AiService/GetUsableModels"
            | "/agent.v1.AgentService/GetDefaultModelForCli"
            | "/aiserver.v1.AiService/GetDefaultModelForCli"
            | "/aiserver.v1.AiService/GetDefaultModel"
            | "/aiserver.v1.AiService/GetDefaultModelNudgeData"
            | "/aiserver.v1.AuthService/GetEmail"
            | "/aiserver.v1.AuthService/GetUserMeta"
            | "/aiserver.v1.DashboardService/GetMe"
            | "/aiserver.v1.DashboardService/GetTeams"
            | "/aiserver.v1.DashboardService/GetTeamAdminSettings"
            | "/aiserver.v1.DashboardService/GetTeamAdminSettingsOrEmptyIfNotInTeam"
            | "/aiserver.v1.DashboardService/GetTeamPrivacyModeForced"
            | "/aiserver.v1.DashboardService/GetTeamRules"
            | "/aiserver.v1.DashboardService/GetTeamRepos"
            | "/aiserver.v1.DashboardService/GetTeamReposOrEmptyIfNotInTeam"
            | "/aiserver.v1.DashboardService/GetTeamHooks"
            | "/aiserver.v1.DashboardService/GetDirectoryGroups"
            | "/aiserver.v1.DashboardService/GetTeamGroups"
            | "/aiserver.v1.DashboardService/GetTeamPluginPopularity"
            | "/aiserver.v1.DashboardService/GetTeamPinnedMarketplacePlugins"
            | "/aiserver.v1.DashboardService/GetTeamPluginPrimitiveUsage"
            | "/aiserver.v1.DashboardService/GetTeamXaiDataRetention"
            | "/aiserver.v1.DashboardService/GetTeamOriginDisabled"
            | "/aiserver.v1.DashboardService/GetTeamHasValidPaymentMethod"
            | "/aiserver.v1.DashboardService/ListTeamAvailableMarketplacePlugins"
            | "/aiserver.v1.DashboardService/GetUserProfile"
            | "/aiserver.v1.DashboardService/GetPlanInfo"
            | "/aiserver.v1.DashboardService/GetCurrentPeriodUsage"
            | "/aiserver.v1.DashboardService/GetMonthlyBillingCycle"
            | "/aiserver.v1.DashboardService/GetAggregatedUsageEvents"
            | "/aiserver.v1.DashboardService/GetDailySpendByCategory"
            | "/aiserver.v1.DashboardService/GetUsageLimitStatusAndActiveGrants"
            | "/aiserver.v1.InAppAdService/GetNotices"
            | "/aiserver.v1.InAppAdService/MarkAdAsSeen"
            | "/aiserver.v1.AiService/KnowledgeBaseAdd"
            | "/aiserver.v1.AiService/KnowledgeBaseList"
            | "/aiserver.v1.AiService/KnowledgeBaseUpdate"
            | "/aiserver.v1.AiService/KnowledgeBaseRemove"
            | "/aiserver.v1.AiService/WriteGitCommitMessage"
            | "/aiserver.v1.AiService/RunWebSearch"
            | "/aiserver.v1.AiService/RunWebFetch"
            | "/aiserver.v1.AiService/RunXSearch"
            | "/aiserver.v1.AiService/RunGenerateImage"
            | "/aiserver.v1.AiService/RunDescribeImage"
            | "/aiserver.v1.InferenceService/StartRunInferenceImagePrecaption"
            | "/aiserver.v1.InferenceService/RecordAgentFollowupClassification"
            | "/aiserver.v1.InferenceService/RecordAgentPostTurnLabeling"
            | "/aiserver.v1.NetworkService/IsConnected"
            | "/aiserver.v1.AnalyticsService/BootstrapStatsig"
            | "/auth/full_stripe_profile"
            | "/auth/stripe_profile"
    )
}

fn is_agent_websocket_upgrade(request: &Request<Body>) -> bool {
    request.uri().path() == "/agent/v1/run"
        && request
            .headers()
            .get(header::UPGRADE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

fn should_route_locally(path: &str, tab_mode: TabMode) -> bool {
    is_local_path(path) || (is_tab_path(path) && tab_mode != TabMode::Direct)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_cli_transport_and_model_metadata_routes_stay_local() {
        for path in [
            "/aiserver.v1.InferenceService/RunInferenceSSE",
            "/aiserver.v1.AiService/RunWebSearch",
            "/aiserver.v1.AiService/RunWebFetch",
            "/aiserver.v1.AiService/RunXSearch",
            "/aiserver.v1.AiService/RunGenerateImage",
            "/aiserver.v1.AiService/RunDescribeImage",
            "/aiserver.v1.InferenceService/StartRunInferenceImagePrecaption",
            "/aiserver.v1.InferenceService/RecordAgentFollowupClassification",
            "/aiserver.v1.InferenceService/RecordAgentPostTurnLabeling",
            "/aiserver.v1.AiService/StreamSttSSE",
            "/aiserver.v1.AiService/StreamSttPoll",
            "/aiserver.v1.AiService/TextToSpeech",
            "/aiserver.v1.HealthService/StreamBidiSSE",
            "/aiserver.v1.AiService/GetServerConfig",
            "/aiserver.v1.ServerConfigService/GetServerConfig",
            "/agent.v1.AgentService/GetDefaultModelForCli",
            "/aiserver.v1.AiService/GetDefaultModelForCli",
            "/aiserver.v1.AiService/GetDefaultModel",
            "/aiserver.v1.AiService/GetDefaultModelNudgeData",
            "/aiserver.v1.AiService/AvailableDocs",
            "/aiserver.v1.DashboardService/GetEffectiveUserPlugins",
            "/aiserver.v1.DashboardService/GetUserPrivacyMode",
            "/aiserver.v1.DashboardService/GetTeamAdminSettings",
            "/aiserver.v1.DashboardService/GetTeamAdminSettingsOrEmptyIfNotInTeam",
            "/aiserver.v1.DashboardService/GetTeamPrivacyModeForced",
            "/aiserver.v1.DashboardService/GetTeamRules",
            "/aiserver.v1.DashboardService/GetTeamRepos",
            "/aiserver.v1.DashboardService/GetTeamReposOrEmptyIfNotInTeam",
            "/aiserver.v1.DashboardService/GetTeamHooks",
            "/aiserver.v1.DashboardService/GetDirectoryGroups",
            "/aiserver.v1.DashboardService/GetTeamGroups",
            "/aiserver.v1.DashboardService/GetTeamPluginPopularity",
            "/aiserver.v1.DashboardService/GetTeamPinnedMarketplacePlugins",
            "/aiserver.v1.DashboardService/GetTeamPluginPrimitiveUsage",
            "/aiserver.v1.DashboardService/GetTeamXaiDataRetention",
            "/aiserver.v1.DashboardService/GetTeamOriginDisabled",
            "/aiserver.v1.DashboardService/GetTeamHasValidPaymentMethod",
            "/aiserver.v1.DashboardService/ListTeamAvailableMarketplacePlugins",
            "/aiserver.v1.DashboardService/GetPlanInfo",
            "/aiserver.v1.DashboardService/GetMonthlyBillingCycle",
            "/aiserver.v1.DashboardService/GetAggregatedUsageEvents",
            "/aiserver.v1.DashboardService/GetDailySpendByCategory",
            "/aiserver.v1.InAppAdService/GetNotices",
            "/aiserver.v1.InAppAdService/MarkAdAsSeen",
            "/updates/api/update/win32-x64-user/cursor/3.34.14/abc/stable",
            "/aiserver.v1.AuthService/GetUserMeta",
            "/agent.v1.AgentService/UpdateConversationMetadata",
            "/auth/full_stripe_profile",
            "/auth/stripe_profile",
        ] {
            assert!(is_local_path(path), "{path} must not reach Cursor upstream");
        }
    }

    #[test]
    fn agent_websocket_upgrade_detection_matches_only_agent_ws_path() {
        let upgrade = Request::builder()
            .uri("https://api2.cursor.sh/agent/v1/run")
            .header(header::UPGRADE, "websocket")
            .body(Body::empty())
            .unwrap();
        assert!(is_agent_websocket_upgrade(&upgrade));

        let non_ws = Request::builder()
            .uri("https://api2.cursor.sh/agent/v1/run")
            .body(Body::empty())
            .unwrap();
        assert!(!is_agent_websocket_upgrade(&non_ws));

        let other_path = Request::builder()
            .uri("https://api2.cursor.sh/other/ws")
            .header(header::UPGRADE, "websocket")
            .body(Body::empty())
            .unwrap();
        assert!(!is_agent_websocket_upgrade(&other_path));
    }

    #[tokio::test]
    async fn http1_authority_strips_h2_alpn() {
        let key_pair = hudsucker::rcgen::KeyPair::generate().unwrap();
        let mut params = hudsucker::rcgen::CertificateParams::default();
        params.is_ca =
            hudsucker::rcgen::IsCa::Ca(hudsucker::rcgen::BasicConstraints::Unconstrained);
        let issuer = hudsucker::rcgen::Issuer::new(params, key_pair);
        let authority = Http1Authority(RcgenAuthority::new(
            issuer,
            16,
            aws_lc_rs::default_provider(),
        ));
        let config = authority
            .gen_server_config(&Authority::from_static("api2.cursor.sh:443"))
            .await;
        assert!(config.alpn_protocols.is_empty());
    }
}
