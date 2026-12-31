//! Selects local handling or the configured official Cursor upstream.
use std::time::{Duration, Instant};

use axum::{
    body::{to_bytes, Body, Bytes},
    extract::Extension,
    http::{header, Method, Request, Response, StatusCode},
};
use tokio::time::{sleep, timeout};

use super::metadata_cache::{MetadataCache, RequestKey};
use crate::{Error, Result};

const CURSOR_UPSTREAM: &str = "https://api2.cursor.sh";
const PLUGINS_PATH: &str = "/aiserver.v1.DashboardService/GetEffectiveUserPlugins";
const METADATA_TIMEOUT: Duration = Duration::from_secs(5);
const PLUGIN_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(4);
const PLUGIN_BACKOFF: Duration = Duration::from_millis(150);
pub const UPSTREAM_URL_HEADER: &str = "x-server-upstream-url";

#[derive(Clone)]
pub struct CursorProxy {
    clients: crate::network::NetworkClients,
    upstream: String,
    metadata: MetadataCache,
}

#[derive(Clone)]
pub struct BufferedResponse {
    pub status: axum::http::StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: Bytes,
}

impl BufferedResponse {
    pub fn into_response(self) -> Response<Body> {
        let body = self.body.clone();
        self.with_body(body)
    }

    pub fn with_body(mut self, body: Bytes) -> Response<Body> {
        self.headers.insert(
            header::CONTENT_LENGTH,
            body.len()
                .to_string()
                .parse()
                .expect("body length is always a valid header value"),
        );
        let mut response = Response::new(Body::from(body));
        *response.status_mut() = self.status;
        *response.headers_mut() = self.headers;
        response
    }
}

impl CursorProxy {
    #[cfg(test)]
    pub(crate) fn with_upstream(clients: crate::network::NetworkClients, upstream: String) -> Self {
        Self {
            upstream,
            ..Self::cursor(clients)
        }
    }

    pub fn cursor(clients: crate::network::NetworkClients) -> Self {
        Self {
            clients,
            upstream: CURSOR_UPSTREAM.into(),
            metadata: MetadataCache::default(),
        }
    }

    async fn client(&self) -> Result<reqwest::Client> {
        self.clients.cursor_client().await
    }
}

pub async fn forward(
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    forward_request(&proxy, request, None).await
}

pub(crate) async fn forward_to_service(
    proxy: &CursorProxy,
    request: Request<Body>,
    service_url: &str,
) -> Result<Response<Body>> {
    forward_request(proxy, request, Some(service_url)).await
}

async fn forward_request(
    proxy: &CursorProxy,
    request: Request<Body>,
    service_url: Option<&str>,
) -> Result<Response<Body>> {
    let started = Instant::now();
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    let target = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str());
    let url = match service_url {
        Some(service_url) => format!("{}{}", service_url.trim_end_matches('/'), target),
        None => upstream_url(&parts.headers, &proxy.upstream, target)?,
    };

    let mut headers = parts.headers;
    headers.remove(UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    remove_hop_by_hop_headers(&mut headers);

    let query_plugins = service_url.is_none() && is_plugin_query(&parts.method, path, &url);
    let client = proxy.client().await?;
    let request = client.request(parts.method.clone(), url).headers(headers);
    let upstream = if query_plugins {
        let body = timeout(PLUGIN_ATTEMPT_TIMEOUT, to_bytes(body, 256 * 1024))
            .await
            .map_err(|_| Error::Protocol("plugin query body timed out".into()))?
            .map_err(|_| Error::Protocol("cannot read plugin query body".into()))?;
        send_plugin_query(request.timeout(PLUGIN_ATTEMPT_TIMEOUT).body(body)).await
    } else {
        request
            .body(reqwest::Body::wrap_stream(body.into_data_stream()))
            .send()
            .await
    };

    let upstream = match upstream {
        Ok(response) => response,
        Err(error) => {
            let error = error.without_url();
            tracing::error!(
                method = %parts.method,
                path,
                elapsed_ms = started.elapsed().as_millis(),
                connect = error.is_connect(),
                timeout = error.is_timeout(),
                %error,
                "Cursor upstream request failed"
            );
            return Err(error.into());
        }
    };

    let status = upstream.status();
    let mut response_headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut response_headers);
    let mut response = Response::new(Body::from_stream(upstream.bytes_stream()));
    *response.status_mut() = status;
    *response.headers_mut() = response_headers;

    tracing::debug!(
        method = %parts.method,
        path,
        %status,
        elapsed_ms = started.elapsed().as_millis(),
        "forwarded Cursor backend request"
    );
    Ok(response)
}

fn is_plugin_query(method: &Method, path: &str, url: &str) -> bool {
    method == Method::POST
        && path == PLUGINS_PATH
        && reqwest::Url::parse(url).is_ok_and(|target| target.path() == PLUGINS_PATH)
}

fn transient_io_error(mut error: &(dyn std::error::Error + 'static)) -> bool {
    use std::io::ErrorKind;
    loop {
        if let Some(cause) = error.downcast_ref::<std::io::Error>() {
            return matches!(
                cause.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::ConnectionRefused
                    | ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::TimedOut
            );
        }
        let Some(cause) = error.source() else {
            return false;
        };
        error = cause;
    }
}

async fn send_plugin_query(request: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    let Some(first) = request.try_clone() else {
        return request.send().await;
    };
    let result = first.send().await;
    let transient = match &result {
        Ok(response) => {
            matches!(
                response.status(),
                StatusCode::BAD_GATEWAY
                    | StatusCode::SERVICE_UNAVAILABLE
                    | StatusCode::GATEWAY_TIMEOUT
            ) && !response.headers().contains_key(header::RETRY_AFTER)
                && !response.headers().contains_key(header::WWW_AUTHENTICATE)
                && !response.headers().contains_key("grpc-status")
        }
        Err(error) => error.is_timeout() || transient_io_error(error),
    };
    if !transient {
        return result;
    }
    drop(result);
    tracing::debug!("retrying Cursor plugin query after transient failure");
    sleep(PLUGIN_BACKOFF).await;
    request.send().await
}

pub async fn forward_buffered(
    proxy: &CursorProxy,
    request: Request<Body>,
) -> Result<BufferedResponse> {
    let (client, request) = buffered_request(proxy, request).await?;
    send_buffered(client, request).await
}

pub(crate) async fn forward_metadata<T>(
    proxy: &CursorProxy,
    request: Request<Body>,
    prepare: impl Fn(BufferedResponse) -> Result<T> + Send + 'static,
) -> Result<T> {
    timeout(METADATA_TIMEOUT, async {
        let uri = request.uri().clone();
        let (client, request) = buffered_request(proxy, request).await?;
        let key = RequestKey::new(&uri, &request);
        proxy
            .metadata
            .resolve(key, send_buffered(client, request), prepare)
            .await
    })
    .await
    .map_err(|_| {
        tracing::debug!(
            timeout_ms = METADATA_TIMEOUT.as_millis(),
            "Cursor metadata request timed out"
        );
        Error::Protocol("Cursor metadata request timed out".into())
    })?
}

async fn buffered_request(
    proxy: &CursorProxy,
    request: Request<Body>,
) -> Result<(reqwest::Client, reqwest::Request)> {
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str());
    let url = upstream_url(&parts.headers, &proxy.upstream, path)?;
    let mut headers = parts.headers;
    headers.remove(UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    remove_hop_by_hop_headers(&mut headers);
    headers.insert(
        "connect-accept-encoding",
        axum::http::HeaderValue::from_static("identity"),
    );
    headers.insert(
        header::ACCEPT_ENCODING,
        axum::http::HeaderValue::from_static("identity"),
    );
    let body = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| crate::Error::Protocol(format!("cannot read request body: {error}")))?;
    let client = proxy.client().await?;
    let request = client
        .request(parts.method, url)
        .headers(headers)
        .body(body)
        .build()
        .map_err(reqwest::Error::without_url)?;
    Ok((client, request))
}

async fn send_buffered(
    client: reqwest::Client,
    request: reqwest::Request,
) -> Result<BufferedResponse> {
    let upstream = client
        .execute(request)
        .await
        .map_err(reqwest::Error::without_url)?;
    let status = upstream.status();
    let mut headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut headers);
    let body = upstream
        .bytes()
        .await
        .map_err(reqwest::Error::without_url)?;
    Ok(BufferedResponse {
        status,
        headers,
        body,
    })
}

fn upstream_url(headers: &axum::http::HeaderMap, fallback: &str, path: &str) -> Result<String> {
    let Some(value) = headers.get(UPSTREAM_URL_HEADER) else {
        return Ok(format!("{fallback}{path}"));
    };
    let value = value
        .to_str()
        .map_err(|error| crate::Error::Protocol(format!("invalid upstream URL header: {error}")))?;
    let url = reqwest::Url::parse(value)
        .map_err(|error| crate::Error::Protocol(format!("invalid upstream URL: {error}")))?;
    let host = url.host_str().unwrap_or_default();
    if url.scheme() != "https" || !crate::local_app::proxy_host_allowed(host) {
        return Err(crate::Error::Protocol(
            "upstream URL must target a Cursor HTTPS host".into(),
        ));
    }
    Ok(url.into())
}

fn remove_hop_by_hop_headers(headers: &mut axum::http::HeaderMap) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_retry_distinguishes_disconnects_from_permanent_errors() {
        use std::io::{Error, ErrorKind};
        assert!(transient_io_error(&Error::from(ErrorKind::ConnectionReset)));
        assert!(transient_io_error(&Error::from(ErrorKind::UnexpectedEof)));
        assert!(!transient_io_error(&Error::from(
            ErrorKind::PermissionDenied
        )));
        assert!(!transient_io_error(&Error::from(ErrorKind::InvalidData)));
    }

    #[test]
    fn retry_requires_both_plugin_paths_and_post() {
        let target = format!("https://example.invalid{PLUGINS_PATH}?variant=1");
        assert!(is_plugin_query(&Method::POST, PLUGINS_PATH, &target));
        assert!(!is_plugin_query(&Method::GET, PLUGINS_PATH, &target));
        for path in [
            "/agent.v1.AgentService/RunSSE",
            "/aiserver.v1.InferenceService/RunInferenceSSE",
            crate::cursor::inference::side_tools::RUN_GENERATE_IMAGE_PATH,
            "/agent.v1.AgentService/UpdateConversationMetadata",
            "/aiserver.v1.AiService/AvailableModels",
        ] {
            assert!(!is_plugin_query(&Method::POST, path, &target));
            assert!(!is_plugin_query(
                &Method::POST,
                PLUGINS_PATH,
                &format!("https://example.invalid{path}")
            ));
        }
    }

    #[tokio::test]
    async fn retries_a_transient_plugin_failure_only_once_and_preserves_the_request() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let app = axum::Router::new().fallback(move |body: Bytes| {
            let index = count.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(body.as_ref(), b"query");
                match index {
                    0 | 2 | 3 => StatusCode::BAD_GATEWAY,
                    1 => StatusCode::OK,
                    4 => StatusCode::FORBIDDEN,
                    _ => panic!("unexpected retry"),
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = format!("http://{}{PLUGINS_PATH}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for expected in [
            StatusCode::OK,
            StatusCode::BAD_GATEWAY,
            StatusCode::FORBIDDEN,
        ] {
            let response = send_plugin_query(
                client
                    .post(target.as_str())
                    .timeout(PLUGIN_ATTEMPT_TIMEOUT)
                    .body("query"),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), expected);
        }
        task.abort();
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }
}
