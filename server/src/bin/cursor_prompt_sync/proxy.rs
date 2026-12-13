use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{
    body::{to_bytes, Body},
    extract::{DefaultBodyLimit, State},
    http::{
        header, HeaderMap, HeaderValue, Request as AxumRequest, Response as AxumResponse,
        StatusCode,
    },
    Router,
};
use bytes::Bytes;
use cursor_server::{
    api::cursor::bidi,
    config::managed_data_dir,
    cursor::protocol::proto::{agent::v1 as pb, aiserver::v1 as ai},
};
use flate2::write::GzDecoder;
use futures_util::StreamExt;
use hudsucker::{
    certificate_authority::RcgenAuthority,
    hyper::{Method, Request as HudsuckerRequest, Uri},
    rustls::crypto::aws_lc_rs,
    Body as HudsuckerBody, HttpContext, HttpHandler, Proxy, RequestOrResponse,
};
use prost::Message;
use rcgen::{Issuer, KeyPair};
use serde_json::Value;
use sqlx::{sqlite::SqliteConnectOptions, Row, SqlitePool};
use tokio::{net::TcpListener, sync::oneshot};
use x509_parser::prelude::FromDer;

use crate::{
    extractor::CaptureEngine,
    frames::{decode_unary_message, patch_server_config_disable_http2, ConnectFrameStream},
    inference::{
        bidi_append_payload, looks_like_inference_client_message, InferenceStreamRequest,
        RunInferenceClientMessage,
    },
    storage::{persist_capture, PersistReport},
};

const UPSTREAM_URL_HEADER: &str = "x-cursor-prompt-sync-upstream";
const CURSOR_UPSTREAM_FALLBACK: &str = "https://api2.cursor.sh";
const LOCAL_NO_PROXY: &str = "localhost,127.0.0.0/8,::1";

const CURSOR_SETTINGS_KEYS: [&str; 6] = [
    "http.proxy",
    "http.proxyKerberosServicePrincipal",
    "http.proxySupport",
    "cursor.general.disableHttp2",
    "http.experimental.systemCertificatesV2",
    "http.noProxy",
];

#[derive(Clone, Debug)]
pub struct CaptureOptions {
    pub requested_port: Option<u16>,
    pub out_dir: PathBuf,
    pub prompt_dir: PathBuf,
    pub ca_dir: Option<PathBuf>,
    pub upstream_proxy: UpstreamProxyMode,
    pub manage_settings: bool,
    pub force_settings: bool,
    pub keep_http2: bool,
}

#[derive(Clone, Debug)]
pub enum UpstreamProxyMode {
    Auto,
    Direct,
    Custom(String),
}

#[derive(Clone)]
struct AppState {
    client: reqwest::Client,
    engine: Arc<Mutex<CaptureEngine>>,
    out_dir: PathBuf,
    prompt_dir: PathBuf,
    keep_http2: bool,
}

impl AppState {
    fn handle_client_message(&self, request_id: &str, message: &pb::AgentClientMessage) {
        let extracted = {
            let mut engine = self.engine.lock().expect("capture engine lock");
            engine.on_client_message(request_id, message)
        };
        if let Some((capture_id, capture)) = extracted {
            self.persist_and_log(&capture_id, &capture);
        }
    }

    fn handle_run_sse_request(&self, request_id: &str) {
        let mut engine = self.engine.lock().expect("capture engine lock");
        engine.on_run_sse_request(request_id);
    }

    fn mark_inference_session(&self, request_id: &str) {
        let mut engine = self.engine.lock().expect("capture engine lock");
        engine.mark_inference_session(request_id);
    }

    fn is_inference_session(&self, request_id: &str) -> bool {
        let engine = self.engine.lock().expect("capture engine lock");
        engine.is_inference_session(request_id)
    }

    fn handle_inference_client_message(
        &self,
        request_id: &str,
        message: &RunInferenceClientMessage,
    ) {
        let extracted = {
            let mut engine = self.engine.lock().expect("capture engine lock");
            engine.on_inference_client_message(request_id, message)
        };
        if let Some((capture_id, capture)) = extracted {
            self.persist_and_log(&capture_id, &capture);
        }
    }

    fn handle_inference_stream_request(&self, request_id: &str, req: &InferenceStreamRequest) {
        let extracted = {
            let mut engine = self.engine.lock().expect("capture engine lock");
            engine.on_inference_stream_request(request_id, req)
        };
        if let Some((capture_id, capture)) = extracted {
            self.persist_and_log(&capture_id, &capture);
        }
    }

    fn handle_server_message(&self, request_id: &str, message: &pb::AgentServerMessage) {
        let extracted = {
            let mut engine = self.engine.lock().expect("capture engine lock");
            engine.on_server_message(request_id, message)
        };
        if let Some((capture_id, capture)) = extracted {
            self.persist_and_log(&capture_id, &capture);
        }
    }

    fn persist_and_log(&self, capture_id: &str, capture: &crate::extractor::ExtractedCapture) {
        match persist_capture(&self.out_dir, &self.prompt_dir, capture_id, capture) {
            Ok(report) => print_capture_report(&report),
            Err(error) => eprintln!("[ERR] 写入捕获失败 ({capture_id}): {error}"),
        }
    }
}

#[derive(Clone)]
struct CaptureRelay {
    backend: SocketAddr,
}

fn rewrite_request_for_backend(backend: SocketAddr, request: &mut HudsuckerRequest<HudsuckerBody>) {
    if request.method() == Method::CONNECT {
        return;
    }
    let original = request.uri().clone();
    let has_http_scheme = matches!(original.scheme_str(), Some("https" | "http"));
    if has_http_scheme && is_cursor_host(original.host().unwrap_or_default()) {
        if let Ok(value) = original.to_string().parse() {
            request.headers_mut().insert(UPSTREAM_URL_HEADER, value);
        }
        let path = original
            .path_and_query()
            .map(|value| value.as_str())
            .unwrap_or("/");
        if let Ok(uri) = format!("http://{backend}{path}").parse::<Uri>() {
            *request.uri_mut() = uri;
        }
    }
}

fn should_intercept_authority(request: &HudsuckerRequest<HudsuckerBody>) -> bool {
    request
        .uri()
        .authority()
        .is_some_and(|authority| is_cursor_host(authority.host()))
}

impl HttpHandler for CaptureRelay {
    async fn handle_request(
        &mut self,
        _ctx: &HttpContext,
        mut request: HudsuckerRequest<HudsuckerBody>,
    ) -> RequestOrResponse {
        rewrite_request_for_backend(self.backend, &mut request);
        request.into()
    }

    async fn should_intercept_connect(
        &mut self,
        _ctx: &HttpContext,
        request: &HudsuckerRequest<HudsuckerBody>,
    ) -> bool {
        should_intercept_authority(request)
    }

    async fn should_intercept_tls(
        &mut self,
        _ctx: &HttpContext,
        hello: hudsucker::rustls::server::ClientHello<'_>,
    ) -> bool {
        hello.server_name().is_some_and(is_cursor_host)
    }
}

struct CursorSettingsGuard {
    path: PathBuf,
    previous: BTreeMap<String, Option<Value>>,
    restored: bool,
}

impl CursorSettingsGuard {
    fn activate(proxy_url: &str, keep_http2: bool, force: bool) -> Result<Self, String> {
        let path = cursor_settings_path()?;
        let mut settings = read_settings_json(&path)?;

        if !force && has_other_local_proxy(&settings, proxy_url) {
            let current = settings
                .get("http.proxy")
                .and_then(Value::as_str)
                .unwrap_or("<unknown>");
            return Err(format!(
                "检测到 Cursor settings.json 已指向本地代理 ({current})。请先在 PrismGate 中关闭 Grok Build 接管，或附加 --force-settings / --no-settings 参数。"
            ));
        }

        let mut previous = BTreeMap::new();
        for key in CURSOR_SETTINGS_KEYS {
            previous.insert(key.to_string(), settings.get(key).cloned());
        }

        settings.remove("http.noProxy");
        settings.insert("http.proxy".into(), Value::String(proxy_url.to_string()));
        settings.insert(
            "http.proxyKerberosServicePrincipal".into(),
            Value::String(proxy_url.to_string()),
        );
        settings.insert("http.proxySupport".into(), Value::String("on".into()));
        settings.insert(
            "cursor.general.disableHttp2".into(),
            Value::Bool(!keep_http2),
        );
        settings.insert(
            "http.experimental.systemCertificatesV2".into(),
            Value::Bool(true),
        );
        write_settings_json(&path, &settings)?;

        Ok(Self {
            path,
            previous,
            restored: false,
        })
    }

    fn restore(&mut self) {
        if self.restored {
            return;
        }
        self.restored = true;
        let Ok(mut settings) = read_settings_json(&self.path) else {
            return;
        };
        for (key, original) in &self.previous {
            match original {
                Some(value) => {
                    settings.insert(key.clone(), value.clone());
                }
                None => {
                    settings.remove(key);
                }
            }
        }
        if let Err(error) = write_settings_json(&self.path, &settings) {
            eprintln!("[WARN] 恢复 Cursor settings.json 失败: {error}");
        } else {
            println!(
                "[OK] 已恢复 Cursor settings.json 原始配置: {}",
                self.path.display()
            );
        }
    }
}

impl Drop for CursorSettingsGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

pub async fn run_capture(options: CaptureOptions) -> Result<(), String> {
    let ca_dir = match &options.ca_dir {
        Some(dir) => dir.clone(),
        None => managed_data_dir()
            .map_err(|e| format!("无法解析数据目录: {e}"))?
            .join("ca"),
    };
    let issuer = load_ca_issuer(&ca_dir)?;

    let proxy_listener = bind_proxy_listener(options.requested_port).await?;
    let proxy_addr = proxy_listener
        .local_addr()
        .map_err(|e| format!("读取代理监听地址失败: {e}"))?;
    let proxy_url = format!("http://{proxy_addr}");

    let (client, upstream_desc) =
        build_upstream_client(&options.upstream_proxy, proxy_addr.port()).await?;

    let backend_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("绑定本地捕获后端失败: {e}"))?;
    let backend_addr = backend_listener
        .local_addr()
        .map_err(|e| format!("读取本地捕获后端地址失败: {e}"))?;

    let mut settings_guard = if options.manage_settings {
        Some(CursorSettingsGuard::activate(
            &proxy_url,
            options.keep_http2,
            options.force_settings,
        )?)
    } else {
        None
    };

    let state = AppState {
        client,
        engine: Arc::new(Mutex::new(CaptureEngine::new("live_proxy"))),
        out_dir: options.out_dir.clone(),
        prompt_dir: options.prompt_dir.clone(),
        keep_http2: options.keep_http2,
    };

    let router = Router::new()
        .fallback(handle_proxy_request)
        .layer(DefaultBodyLimit::disable())
        .with_state(state);

    let (backend_stop_tx, backend_stop_rx) = oneshot::channel::<()>();
    let backend_task = tokio::spawn(async move {
        let server = axum::serve(backend_listener, router).with_graceful_shutdown(async move {
            let _ = backend_stop_rx.await;
        });
        if let Err(error) = server.await {
            eprintln!("[ERR] 本地捕获后端异常退出: {error}");
        }
    });

    let (proxy_stop_tx, proxy_stop_rx) = oneshot::channel::<()>();
    let authority = RcgenAuthority::new(issuer, 1_000, aws_lc_rs::default_provider());
    let proxy = Proxy::builder()
        .with_listener(proxy_listener)
        .with_ca(authority)
        .with_rustls_connector(aws_lc_rs::default_provider())
        .with_http_handler(CaptureRelay {
            backend: backend_addr,
        })
        .with_graceful_shutdown(async move {
            let _ = proxy_stop_rx.await;
        })
        .build()
        .map_err(|e| format!("构建 MITM 代理失败: {e}"))?;

    let proxy_task = tokio::spawn(async move {
        if let Err(error) = proxy.start().await {
            eprintln!("[ERR] MITM 代理异常退出: {error}");
        }
    });

    println!("================================================================");
    println!("cursor-prompt-sync 抓包代理已启动");
    println!("  本地代理地址 : {proxy_url}");
    println!("  上游网络模式 : {upstream_desc}");
    println!("  CA 证书目录  : {}", ca_dir.display());
    println!("  捕获输出目录 : {}", options.out_dir.display());
    println!("  对比基准目录 : {}", options.prompt_dir.display());
    println!(
        "  HTTP/2 降级  : {}",
        if options.keep_http2 {
            "关闭 (--keep-http2)"
        } else {
            "开启 (GetServerConfig 仅覆盖 http2_config=1)"
        }
    );
    if options.manage_settings {
        println!("  Cursor 配置  : 已临时写入 settings.json，按 Ctrl+C 自动恢复");
    } else {
        println!("  Cursor 配置  : 未自动修改 (--no-settings)，请手动将代理指向 {proxy_url}");
    }
    println!("  安全声明     : 仅透明转发官方流量，不记录或落盘 Authorization / Cookie 等凭据");
    println!("----------------------------------------------------------------");
    println!("接下来请用正版订阅账号在 Cursor 中依次发起请求 (建议每模式触发至少 1 次工具调用以采集工具清单):");
    println!("  1. Agent 模式      -> 提问如: 请读一下 Cargo.toml 的前 5 行");
    println!("  2. Ask 模式        -> 切换 Ask 提问如: 请读一下 Cargo.toml 说明项目名称");
    println!("  3. Plan 模式       -> 切换 Plan 提问如: 规划给工具加一个版本号输出");
    println!("  4. Debug 模式      -> 切换 Debug 提问如: 排查一个启动问题");
    println!("  5. Multitask 模式  -> 如有入口，触发一次 Multitask 请求");
    println!("  6. Subagent 模式   -> 在 Agent 中要求启动子代理检查文件");
    println!("  7. Compaction 模式 -> 在对话中发送 /summarize");
    println!("按 Ctrl+C 结束抓包并自动恢复 Cursor settings.json");
    println!("================================================================");

    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("[WARN] 等待 Ctrl+C 信号失败: {error}");
    }
    println!();
    println!("[INFO] 正在停止代理并恢复配置...");

    let _ = proxy_stop_tx.send(());
    let _ = backend_stop_tx.send(());
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), proxy_task).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), backend_task).await;

    if let Some(mut guard) = settings_guard.take() {
        guard.restore();
    }
    Ok(())
}

async fn handle_proxy_request(
    State(state): State<AppState>,
    request: AxumRequest<Body>,
) -> AxumResponse<Body> {
    let path = request.uri().path().to_string();
    let result = match path.as_str() {
        "/aiserver.v1.BidiService/BidiAppend" => handle_bidi_append(state, request).await,
        "/aiserver.v1.InferenceService/RunInferenceSSE" => {
            handle_run_inference_sse(state, request).await
        }
        "/aiserver.v1.InferenceService/RunInference" => {
            handle_run_inference_bidi(state, request).await
        }
        "/aiserver.v1.InferenceService/Stream" => handle_inference_stream(state, request).await,
        "/agent.v1.AgentService/RunSSE" => handle_run_sse(state, request).await,
        "/agent.v1.AgentService/Run" => handle_agent_run(state, request).await,
        "/aiserver.v1.AiService/GetServerConfig"
        | "/aiserver.v1.ServerConfigService/GetServerConfig" => {
            handle_server_config(state, request).await
        }
        _ => forward_passthrough(state, request).await,
    };

    match result {
        Ok(response) => response,
        Err(error) => {
            eprintln!("[ERR] 转发请求失败 ({path}): {error}");
            let mut resp = AxumResponse::new(Body::from(format!("upstream error: {error}")));
            *resp.status_mut() = StatusCode::BAD_GATEWAY;
            resp
        }
    }
}

async fn handle_bidi_append(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let content_encoding = header_str(&parts.headers, header::CONTENT_ENCODING).map(str::to_string);
    let body_bytes = to_bytes(body, 64 * 1024 * 1024)
        .await
        .map_err(|e| format!("read BidiAppend body: {e}"))?;

    if let Ok(req) =
        decode_unary_message::<ai::BidiAppendRequest>(&body_bytes, content_encoding.as_deref())
    {
        if let Ok((req_id, payload)) = bidi_append_payload(&req) {
            let mut handled_inference = false;
            if !payload.is_empty() {
                if let Ok(inf_msg) = RunInferenceClientMessage::decode(payload.as_slice()) {
                    if state.is_inference_session(&req_id)
                        || looks_like_inference_client_message(&inf_msg)
                    {
                        handled_inference = true;
                        state.handle_inference_client_message(&req_id, &inf_msg);
                    }
                }
            }
            if !handled_inference {
                if let Ok(decoded) = bidi::decode(&req) {
                    state.handle_client_message(&decoded.request_id, &decoded.message);
                }
            }
        }
    }

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);
    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(body_bytes)
        .send()
        .await
        .map_err(|e| format!("send BidiAppend upstream: {e}"))?;

    build_streaming_response(upstream)
}

async fn handle_run_inference_sse(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let content_encoding = header_str(&parts.headers, header::CONTENT_ENCODING).map(str::to_string);
    let body_bytes = to_bytes(body, 16 * 1024 * 1024)
        .await
        .map_err(|e| format!("read RunInferenceSSE body: {e}"))?;

    let request_id =
        decode_unary_message::<pb::BidiRequestId>(&body_bytes, content_encoding.as_deref())
            .map(|msg| msg.request_id)
            .unwrap_or_else(|_| format!("inf-sse-{}", uuid::Uuid::new_v4()));
    state.mark_inference_session(&request_id);

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);
    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(body_bytes)
        .send()
        .await
        .map_err(|e| format!("send RunInferenceSSE upstream: {e}"))?;

    println!(
        "[STREAM] RunInferenceSSE request_id={} status={}",
        &request_id[..request_id.len().min(12)],
        upstream.status()
    );
    build_streaming_response(upstream)
}

async fn handle_run_inference_bidi(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let request_id = format!("inf-bidi-{}", uuid::Uuid::new_v4());
    state.mark_inference_session(&request_id);

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);

    let state_req = state.clone();
    let req_id_clone = request_id.clone();
    let tapped_req_stream = async_stream::stream! {
        let mut incoming = body.into_data_stream();
        let mut decoder = ConnectFrameStream::new();
        while let Some(item) = incoming.next().await {
            match item {
                Ok(chunk) => {
                    for frame in decoder.push(&chunk).into_iter().flatten() {
                        if frame.is_end_stream() {
                            continue;
                        }
                        if let Ok(msg) = RunInferenceClientMessage::decode(frame.payload.as_slice()) {
                            state_req.handle_inference_client_message(&req_id_clone, &msg);
                        }
                    }
                    yield Ok::<Bytes, std::io::Error>(chunk);
                }
                Err(error) => {
                    yield Err(std::io::Error::other(error));
                    return;
                }
            }
        }
    };

    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(tapped_req_stream))
        .send()
        .await
        .map_err(|e| format!("send RunInference upstream: {e}"))?;

    println!(
        "[STREAM] RunInference request_id={} status={}",
        &request_id[..request_id.len().min(12)],
        upstream.status()
    );
    build_streaming_response(upstream)
}

async fn handle_inference_stream(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let content_encoding = header_str(&parts.headers, header::CONTENT_ENCODING).map(str::to_string);
    let body_bytes = to_bytes(body, 64 * 1024 * 1024)
        .await
        .map_err(|e| format!("read InferenceService/Stream body: {e}"))?;

    let request_id = format!("inf-stream-{}", uuid::Uuid::new_v4());
    if let Ok(stream_req) =
        decode_unary_message::<InferenceStreamRequest>(&body_bytes, content_encoding.as_deref())
    {
        state.handle_inference_stream_request(&request_id, &stream_req);
    }

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);
    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(body_bytes)
        .send()
        .await
        .map_err(|e| format!("send InferenceService/Stream upstream: {e}"))?;

    println!(
        "[STREAM] InferenceService/Stream request_id={} status={}",
        &request_id[..request_id.len().min(12)],
        upstream.status()
    );
    build_streaming_response(upstream)
}

async fn handle_run_sse(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let content_encoding = header_str(&parts.headers, header::CONTENT_ENCODING).map(str::to_string);
    let body_bytes = to_bytes(body, 16 * 1024 * 1024)
        .await
        .map_err(|e| format!("read RunSSE body: {e}"))?;

    let request_id =
        decode_unary_message::<pb::BidiRequestId>(&body_bytes, content_encoding.as_deref())
            .map(|msg| msg.request_id)
            .unwrap_or_else(|_| format!("sse-{}", uuid::Uuid::new_v4()));
    state.handle_run_sse_request(&request_id);

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);
    force_identity_accept(&mut headers);

    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(body_bytes)
        .send()
        .await
        .map_err(|e| format!("send RunSSE upstream: {e}"))?;

    println!(
        "[STREAM] RunSSE request_id={} status={}",
        &request_id[..request_id.len().min(12)],
        upstream.status()
    );
    Ok(build_tapped_server_stream(upstream, state, request_id))
}

async fn handle_agent_run(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let request_id = format!("run-{}", uuid::Uuid::new_v4());

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);
    force_identity_accept(&mut headers);

    let state_req = state.clone();
    let req_id_clone = request_id.clone();
    let tapped_req_stream = async_stream::stream! {
        let mut incoming = body.into_data_stream();
        let mut decoder = ConnectFrameStream::new();
        while let Some(item) = incoming.next().await {
            match item {
                Ok(chunk) => {
                    for frame in decoder.push(&chunk).into_iter().flatten() {
                        if frame.is_end_stream() {
                            continue;
                        }
                        if let Ok(msg) = pb::AgentClientMessage::decode(frame.payload.as_slice()) {
                            state_req.handle_client_message(&req_id_clone, &msg);
                        }
                    }
                    yield Ok::<Bytes, std::io::Error>(chunk);
                }
                Err(error) => {
                    yield Err(std::io::Error::other(error));
                    return;
                }
            }
        }
    };

    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(tapped_req_stream))
        .send()
        .await
        .map_err(|e| format!("send AgentService/Run upstream: {e}"))?;

    Ok(build_tapped_server_stream(upstream, state, request_id))
}

async fn handle_server_config(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    if state.keep_http2 {
        return forward_passthrough(state, request).await;
    }
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let body_bytes = to_bytes(body, 4 * 1024 * 1024)
        .await
        .map_err(|e| format!("read GetServerConfig body: {e}"))?;

    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);
    force_identity_accept(&mut headers);

    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(body_bytes)
        .send()
        .await
        .map_err(|e| format!("send GetServerConfig upstream: {e}"))?;

    let status = upstream.status();
    let mut resp_headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut resp_headers);
    let content_type = header_str(&resp_headers, header::CONTENT_TYPE).map(str::to_string);
    let content_encoding = header_str(&resp_headers, header::CONTENT_ENCODING).map(str::to_string);
    let raw_body = upstream
        .bytes()
        .await
        .map_err(|e| format!("read GetServerConfig upstream response: {e}"))?;

    let final_body = if status.is_success() {
        if let Some((patched, stripped_encoding)) = patch_server_config_disable_http2(
            content_type.as_deref(),
            content_encoding.as_deref(),
            &raw_body,
        ) {
            if stripped_encoding {
                resp_headers.remove(header::CONTENT_ENCODING);
            }
            resp_headers.remove("connect-content-encoding");
            if let Ok(len_val) = HeaderValue::from_str(&patched.len().to_string()) {
                resp_headers.insert(header::CONTENT_LENGTH, len_val);
            }
            Bytes::from(patched)
        } else {
            raw_body
        }
    } else {
        raw_body
    };

    let mut response = AxumResponse::new(Body::from(final_body));
    *response.status_mut() = status;
    *response.headers_mut() = resp_headers;
    Ok(response)
}

async fn forward_passthrough(
    state: AppState,
    request: AxumRequest<Body>,
) -> Result<AxumResponse<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = path_and_query(&parts.uri);
    let url = resolve_upstream_url(&parts.headers, &path_and_query)?;
    let mut headers = parts.headers;
    clean_forward_headers(&mut headers);

    let upstream = state
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await
        .map_err(|e| format!("forward upstream failed: {e}"))?;

    build_streaming_response(upstream)
}

fn build_streaming_response(upstream: reqwest::Response) -> Result<AxumResponse<Body>, String> {
    let status = upstream.status();
    let mut response_headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut response_headers);
    let mut response = AxumResponse::new(Body::from_stream(upstream.bytes_stream()));
    *response.status_mut() = status;
    *response.headers_mut() = response_headers;
    Ok(response)
}

fn build_tapped_server_stream(
    upstream: reqwest::Response,
    state: AppState,
    request_id: String,
) -> AxumResponse<Body> {
    let status = upstream.status();
    let mut response_headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut response_headers);
    let http_gzip = header_str(&response_headers, header::CONTENT_ENCODING)
        .is_some_and(|val| val.to_ascii_lowercase().contains("gzip"));

    let stream = async_stream::stream! {
        let mut upstream_stream = upstream.bytes_stream();
        let mut frame_decoder = ConnectFrameStream::new();
        let mut gz_decoder = http_gzip.then(|| GzDecoder::new(Vec::<u8>::new()));
        let mut gz_consumed = 0usize;

        while let Some(item) = upstream_stream.next().await {
            match item {
                Ok(chunk) => {
                    let decoded_slice: Vec<u8> = if let Some(gz) = gz_decoder.as_mut() {
                        if gz.write_all(&chunk).is_ok() {
                            let _ = gz.flush();
                            let buf = gz.get_ref();
                            let delta = buf[gz_consumed..].to_vec();
                            gz_consumed = buf.len();
                            delta
                        } else {
                            Vec::new()
                        }
                    } else {
                        chunk.to_vec()
                    };

                    if !decoded_slice.is_empty() {
                        for frame in frame_decoder.push(&decoded_slice).into_iter().flatten() {
                            if frame.is_end_stream() {
                                continue;
                            }
                            if let Ok(msg) = pb::AgentServerMessage::decode(frame.payload.as_slice()) {
                                state.handle_server_message(&request_id, &msg);
                            }
                        }
                    }

                    yield Ok::<Bytes, std::io::Error>(chunk);
                }
                Err(error) => {
                    yield Err(std::io::Error::other(error));
                    return;
                }
            }
        }
    };

    let mut response = AxumResponse::new(Body::from_stream(stream));
    *response.status_mut() = status;
    *response.headers_mut() = response_headers;
    response
}

fn print_capture_report(report: &PersistReport) {
    let model = report
        .meta
        .model_id
        .as_deref()
        .or(report.meta.display_name.as_deref())
        .unwrap_or("unknown");
    let prompt_tag = if report.prompt_changed {
        "DIFF"
    } else {
        "SAME"
    };
    let runtime_tag = match (
        report.meta.has_runtime,
        report.meta.runtime_valid,
        report.runtime_changed,
    ) {
        (false, _, _) => "NONE",
        (true, false, _) => "INVALID",
        (true, true, Some(true)) => "DIFF",
        (true, true, _) => "SAME",
    };
    let mode_suffix = if report.meta.mode_inferred {
        " (inferred)"
    } else {
        ""
    };
    println!(
        "[CAPTURE] id={} mode={}{} model={} prompt={} runtime={} tools={} schemas={} ctx={}",
        report.capture_id,
        report.meta.mode,
        mode_suffix,
        model,
        prompt_tag,
        runtime_tag,
        report.meta.allowed_tool_names.len(),
        report.meta.tools_full_count,
        if report.meta.has_request_context {
            "yes"
        } else {
            "no"
        }
    );
    if !report.meta.missing_blob_ids.is_empty() {
        println!(
            "  [WARN] 有 {} 个根消息 Blob 未在本次流中出现 (可能来自历史会话缓存，建议新建对话采集)",
            report.meta.missing_blob_ids.len()
        );
    }
    if !report.tools_added.is_empty() || !report.tools_removed.is_empty() {
        println!(
            "  [TOOLS] 相对本地 modes/{}.json: +{} {:?} / -{} {:?}",
            report.meta.mode,
            report.tools_added.len(),
            report.tools_added,
            report.tools_removed.len(),
            report.tools_removed
        );
    }
    if !report.unknown_catalog_tools.is_empty() {
        println!(
            "  [WARN] 本地 tools.json 缺少以下上游工具定义: {:?}",
            report.unknown_catalog_tools
        );
    }
    for warn in &report.meta.system_warnings {
        println!("  [WARN] {warn}");
    }
    for err in &report.meta.runtime_errors {
        println!("  [WARN] runtime 模板校验: {err}");
    }
    println!("  -> 已保存: {}", report.dir.display());
}

async fn bind_proxy_listener(requested: Option<u16>) -> Result<TcpListener, String> {
    if let Some(port) = requested {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        return TcpListener::bind(addr)
            .await
            .map_err(|e| format!("绑定端口 {addr} 失败: {e}"));
    }
    let default_addr = SocketAddr::from(([127, 0, 0, 1], 15729));
    match TcpListener::bind(default_addr).await {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("绑定随机本地端口失败: {e}")),
    }
}

async fn build_upstream_client(
    mode: &UpstreamProxyMode,
    local_proxy_port: u16,
) -> Result<(reqwest::Client, String), String> {
    let mut builder = reqwest::Client::builder()
        .use_native_tls()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .redirect(reqwest::redirect::Policy::none());

    let desc = match mode {
        UpstreamProxyMode::Direct => {
            builder = builder.no_proxy();
            "直连 (--no-upstream-proxy)".to_string()
        }
        UpstreamProxyMode::Custom(url) => {
            validate_not_self_proxy(url, local_proxy_port)?;
            let proxy = reqwest::Proxy::all(url)
                .map_err(|e| format!("无效上游代理地址 {url}: {e}"))?
                .no_proxy(reqwest::NoProxy::from_string(LOCAL_NO_PROXY));
            builder = builder.proxy(proxy);
            format!("自定义代理 ({url})")
        }
        UpstreamProxyMode::Auto => {
            if let Some((addr, auth)) = read_modelbridge_custom_proxy().await {
                if validate_not_self_proxy(&addr, local_proxy_port).is_ok() {
                    let mut proxy = reqwest::Proxy::all(&addr)
                        .map_err(|e| format!("PrismGate 代理配置无效: {e}"))?
                        .no_proxy(reqwest::NoProxy::from_string(LOCAL_NO_PROXY));
                    if let Some((user, pass)) = auth {
                        proxy = proxy.basic_auth(&user, &pass);
                    }
                    builder = builder.proxy(proxy);
                    format!("PrismGate 持久化代理 ({addr})")
                } else {
                    "系统/环境变量代理".to_string()
                }
            } else {
                "系统/环境变量代理 (自动遵循 HTTP_PROXY / HTTPS_PROXY 与系统代理)".to_string()
            }
        }
    };

    let client = builder
        .build()
        .map_err(|e| format!("构建上游 HTTP 客户端失败: {e}"))?;
    Ok((client, desc))
}

async fn read_modelbridge_custom_proxy() -> Option<(String, Option<(String, String)>)> {
    let db_path = managed_data_dir().ok()?.join("cursor-byok.db");
    if !db_path.is_file() {
        return None;
    }
    let options = SqliteConnectOptions::new()
        .filename(&db_path)
        .read_only(true);
    let pool = SqlitePool::connect_with(options).await.ok()?;
    let row =
        sqlx::query("SELECT value_json FROM service_settings WHERE setting_key = 'proxy_settings'")
            .fetch_optional(&pool)
            .await
            .ok()??;
    let raw: String = row.try_get(0).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    if val.get("mode").and_then(Value::as_str) != Some("custom") {
        return None;
    }
    let address = val
        .get("address")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if address.is_empty() {
        return None;
    }
    let auth = if val
        .get("auth_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let user = val
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let pass = val
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some((user, pass))
    } else {
        None
    };
    pool.close().await;
    Some((address, auth))
}

fn validate_not_self_proxy(address: &str, local_port: u16) -> Result<(), String> {
    let parsed =
        url::Url::parse(address).map_err(|e| format!("解析代理地址失败 ({address}): {e}"))?;
    let is_loopback = match parsed.host() {
        Some(url::Host::Domain(host)) => {
            host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if is_loopback && parsed.port_or_known_default() == Some(local_port) {
        return Err("上游代理不能指向抓包工具自身监听端口".into());
    }
    Ok(())
}

fn load_ca_issuer(ca_dir: &Path) -> Result<Issuer<'static, KeyPair>, String> {
    let cert_path = ca_dir.join("ca.crt");
    let key_path = ca_dir.join("ca.key");
    if !cert_path.is_file() || !key_path.is_file() {
        return Err(format!(
            "未找到本地 CA 证书 ({} / {})。请先启动一次 PrismGate 初始化并信任本地 CA，或用 --ca-dir 指定已有 CA 目录。",
            cert_path.display(),
            key_path.display()
        ));
    }
    let cert = fs::read_to_string(&cert_path)
        .map_err(|e| format!("读取 CA 证书失败 ({}): {e}", cert_path.display()))?;
    let key_pem = fs::read_to_string(&key_path)
        .map_err(|e| format!("读取 CA 私钥失败 ({}): {e}", key_path.display()))?;
    let key = KeyPair::from_pem(&key_pem).map_err(|e| format!("解析 CA 私钥失败: {e}"))?;
    let parsed_pem = pem::parse(&cert).map_err(|e| format!("解析 CA PEM 失败: {e}"))?;
    let (_, x509) = x509_parser::certificate::X509Certificate::from_der(parsed_pem.contents())
        .map_err(|e| format!("解析 CA X.509 证书失败: {e}"))?;
    if x509.public_key().subject_public_key.data.as_ref() != key.public_key_raw() {
        return Err("CA 证书与私钥不匹配".into());
    }
    Issuer::from_ca_cert_pem(&cert, key).map_err(|e| format!("构建 CA Issuer 失败: {e}"))
}

fn is_cursor_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    matches!(
        host.as_str(),
        "api2.cursor.sh" | "api3.cursor.sh" | "api.cursor.com" | "api.origin.cursor.com"
    ) || host.ends_with(".cursor.sh")
}

fn path_and_query(uri: &axum::http::Uri) -> String {
    uri.path_and_query()
        .map_or("/", |value| value.as_str())
        .to_string()
}

fn resolve_upstream_url(headers: &HeaderMap, path_and_query: &str) -> Result<String, String> {
    let Some(raw) = headers.get(UPSTREAM_URL_HEADER) else {
        return Ok(format!("{CURSOR_UPSTREAM_FALLBACK}{path_and_query}"));
    };
    let text = raw
        .to_str()
        .map_err(|e| format!("invalid upstream header: {e}"))?;
    let parsed = url::Url::parse(text).map_err(|e| format!("invalid upstream url: {e}"))?;
    let host = parsed.host_str().unwrap_or_default();
    if parsed.scheme() != "https" || !is_cursor_host(host) {
        return Err("upstream URL must target a Cursor HTTPS host".into());
    }
    Ok(parsed.into())
}

fn clean_forward_headers(headers: &mut HeaderMap) {
    headers.remove(UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    remove_hop_by_hop_headers(headers);
}

fn force_identity_accept(headers: &mut HeaderMap) {
    headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    headers.insert(
        "connect-accept-encoding",
        HeaderValue::from_static("identity"),
    );
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn remove_hop_by_hop_headers(headers: &mut HeaderMap) {
    let connection_headers = headers
        .get(header::CONNECTION)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for name in connection_headers {
        headers.remove(name);
    }
    for name in [
        header::CONNECTION,
        header::PROXY_AUTHENTICATE,
        header::PROXY_AUTHORIZATION,
        header::TE,
        header::TRAILER,
        header::TRANSFER_ENCODING,
        header::UPGRADE,
    ] {
        headers.remove(name);
    }
    headers.remove("keep-alive");
}

fn cursor_settings_path() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "无法解析用户主目录".to_string())?;
    match std::env::consts::OS {
        "macos" => Ok(home.join("Library/Application Support/Cursor/User/settings.json")),
        "windows" => Ok(std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("Cursor/User/settings.json")),
        "linux" => Ok(std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("Cursor/User/settings.json")),
        other => Err(format!("不支持的操作系统平台: {other}")),
    }
}

fn read_settings_json(path: &Path) -> Result<BTreeMap<String, Value>, String> {
    let raw = match fs::read_to_string(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(format!("读取 {} 失败: {error}", path.display())),
    };
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    json5::from_str(&raw).map_err(|e| format!("解析 Cursor settings.json 失败: {e}"))
}

fn write_settings_json(path: &Path, settings: &BTreeMap<String, Value>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
    }
    let mut data = serde_json::to_vec_pretty(settings)
        .map_err(|e| format!("序列化 settings.json 失败: {e}"))?;
    data.push(b'\n');
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &data).map_err(|e| format!("写入临时文件 {} 失败: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("替换 {} 失败: {e}", path.display()))?;
    Ok(())
}

fn has_other_local_proxy(settings: &BTreeMap<String, Value>, own_url: &str) -> bool {
    let Some(existing) = settings.get("http.proxy").and_then(Value::as_str) else {
        return false;
    };
    if existing.trim().is_empty() || existing == own_url {
        return false;
    }
    let enabled = settings.get("http.proxySupport") == Some(&Value::String("on".into()));
    let loopback = url::Url::parse(existing)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|host| matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1"));
    enabled && loopback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_request_is_not_rewritten_and_stays_intercepted() {
        let backend: SocketAddr = "127.0.0.1:45555".parse().unwrap();
        let mut connect_req = HudsuckerRequest::builder()
            .method(Method::CONNECT)
            .uri("api2.cursor.sh:443")
            .body(HudsuckerBody::empty())
            .unwrap();

        rewrite_request_for_backend(backend, &mut connect_req);
        assert_eq!(connect_req.uri().to_string(), "api2.cursor.sh:443");
        assert!(should_intercept_authority(&connect_req));
    }

    #[test]
    fn decrypted_cursor_https_request_routes_to_local_backend() {
        let backend: SocketAddr = "127.0.0.1:45555".parse().unwrap();
        let mut req = HudsuckerRequest::builder()
            .method(Method::POST)
            .uri("https://api2.cursor.sh/agent.v1.AgentService/RunSSE")
            .body(HudsuckerBody::empty())
            .unwrap();

        rewrite_request_for_backend(backend, &mut req);
        assert_eq!(
            req.uri().to_string(),
            "http://127.0.0.1:45555/agent.v1.AgentService/RunSSE"
        );
        assert_eq!(
            req.headers()
                .get(UPSTREAM_URL_HEADER)
                .and_then(|v| v.to_str().ok()),
            Some("https://api2.cursor.sh/agent.v1.AgentService/RunSSE")
        );
    }
}
