//! Configures the local application proxy.
use std::{
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use futures_util::{stream, Stream, TryStreamExt};
use hudsucker::{
    certificate_authority::{CertificateAuthority, RcgenAuthority},
    hyper::{
        body::Body as HttpBody, header, http::uri::Authority, HeaderMap, Method, Request, Response,
        StatusCode, Uri,
    },
    hyper_util::{client::proxy::matcher::Matcher, rt::TokioIo},
    rustls::{crypto::aws_lc_rs, ServerConfig},
    Body, HttpContext, HttpHandler, Proxy, RequestOrResponse,
};
use parking_lot::{Mutex, RwLock};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    api::cursor::proxy::UPSTREAM_URL_HEADER,
    cursor::services::tab::is_tab_path,
    network::NetworkClients,
    store::{ProxySettingsSecret, TabMode},
    Error, Result,
};

use super::ca::LoadedCa;

const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONNECT_RESPONSE_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub struct ProxyRuntime {
    url: Option<String>,
    port: Option<u16>,
    shutdown: CancellationToken,
    stop: Option<DropGuard>,
    task: Option<JoinHandle<()>>,
}

impl ProxyRuntime {
    pub fn new(shutdown: CancellationToken) -> Self {
        Self {
            shutdown,
            ..Self::default()
        }
    }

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
        clients: NetworkClients,
    ) -> Result<(String, u16)> {
        self.start_inner(
            backend,
            ca,
            requested_port,
            tab_mode,
            clients,
            SystemProxySource::System,
        )
        .await
    }

    async fn start_inner(
        &mut self,
        backend: SocketAddr,
        ca: LoadedCa,
        requested_port: u16,
        tab_mode: Arc<RwLock<TabMode>>,
        clients: NetworkClients,
        system_proxy: SystemProxySource,
    ) -> Result<(String, u16)> {
        if let Some(url) = self.url() {
            return Ok((url, self.port.unwrap_or_default()));
        }
        let listener = bind_proxy_listener(requested_port).await?;
        let address = listener.local_addr()?;
        let stop = self.shutdown.child_token();
        if stop.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let authority = Http1Authority(RcgenAuthority::new(
            ca.issuer,
            1_000,
            aws_lc_rs::default_provider(),
        ));
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(authority)
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(CursorRelay {
                backend,
                local_proxy_port: address.port(),
                tab_mode,
                clients,
                system_proxy,
                stop: stop.clone(),
            })
            .with_graceful_shutdown(stop.clone().cancelled_owned())
            .build()
            .map_err(|error| Error::Store(format!("build Cursor proxy: {error}")))?;
        self.stop = Some(stop.drop_guard());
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
        let started = Instant::now();
        self.stop = None;
        self.url = None;
        self.port = None;
        if let Some(task) = self.task.as_mut() {
            match tokio::time::timeout(Duration::from_secs(2), &mut *task).await {
                Ok(Ok(())) => tracing::info!(
                    elapsed_ms = started.elapsed().as_millis(),
                    "Cursor proxy stopped"
                ),
                Ok(Err(error)) => {
                    tracing::warn!(elapsed_ms = started.elapsed().as_millis(), %error, "Cursor proxy task failed")
                }
                Err(_) => {
                    tracing::warn!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "Cursor proxy stop timed out; aborting task"
                    );
                    task.abort();
                    if tokio::time::timeout(Duration::from_millis(250), task)
                        .await
                        .is_err()
                    {
                        tracing::warn!("Cursor proxy task did not finish after abort");
                    }
                }
            }
            self.task = None;
        }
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
enum SystemProxySource {
    System,
    #[cfg(test)]
    Fixed(Arc<Matcher>),
}

impl SystemProxySource {
    fn intercept(
        &self,
        target: &Uri,
    ) -> Option<hudsucker::hyper_util::client::proxy::matcher::Intercept> {
        match self {
            Self::System => Matcher::from_system().intercept(target),
            #[cfg(test)]
            Self::Fixed(matcher) => matcher.intercept(target),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UpstreamProxy {
    Direct,
    Http {
        host: String,
        port: u16,
        basic_auth: Option<String>,
    },
    Socks5 {
        host: String,
        port: u16,
        auth: Option<(String, String)>,
    },
}

#[derive(Clone)]
struct CursorRelay {
    backend: SocketAddr,
    local_proxy_port: u16,
    tab_mode: Arc<RwLock<TabMode>>,
    clients: NetworkClients,
    system_proxy: SystemProxySource,
    stop: CancellationToken,
}

impl CursorRelay {
    async fn handle_passthrough_connect(
        &self,
        mut request: Request<Body>,
        authority: Authority,
    ) -> RequestOrResponse {
        let target_host = strip_ipv6_brackets(authority.host()).to_owned();
        let target_port = authority.port_u16().unwrap_or(443);
        let Ok(target_uri) = Uri::builder()
            .scheme("https")
            .authority(authority.clone())
            .path_and_query("/")
            .build()
        else {
            return status_response(StatusCode::BAD_REQUEST).into();
        };

        let settings = match self.clients.proxy_settings().await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(
                    host = target_host,
                    target_port,
                    kind = proxy_error_kind(&error),
                    "failed to load outbound proxy settings for CONNECT"
                );
                return status_response(StatusCode::BAD_GATEWAY).into();
            }
        };

        let upstream = match resolve_upstream_proxy(
            &settings,
            &self.system_proxy,
            &target_uri,
            self.local_proxy_port,
            self.backend.port(),
        ) {
            Ok(upstream) => upstream,
            Err(error) => {
                tracing::warn!(
                    host = target_host,
                    target_port,
                    kind = error,
                    "failed to resolve upstream proxy for CONNECT"
                );
                return status_response(StatusCode::BAD_GATEWAY).into();
            }
        };

        let (mut server, leftover) = match open_upstream_tunnel(
            &upstream,
            &target_host,
            target_port,
        )
        .await
        {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!(host = target_host, target_port, kind = ?error.kind(), os_error = error.raw_os_error(), "failed to establish passthrough CONNECT tunnel");
                return status_response(StatusCode::BAD_GATEWAY).into();
            }
        };

        let on_upgrade = hudsucker::hyper::upgrade::on(&mut request);
        let stop = self.stop.clone();
        let tunnel = async move {
            let upgraded = match on_upgrade.await {
                Ok(upgraded) => upgraded,
                Err(error) => {
                    tracing::debug!(
                        host = target_host,
                        target_port,
                        cancelled = error.is_canceled(),
                        closed = error.is_closed(),
                        "passthrough CONNECT upgrade failed"
                    );
                    return;
                }
            };
            let mut upgraded = TokioIo::new(upgraded);
            if !leftover.is_empty() {
                if let Err(error) = upgraded.write_all(&leftover).await {
                    tracing::debug!(host = target_host, target_port, kind = ?error.kind(), "failed to write initial CONNECT bytes");
                    return;
                }
            }
            if let Err(error) = tokio::io::copy_bidirectional(&mut upgraded, &mut server).await {
                if !is_expected_tunnel_close(&error) {
                    tracing::debug!(host = target_host, target_port, kind = ?error.kind(), "passthrough CONNECT tunnel closed with error");
                }
            }
        };
        tokio::spawn(async move { stop.run_until_cancelled(tunnel).await });

        Response::new(Body::empty()).into()
    }

    async fn forward_via_clients(&self, request: Request<Body>) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let host = parts.uri.host().unwrap_or_default();
        let client = match self.clients.passthrough_client().await {
            Ok(client) => client,
            Err(error) => {
                tracing::warn!(
                    host,
                    kind = proxy_error_kind(&error),
                    "failed to build passthrough HTTP client"
                );
                return status_response(StatusCode::BAD_GATEWAY);
            }
        };

        let mut headers = parts.headers;
        headers.remove(header::HOST);
        remove_hop_by_hop_headers(&mut headers);

        let mut builder = client
            .request(parts.method.clone(), parts.uri.to_string())
            .headers(headers);
        if let Some(body) = body_to_reqwest(body) {
            builder = builder.body(body);
        }

        let upstream = match builder.send().await {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!(
                    method = %parts.method,
                    host,
                    kind = http_error_kind(&error),
                    connect = error.is_connect(),
                    timeout = error.is_timeout(),
                    status = error.status().map(|status| status.as_u16()),
                    "passthrough upstream request failed"
                );
                return status_response(StatusCode::BAD_GATEWAY);
            }
        };

        let status = upstream.status();
        let mut response_headers = upstream.headers().clone();
        remove_hop_by_hop_headers(&mut response_headers);
        let response_body = if parts.method == Method::HEAD
            || matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED)
        {
            Body::empty()
        } else {
            Body::from_stream(SyncStream::new(
                upstream.bytes_stream().map_err(io::Error::other),
            ))
        };

        let mut response = Response::new(response_body);
        *response.status_mut() = status;
        *response.headers_mut() = response_headers;
        response
    }

    async fn system_proxy_targets_self(&self, target_uri: &Uri) -> bool {
        let Ok(settings) = self.clients.proxy_settings().await else {
            return false;
        };
        if settings.mode.is_custom() {
            return false;
        }
        let Some(intercept) = self.system_proxy.intercept(target_uri) else {
            return false;
        };
        let Some((host, port)) = uri_host_port(intercept.uri()) else {
            return false;
        };
        is_self_proxy_host_port(&host, port, self.local_proxy_port, self.backend.port())
    }

    async fn process_request(&self, mut request: Request<Body>) -> RequestOrResponse {
        if request.method() == Method::CONNECT {
            let Some(authority) = request.uri().authority().cloned() else {
                return status_response(StatusCode::BAD_REQUEST).into();
            };
            if !is_cursor_host(authority.host()) {
                return self.handle_passthrough_connect(request, authority).await;
            }
            return request.into();
        }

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
            tracing::debug!(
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
            return request.into();
        }

        if matches!(original.scheme_str(), Some("http" | "https"))
            && !host.is_empty()
            && !is_loopback_host(host)
            && !is_websocket_upgrade(&request)
        {
            if self.system_proxy_targets_self(&original).await {
                tracing::warn!(
                    host,
                    "ignoring system proxy pointing at PrismGate local port; forwarding directly"
                );
                return request.into();
            }
            return self.forward_via_clients(request).await.into();
        }

        request.into()
    }
}

impl HttpHandler for CursorRelay {
    async fn handle_request(
        &mut self,
        _ctx: &HttpContext,
        request: Request<Body>,
    ) -> RequestOrResponse {
        self.stop
            .run_until_cancelled(self.process_request(request))
            .await
            .unwrap_or_else(|| status_response(StatusCode::SERVICE_UNAVAILABLE).into())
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

struct SyncStream<S>(Mutex<Pin<Box<S>>>);

impl<S> SyncStream<S> {
    fn new(stream: S) -> Self {
        Self(Mutex::new(Box::pin(stream)))
    }
}

impl<S: Stream> Stream for SyncStream<S> {
    type Item = S::Item;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.lock().as_mut().poll_next(cx)
    }
}

fn body_to_reqwest(body: Body) -> Option<reqwest::Body> {
    if body.is_end_stream() {
        return None;
    }
    let stream = stream::unfold(body, |mut body| async move {
        loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await;
            match next {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        if !data.is_empty() {
                            return Some((Ok::<Bytes, io::Error>(data), body));
                        }
                    }
                }
                Some(Err(error)) => {
                    return Some((Err(io::Error::other(error)), body));
                }
                None => return None,
            }
        }
    });
    Some(reqwest::Body::wrap_stream(stream))
}

fn status_response(status: StatusCode) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(Body::empty())
        .expect("static status response is valid")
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
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "proxy-connection",
        "te",
        "trailer",
        "trailers",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
}

fn proxy_error_kind(error: &Error) -> &'static str {
    match error {
        Error::Http(error) => http_error_kind(error),
        Error::Config(_) => "config",
        Error::Database(_) | Error::Store(_) => "store",
        Error::Io(_) => "io",
        _ => "other",
    }
}

fn http_error_kind(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_builder() {
        "builder"
    } else if error.is_body() {
        "body"
    } else if error.is_decode() {
        "decode"
    } else if error.is_redirect() {
        "redirect"
    } else if error.is_status() {
        "status"
    } else {
        "request"
    }
}

fn resolve_upstream_proxy(
    settings: &ProxySettingsSecret,
    system_proxy: &SystemProxySource,
    target_uri: &Uri,
    local_proxy_port: u16,
    backend_port: u16,
) -> std::result::Result<UpstreamProxy, &'static str> {
    if target_uri.host().is_some_and(is_loopback_host) {
        return Ok(UpstreamProxy::Direct);
    }
    if settings.mode.is_custom() {
        let parsed = url::Url::parse(&settings.address).map_err(|_| "invalid_proxy_address")?;
        let host = parsed
            .host_str()
            .map(strip_ipv6_brackets)
            .filter(|host| !host.is_empty())
            .ok_or("missing_proxy_host")?
            .to_owned();
        let port = parsed
            .port_or_known_default()
            .or_else(|| default_proxy_port(parsed.scheme()))
            .ok_or("unsupported_proxy_scheme")?;
        if is_self_proxy_host_port(&host, port, local_proxy_port, backend_port) {
            tracing::warn!(
                host,
                port,
                "ignoring custom proxy pointing at PrismGate local port"
            );
            return Ok(UpstreamProxy::Direct);
        }
        let credentials = if settings.auth_enabled {
            Some((settings.username.clone(), settings.password.clone()))
        } else if !parsed.username().is_empty() || parsed.password().is_some() {
            Some((
                percent_decode(parsed.username()),
                parsed.password().map(percent_decode).unwrap_or_default(),
            ))
        } else {
            None
        };
        return match parsed.scheme() {
            "http" => Ok(UpstreamProxy::Http {
                host,
                port,
                basic_auth: credentials.map(|(u, p)| format_basic_auth(&u, &p)),
            }),
            "socks5" | "socks5h" => Ok(UpstreamProxy::Socks5 {
                host,
                port,
                auth: credentials,
            }),
            _ => Err("unsupported_proxy_scheme"),
        };
    }

    let Some(intercept) = system_proxy.intercept(target_uri) else {
        return Ok(UpstreamProxy::Direct);
    };
    let uri = intercept.uri();
    let Some((host, port)) = uri_host_port(uri) else {
        return Ok(UpstreamProxy::Direct);
    };
    if is_self_proxy_host_port(&host, port, local_proxy_port, backend_port) {
        tracing::warn!(
            host,
            port,
            "ignoring system proxy pointing at PrismGate local port"
        );
        return Ok(UpstreamProxy::Direct);
    }
    match uri.scheme_str().unwrap_or("http") {
        "http" => Ok(UpstreamProxy::Http {
            host,
            port,
            basic_auth: intercept
                .basic_auth()
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        }),
        "socks5" | "socks5h" => Ok(UpstreamProxy::Socks5 {
            host,
            port,
            auth: intercept
                .raw_auth()
                .map(|(user, pass)| (user.to_owned(), pass.to_owned())),
        }),
        _ => Err("unsupported_system_proxy_scheme"),
    }
}

async fn open_upstream_tunnel(
    upstream: &UpstreamProxy,
    target_host: &str,
    target_port: u16,
) -> io::Result<(TcpStream, Vec<u8>)> {
    tokio::time::timeout(UPSTREAM_CONNECT_TIMEOUT, async {
        match upstream {
            UpstreamProxy::Direct => {
                let stream = TcpStream::connect((target_host, target_port)).await?;
                let _ = stream.set_nodelay(true);
                Ok((stream, Vec::new()))
            }
            UpstreamProxy::Http {
                host,
                port,
                basic_auth,
            } => {
                connect_via_http_proxy(host, *port, basic_auth.as_deref(), target_host, target_port)
                    .await
            }
            UpstreamProxy::Socks5 { host, port, auth } => {
                let stream = connect_via_socks5_proxy(
                    host,
                    *port,
                    auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str())),
                    target_host,
                    target_port,
                )
                .await?;
                Ok((stream, Vec::new()))
            }
        }
    })
    .await
    .map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "upstream CONNECT handshake timed out",
        )
    })?
}

async fn connect_via_http_proxy(
    proxy_host: &str,
    proxy_port: u16,
    basic_auth: Option<&str>,
    target_host: &str,
    target_port: u16,
) -> io::Result<(TcpStream, Vec<u8>)> {
    let mut stream = TcpStream::connect((proxy_host, proxy_port)).await?;
    let _ = stream.set_nodelay(true);
    let authority = format_authority(target_host, target_port);
    let mut request = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some(auth) = basic_auth {
        request.push_str("Proxy-Authorization: ");
        request.push_str(auth);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;

    let mut buffer = Vec::with_capacity(256);
    let mut chunk = [0_u8; 512];
    let header_end = loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "upstream HTTP proxy closed connection during CONNECT handshake",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = find_header_end(&buffer) {
            break end;
        }
        if buffer.len() > MAX_CONNECT_RESPONSE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "upstream HTTP proxy CONNECT response headers exceeded limit",
            ));
        }
    };

    let header_bytes = &buffer[..header_end];
    let status_line = std::str::from_utf8(header_bytes)
        .ok()
        .and_then(|text| text.lines().next())
        .unwrap_or_default()
        .trim_end_matches('\r');
    check_connect_status(status_line)?;
    let leftover = buffer.split_off(header_end);
    Ok((stream, leftover))
}

async fn connect_via_socks5_proxy(
    proxy_host: &str,
    proxy_port: u16,
    auth: Option<(&str, &str)>,
    target_host: &str,
    target_port: u16,
) -> io::Result<TcpStream> {
    let mut stream = TcpStream::connect((proxy_host, proxy_port)).await?;
    let _ = stream.set_nodelay(true);

    if auth.is_some() {
        stream.write_all(&[0x05, 0x02, 0x00, 0x02]).await?;
    } else {
        stream.write_all(&[0x05, 0x01, 0x00]).await?;
    }
    stream.flush().await?;

    let mut method_reply = [0_u8; 2];
    stream.read_exact(&mut method_reply).await?;
    if method_reply[0] != 0x05 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid SOCKS5 greeting version",
        ));
    }
    match method_reply[1] {
        0x00 => {}
        0x02 => {
            let Some((username, password)) = auth else {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "SOCKS5 proxy requested username/password authentication",
                ));
            };
            if username.len() > 255 || password.len() > 255 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "SOCKS5 credentials exceed 255 bytes",
                ));
            }
            let mut sub = Vec::with_capacity(3 + username.len() + password.len());
            sub.push(0x01);
            sub.push(username.len() as u8);
            sub.extend_from_slice(username.as_bytes());
            sub.push(password.len() as u8);
            sub.extend_from_slice(password.as_bytes());
            stream.write_all(&sub).await?;
            stream.flush().await?;

            let mut auth_reply = [0_u8; 2];
            stream.read_exact(&mut auth_reply).await?;
            if auth_reply[0] != 0x01 || auth_reply[1] != 0x00 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "SOCKS5 username/password authentication failed",
                ));
            }
        }
        method => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("SOCKS5 proxy selected unsupported auth method: 0x{method:02x}"),
            ));
        }
    }

    let mut connect_req = Vec::with_capacity(7 + target_host.len());
    connect_req.extend_from_slice(&[0x05, 0x01, 0x00]);
    match target_host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            connect_req.push(0x01);
            connect_req.extend_from_slice(&v4.octets());
        }
        Ok(IpAddr::V6(v6)) => {
            connect_req.push(0x04);
            connect_req.extend_from_slice(&v6.octets());
        }
        Err(_) => {
            if target_host.len() > 255 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "SOCKS5 target hostname exceeds 255 bytes",
                ));
            }
            connect_req.push(0x03);
            connect_req.push(target_host.len() as u8);
            connect_req.extend_from_slice(target_host.as_bytes());
        }
    }
    connect_req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(&connect_req).await?;
    stream.flush().await?;

    let mut reply_head = [0_u8; 4];
    stream.read_exact(&mut reply_head).await?;
    if reply_head[0] != 0x05 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid SOCKS5 connect reply version",
        ));
    }
    if reply_head[1] != 0x00 {
        return Err(io::Error::other(format!(
            "SOCKS5 proxy rejected CONNECT with code 0x{:02x}",
            reply_head[1]
        )));
    }
    match reply_head[3] {
        0x01 => {
            let mut discard = [0_u8; 6];
            stream.read_exact(&mut discard).await?;
        }
        0x04 => {
            let mut discard = [0_u8; 18];
            stream.read_exact(&mut discard).await?;
        }
        0x03 => {
            let mut len = [0_u8; 1];
            stream.read_exact(&mut len).await?;
            let mut discard = vec![0_u8; usize::from(len[0]) + 2];
            stream.read_exact(&mut discard).await?;
        }
        atyp => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid SOCKS5 reply address type: 0x{atyp:02x}"),
            ));
        }
    }

    Ok(stream)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

fn check_connect_status(status_line: &str) -> io::Result<()> {
    let mut parts = status_line.split_ascii_whitespace();
    let status = parts
        .next()
        .filter(|version| version.starts_with("HTTP/"))
        .and_then(|_| parts.next()?.parse::<u16>().ok());
    let Some(status) = status else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid upstream HTTP proxy status line",
        ));
    };
    let kind = match status {
        200..=299 => return Ok(()),
        401 | 403 | 407 => io::ErrorKind::PermissionDenied,
        408 | 504 => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::ConnectionRefused,
    };
    Err(io::Error::new(
        kind,
        format!("upstream HTTP proxy rejected CONNECT with status {status}"),
    ))
}

fn default_proxy_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        "socks5" | "socks5h" => Some(1080),
        _ => None,
    }
}

fn uri_host_port(uri: &Uri) -> Option<(String, u16)> {
    let host = strip_ipv6_brackets(uri.host()?);
    if host.is_empty() {
        return None;
    }
    let port = uri
        .port_u16()
        .or_else(|| default_proxy_port(uri.scheme_str().unwrap_or("http")))?;
    Some((host.to_owned(), port))
}

fn strip_ipv6_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(host)
}

fn format_authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn format_basic_auth(username: &str, password: &str) -> String {
    format!(
        "Basic {}",
        STANDARD.encode(format!("{username}:{password}"))
    )
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_loopback_host(host: &str) -> bool {
    let host = strip_ipv6_brackets(host).trim_end_matches('.');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

fn is_self_proxy_host_port(
    host: &str,
    port: u16,
    local_proxy_port: u16,
    backend_port: u16,
) -> bool {
    is_loopback_host(host)
        && ((local_proxy_port != 0 && port == local_proxy_port)
            || (backend_port != 0 && port == backend_port))
}

fn is_expected_tunnel_close(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
    )
}

fn is_websocket_upgrade(request: &Request<Body>) -> bool {
    request
        .headers()
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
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

    fn test_ca() -> LoadedCa {
        let key_pair = hudsucker::rcgen::KeyPair::generate().unwrap();
        let mut params = hudsucker::rcgen::CertificateParams::default();
        params.is_ca =
            hudsucker::rcgen::IsCa::Ca(hudsucker::rcgen::BasicConstraints::Unconstrained);
        LoadedCa {
            issuer: hudsucker::rcgen::Issuer::new(params, key_pair),
        }
    }

    async fn read_http_head(stream: &mut TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 512];
        let header_end = loop {
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "unexpected EOF while reading HTTP headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(end) = find_header_end(&buf) {
                break end;
            }
        };
        let leftover = buf.split_off(header_end);
        (String::from_utf8_lossy(&buf).into_owned(), leftover)
    }

    async fn spawn_echo_server() -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0_u8; 256];
            let n = socket.read(&mut buf).await.unwrap();
            socket.write_all(&buf[..n]).await.unwrap();
            let _ = socket.shutdown().await;
        });
        (addr, task)
    }

    #[tokio::test]
    async fn shutdown_stops_listener_without_waiting_for_runtime_access() {
        let shutdown = CancellationToken::new();
        let mut runtime = ProxyRuntime::new(shutdown.clone());
        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        runtime
            .start_inner(
                SocketAddr::from(([127, 0, 0, 1], 1)),
                test_ca(),
                0,
                Arc::new(RwLock::new(TabMode::Direct)),
                NetworkClients::new(store),
                SystemProxySource::Fixed(Arc::new(Matcher::builder().build())),
            )
            .await
            .unwrap();
        let port = runtime.port().unwrap();
        shutdown.cancel();
        tokio::time::timeout(Duration::from_secs(2), runtime.task.take().unwrap())
            .await
            .unwrap()
            .unwrap();
        let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        assert_eq!(listener.local_addr().unwrap().port(), port);
    }

    #[test]
    fn connect_errors_classify_without_echoing_upstream_text() {
        assert!(check_connect_status("HTTP/1.1 200 OK").is_ok());
        for (line, expected) in [
            (
                "HTTP/1.1 407 untrusted?details",
                io::ErrorKind::PermissionDenied,
            ),
            ("HTTP/1.1 504 untrusted?details", io::ErrorKind::TimedOut),
            ("untrusted?details", io::ErrorKind::InvalidData),
        ] {
            let error = check_connect_status(line).unwrap_err();
            assert_eq!(error.kind(), expected);
            assert!(!error.to_string().contains("untrusted"));
        }
        let settings = ProxySettingsSecret {
            mode: crate::store::ProxyMode::Custom,
            address: "untrusted://proxy.test:9876/?details".into(),
            ..Default::default()
        };
        let target = "https://example.test/".parse().unwrap();
        let system = SystemProxySource::Fixed(Arc::new(Matcher::builder().build()));
        assert_eq!(
            resolve_upstream_proxy(&settings, &system, &target, 1, 2),
            Err("unsupported_proxy_scheme")
        );
    }

    #[test]
    fn resolve_upstream_proxy_enforces_loopback_and_self_loop_guards() {
        let default_settings = ProxySettingsSecret::default();
        let fixed_matcher = SystemProxySource::Fixed(Arc::new(
            Matcher::builder()
                .https("http://127.0.0.1:10808")
                .no("bypassed.test")
                .build(),
        ));

        let external: Uri = "https://cursor-cdn.com:443/".parse().unwrap();
        assert_eq!(
            resolve_upstream_proxy(&default_settings, &fixed_matcher, &external, 64178, 61017)
                .unwrap(),
            UpstreamProxy::Http {
                host: "127.0.0.1".into(),
                port: 10808,
                basic_auth: None,
            }
        );

        let bypassed: Uri = "https://bypassed.test:443/".parse().unwrap();
        assert_eq!(
            resolve_upstream_proxy(&default_settings, &fixed_matcher, &bypassed, 64178, 61017)
                .unwrap(),
            UpstreamProxy::Direct
        );

        let loopback: Uri = "https://127.0.0.1:8443/".parse().unwrap();
        assert_eq!(
            resolve_upstream_proxy(&default_settings, &fixed_matcher, &loopback, 64178, 61017)
                .unwrap(),
            UpstreamProxy::Direct
        );

        assert_eq!(
            resolve_upstream_proxy(&default_settings, &fixed_matcher, &external, 10808, 61017)
                .unwrap(),
            UpstreamProxy::Direct
        );
        assert_eq!(
            resolve_upstream_proxy(&default_settings, &fixed_matcher, &external, 64178, 10808)
                .unwrap(),
            UpstreamProxy::Direct
        );

        let custom_socks = ProxySettingsSecret {
            mode: crate::store::ProxyMode::Custom,
            address: "socks5h://user:p%40ss@127.0.0.1:10808".into(),
            auth_enabled: false,
            username: String::new(),
            password: String::new(),
        };
        assert_eq!(
            resolve_upstream_proxy(&custom_socks, &fixed_matcher, &external, 64178, 61017).unwrap(),
            UpstreamProxy::Socks5 {
                host: "127.0.0.1".into(),
                port: 10808,
                auth: Some(("user".into(), "p@ss".into())),
            }
        );
    }

    #[tokio::test]
    async fn passthrough_connect_chains_through_upstream_http_proxy_with_auth() {
        let (echo_addr, echo_task) = spawn_echo_server().await;
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let expected_auth = format_basic_auth("alice", "s3cret");
        let expected_auth_clone = expected_auth.clone();
        let upstream_task = tokio::spawn(async move {
            let (mut client, _) = upstream_listener.accept().await.unwrap();
            let (head, leftover) = read_http_head(&mut client).await;
            assert!(head.starts_with("CONNECT cursor-cdn.com:443 HTTP/1.1\r\n"));
            assert!(head.contains(&format!("Proxy-Authorization: {expected_auth_clone}\r\n")));
            let mut target = TcpStream::connect(echo_addr).await.unwrap();
            client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            if !leftover.is_empty() {
                target.write_all(&leftover).await.unwrap();
            }
            let _ = tokio::io::copy_bidirectional(&mut client, &mut target).await;
        });

        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        store
            .set_proxy_settings(crate::store::ProxySettingsInput {
                mode: crate::store::ProxyMode::Custom,
                address: format!("http://{upstream_addr}"),
                auth_enabled: true,
                username: "alice".into(),
                password: Some("s3cret".into()),
            })
            .await
            .unwrap();
        let clients = NetworkClients::new(store);
        let mut runtime = ProxyRuntime::default();
        let (_, port) = runtime
            .start_inner(
                SocketAddr::from(([127, 0, 0, 1], 1)),
                test_ca(),
                0,
                Arc::new(RwLock::new(TabMode::Direct)),
                clients,
                SystemProxySource::Fixed(Arc::new(Matcher::builder().build())),
            )
            .await
            .unwrap();

        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        client
            .write_all(b"CONNECT cursor-cdn.com:443 HTTP/1.1\r\nHost: cursor-cdn.com:443\r\n\r\n")
            .await
            .unwrap();
        let (head, _) = read_http_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");

        client.write_all(b"hello-via-http-proxy").await.unwrap();
        let mut echoed = [0_u8; 20];
        client.read_exact(&mut echoed).await.unwrap();
        assert_eq!(&echoed, b"hello-via-http-proxy");

        drop(client);
        echo_task.await.unwrap();
        upstream_task.await.unwrap();
        runtime.stop().await;
    }

    #[tokio::test]
    async fn passthrough_connect_chains_through_upstream_socks5_proxy_with_auth() {
        let (echo_addr, echo_task) = spawn_echo_server().await;
        let socks_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks_listener.local_addr().unwrap();
        let socks_task = tokio::spawn(async move {
            let (mut client, _) = socks_listener.accept().await.unwrap();
            let mut greeting = [0_u8; 4];
            client.read_exact(&mut greeting).await.unwrap();
            assert_eq!(greeting, [0x05, 0x02, 0x00, 0x02]);
            client.write_all(&[0x05, 0x02]).await.unwrap();

            let mut auth_head = [0_u8; 2];
            client.read_exact(&mut auth_head).await.unwrap();
            assert_eq!(auth_head[0], 0x01);
            let mut user = vec![0_u8; usize::from(auth_head[1])];
            client.read_exact(&mut user).await.unwrap();
            let mut pass_len = [0_u8; 1];
            client.read_exact(&mut pass_len).await.unwrap();
            let mut pass = vec![0_u8; usize::from(pass_len[0])];
            client.read_exact(&mut pass).await.unwrap();
            assert_eq!(user, b"bob");
            assert_eq!(pass, b"pw");
            client.write_all(&[0x01, 0x00]).await.unwrap();

            let mut req_head = [0_u8; 5];
            client.read_exact(&mut req_head).await.unwrap();
            assert_eq!(&req_head[..4], &[0x05, 0x01, 0x00, 0x03]);
            let mut domain = vec![0_u8; usize::from(req_head[4])];
            client.read_exact(&mut domain).await.unwrap();
            let mut port_bytes = [0_u8; 2];
            client.read_exact(&mut port_bytes).await.unwrap();
            assert_eq!(domain, b"marketplace.cursorapi.com");
            assert_eq!(u16::from_be_bytes(port_bytes), 443);

            let mut target = TcpStream::connect(echo_addr).await.unwrap();
            client
                .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut target).await;
        });

        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        store
            .set_proxy_settings(crate::store::ProxySettingsInput {
                mode: crate::store::ProxyMode::Custom,
                address: format!("socks5h://{socks_addr}"),
                auth_enabled: true,
                username: "bob".into(),
                password: Some("pw".into()),
            })
            .await
            .unwrap();
        let clients = NetworkClients::new(store);
        let mut runtime = ProxyRuntime::default();
        let (_, port) = runtime
            .start_inner(
                SocketAddr::from(([127, 0, 0, 1], 1)),
                test_ca(),
                0,
                Arc::new(RwLock::new(TabMode::Direct)),
                clients,
                SystemProxySource::Fixed(Arc::new(Matcher::builder().build())),
            )
            .await
            .unwrap();

        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        client
            .write_all(
                b"CONNECT marketplace.cursorapi.com:443 HTTP/1.1\r\nHost: marketplace.cursorapi.com:443\r\n\r\n",
            )
            .await
            .unwrap();
        let (head, _) = read_http_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");

        client.write_all(b"hello-via-socks5").await.unwrap();
        let mut echoed = [0_u8; 16];
        client.read_exact(&mut echoed).await.unwrap();
        assert_eq!(&echoed, b"hello-via-socks5");

        drop(client);
        echo_task.await.unwrap();
        socks_task.await.unwrap();
        runtime.stop().await;
    }

    #[tokio::test]
    async fn passthrough_connect_uses_system_proxy_in_default_mode_and_returns_502_on_rejection() {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let upstream_task = tokio::spawn(async move {
            let (mut client, _) = upstream_listener.accept().await.unwrap();
            let (head, _) = read_http_head(&mut client).await;
            assert!(head.starts_with("CONNECT downloads.cursor.com:443 HTTP/1.1\r\n"));
            client
                .write_all(
                    b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
                )
                .await
                .unwrap();
        });

        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        let clients = NetworkClients::new(store);
        let matcher = Matcher::builder()
            .https(format!("http://{upstream_addr}"))
            .build();
        let mut runtime = ProxyRuntime::default();
        let (_, port) = runtime
            .start_inner(
                SocketAddr::from(([127, 0, 0, 1], 1)),
                test_ca(),
                0,
                Arc::new(RwLock::new(TabMode::Direct)),
                clients,
                SystemProxySource::Fixed(Arc::new(matcher)),
            )
            .await
            .unwrap();

        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        client
            .write_all(
                b"CONNECT downloads.cursor.com:443 HTTP/1.1\r\nHost: downloads.cursor.com:443\r\n\r\n",
            )
            .await
            .unwrap();
        let (head, _) = read_http_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 502"), "{head}");

        upstream_task.await.unwrap();
        runtime.stop().await;
    }

    #[tokio::test]
    async fn passthrough_http_request_forwards_through_custom_upstream_proxy_without_decompressing()
    {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let raw_payload = b"raw-gzip-payload";
        let upstream_task = tokio::spawn(async move {
            let (mut client, _) = upstream_listener.accept().await.unwrap();
            let (head, mut body) = read_http_head(&mut client).await;
            assert!(
                head.starts_with("POST http://example.test/aiserver.v1.DashboardService/ListMarketplaces HTTP/1.1\r\n"),
                "{head}"
            );
            while body.len() < 4 {
                let mut chunk = [0_u8; 16];
                let n = client.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                body.extend_from_slice(&chunk[..n]);
            }
            assert_eq!(&body[..4], b"ping");
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                raw_payload.len()
            );
            client.write_all(response.as_bytes()).await.unwrap();
            client.write_all(raw_payload).await.unwrap();
        });

        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        store
            .set_proxy_settings(crate::store::ProxySettingsInput {
                mode: crate::store::ProxyMode::Custom,
                address: format!("http://{upstream_addr}"),
                auth_enabled: false,
                username: String::new(),
                password: None,
            })
            .await
            .unwrap();
        let clients = NetworkClients::new(store);
        let mut runtime = ProxyRuntime::default();
        let (_, port) = runtime
            .start_inner(
                SocketAddr::from(([127, 0, 0, 1], 1)),
                test_ca(),
                0,
                Arc::new(RwLock::new(TabMode::Direct)),
                clients,
                SystemProxySource::Fixed(Arc::new(Matcher::builder().build())),
            )
            .await
            .unwrap();

        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        client
            .write_all(
                b"POST http://example.test/aiserver.v1.DashboardService/ListMarketplaces HTTP/1.1\r\nHost: example.test\r\nContent-Length: 4\r\nConnection: close\r\n\r\nping",
            )
            .await
            .unwrap();
        let (head, mut body) = read_http_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(
            head.to_ascii_lowercase().contains("content-encoding: gzip"),
            "{head}"
        );
        while body.len() < raw_payload.len() {
            let mut chunk = [0_u8; 64];
            let n = client.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            body.extend_from_slice(&chunk[..n]);
        }
        assert_eq!(body.as_slice(), raw_payload);

        upstream_task.await.unwrap();
        runtime.stop().await;
    }

    #[tokio::test]
    async fn non_local_cursor_rpc_routes_through_upstream_proxy_client() {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let upstream_task = tokio::spawn(async move {
            let (mut client, _) = upstream_listener.accept().await.unwrap();
            let (head, _) = read_http_head(&mut client).await;
            assert!(
                head.starts_with("CONNECT api2.cursor.sh:443 HTTP/1.1\r\n"),
                "{head}"
            );
            client
                .write_all(
                    b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
                )
                .await
                .unwrap();
        });

        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        store
            .set_proxy_settings(crate::store::ProxySettingsInput {
                mode: crate::store::ProxyMode::Custom,
                address: format!("http://{upstream_addr}"),
                auth_enabled: false,
                username: String::new(),
                password: None,
            })
            .await
            .unwrap();
        let relay = CursorRelay {
            backend: SocketAddr::from(([127, 0, 0, 1], 61017)),
            local_proxy_port: 64178,
            tab_mode: Arc::new(RwLock::new(TabMode::Direct)),
            clients: NetworkClients::new(store),
            system_proxy: SystemProxySource::Fixed(Arc::new(Matcher::builder().build())),
            stop: CancellationToken::new(),
        };
        let request = Request::builder()
            .method(Method::POST)
            .uri("https://api2.cursor.sh/aiserver.v1.DashboardService/ListMarketplacePlugins")
            .body(Body::empty())
            .unwrap();

        let result = relay.process_request(request).await;
        match result {
            RequestOrResponse::Response(response) => {
                assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
            }
            RequestOrResponse::Request(_) => {
                panic!("expected non-local Cursor RPC to be forwarded via NetworkClients");
            }
        }

        upstream_task.await.unwrap();
    }
}
