use std::{
    collections::HashMap,
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::proxy::BufferedResponse;
use crate::{cursor::services::analytics::BOOTSTRAP_STATSIG_PATH, Error, Result};

const MAX_ENTRIES: usize = 16;
const MAX_BODY: usize = 2 * 1024 * 1024;
const FRESHNESS: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct RequestKey {
    account: [u8; 32],
    conditions: [u8; 32],
    max_age: Duration,
}

impl RequestKey {
    pub(super) fn new(uri: &Uri, request: &reqwest::Request) -> Option<Self> {
        if request.method() != Method::POST
            || !matches!(
                uri.path(),
                "/aiserver.v1.AiService/AvailableModels" | BOOTSTRAP_STATSIG_PATH
            )
            || request.url().path() != uri.path()
        {
            return None;
        }
        let headers = request.headers();
        let auth = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
        if auth.strip_prefix("Bearer ")?.trim().is_empty() {
            return None;
        }
        let mut hash = Sha256::new();
        let mut field = |value: &[u8]| {
            hash.update(value.len().to_be_bytes());
            hash.update(value);
        };
        field(uri.path_and_query()?.as_str().as_bytes());
        field(request.url().as_str().as_bytes());
        field(request.body()?.as_bytes()?);
        let mut names = headers.keys().collect::<Vec<_>>();
        names.sort_unstable_by(|left, right| left.as_str().cmp(right.as_str()));
        for name in names {
            if matches!(
                name.as_str(),
                "x-request-id"
                    | "x-client-request-id"
                    | "x-amzn-trace-id"
                    | "traceparent"
                    | "tracestate"
            ) {
                continue;
            }
            for value in headers.get_all(name).iter() {
                field(name.as_str().as_bytes());
                field(value.as_bytes());
            }
        }
        Some(Self {
            account: Sha256::digest(auth.as_bytes()).into(),
            conditions: hash.finalize().into(),
            max_age: freshness(headers),
        })
    }
}

fn freshness(headers: &HeaderMap) -> Duration {
    let mut ttl = FRESHNESS;
    for value in headers.get_all(header::CACHE_CONTROL).iter() {
        for directive in value.to_str().unwrap_or("no-store").split(',') {
            let directive = directive.trim().to_ascii_lowercase();
            if matches!(directive.as_str(), "no-store" | "no-cache") {
                return Duration::ZERO;
            }
            if let Some(age) = directive.strip_prefix("max-age=") {
                ttl = ttl.min(Duration::from_secs(age.parse().unwrap_or(0)));
            }
        }
    }
    let age = headers
        .get(header::AGE)
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    ttl.saturating_sub(Duration::from_secs(age))
}

struct Snapshot {
    refresh_after: Instant,
    refresh_started: AtomicBool,
    expires_at: Instant,
    response: BufferedResponse,
}

impl Snapshot {
    fn from_response(response: &BufferedResponse, max_age: Duration) -> Option<Self> {
        let ttl = max_age.min(freshness(&response.headers));
        if response.status != StatusCode::OK
            || response.body.is_empty()
            || response.body.len() > MAX_BODY
        {
            return None;
        }
        let content_type = match response.headers.get(header::CONTENT_TYPE) {
            None => "application/proto",
            Some(value) => match value.to_str().ok()?.split(';').next()?.trim() {
                "application/proto" => "application/proto",
                "application/connect+proto" => "application/connect+proto",
                "application/x-protobuf" => "application/x-protobuf",
                "application/octet-stream" => "application/octet-stream",
                _ => return None,
            },
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
        let now = Instant::now();
        Some(Self {
            refresh_after: now + ttl / 2,
            refresh_started: AtomicBool::new(ttl.is_zero()),
            expires_at: now + ttl,
            response: BufferedResponse {
                status: StatusCode::OK,
                headers,
                body: response.body.clone(),
            },
        })
    }
}

type Slot = watch::Receiver<Option<Snapshot>>;

#[derive(Clone, Default)]
pub(super) struct MetadataCache {
    entries: Arc<Mutex<HashMap<RequestKey, Slot>>>,
}

enum Lookup {
    Reuse(Slot),
    Fetch(watch::Sender<Option<Snapshot>>),
    Bypass,
}

impl MetadataCache {
    fn lookup(&self, key: RequestKey) -> Lookup {
        if key.max_age.is_zero() {
            return Lookup::Bypass;
        }
        let mut entries = self.entries.lock();
        let now = Instant::now();
        entries.retain(|_, slot| match slot.borrow().as_ref() {
            Some(snapshot) => snapshot.expires_at > now,
            None => slot.has_changed().is_ok(),
        });
        if let Some(slot) = entries.get(&key) {
            return Lookup::Reuse(slot.clone());
        }
        if entries.len() == MAX_ENTRIES {
            return Lookup::Bypass;
        }
        let (sender, slot) = watch::channel(None);
        entries.insert(key, slot);
        Lookup::Fetch(sender)
    }

    fn check_response(&self, key: Option<RequestKey>, response: &BufferedResponse) -> Result<()> {
        if !response.status.is_success()
            || response
                .headers
                .get("grpc-status")
                .is_some_and(|value| value != "0")
        {
            if let Some(key) = key {
                if matches!(
                    response.status,
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
                ) || response
                    .headers
                    .get("grpc-status")
                    .is_some_and(|value| value == "7" || value == "16")
                {
                    self.entries
                        .lock()
                        .retain(|cached, _| cached.account != key.account);
                }
            }
            return Err(Error::Protocol(format!(
                "Cursor metadata rejected request ({})",
                response.status
            )));
        }
        Ok(())
    }

    pub(super) async fn resolve<T>(
        &self,
        key: Option<RequestKey>,
        fetch: impl Future<Output = Result<BufferedResponse>> + Send + 'static,
        prepare: impl Fn(BufferedResponse) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let sender = match key.map(|key| self.lookup(key)).unwrap_or(Lookup::Bypass) {
            Lookup::Reuse(mut slot) => {
                let (response, refresh) = {
                    let value = slot.wait_for(Option::is_some).await.map_err(|_| {
                        Error::Protocol("shared Cursor metadata unavailable".into())
                    })?;
                    let snapshot = value.as_ref().expect("completed metadata");
                    let refresh = Instant::now() >= snapshot.refresh_after
                        && !snapshot.refresh_started.swap(true, Ordering::Relaxed);
                    (snapshot.response.clone(), refresh)
                };
                let output = prepare(response)?;
                if let (true, Some(key)) = (refresh, key) {
                    let cache = self.clone();
                    tokio::spawn(async move {
                        let Ok(Ok(response)) =
                            tokio::time::timeout(Duration::from_secs(12), fetch).await
                        else {
                            tracing::debug!("Cursor metadata refresh unavailable");
                            return;
                        };
                        if cache.check_response(Some(key), &response).is_err() {
                            return;
                        }
                        let snapshot = Snapshot::from_response(&response, key.max_age);
                        if prepare(response).is_err() {
                            return;
                        }
                        let mut entries = cache.entries.lock();
                        if entries
                            .get(&key)
                            .is_some_and(|entry| entry.same_channel(&slot))
                        {
                            if let Some(fresh) =
                                snapshot.filter(|item| item.expires_at > Instant::now())
                            {
                                entries.insert(key, watch::channel(Some(fresh)).1);
                            } else {
                                entries.remove(&key);
                            }
                        }
                    });
                }
                return Ok(output);
            }
            Lookup::Fetch(sender) => Some(sender),
            Lookup::Bypass => None,
        };
        let response = fetch.await?;
        self.check_response(key, &response)?;
        let snapshot = key
            .filter(|_| sender.is_some())
            .and_then(|key| Snapshot::from_response(&response, key.max_age));
        let output = prepare(response)?;
        if let (Some(sender), Some(snapshot)) = (sender, snapshot) {
            if snapshot.expires_at <= Instant::now() {
                let current = sender.subscribe();
                self.entries
                    .lock()
                    .retain(|_, slot| !slot.same_channel(&current));
            }
            let _ = sender.send(Some(snapshot));
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;

    fn request() -> reqwest::Request {
        let url = format!("https://example.invalid{BOOTSTRAP_STATSIG_PATH}");
        let mut request = reqwest::Request::new(Method::POST, url.parse().unwrap());
        request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer synthetic-a"),
        );
        *request.body_mut() = Some(Bytes::from_static(b"request").into());
        request
    }

    fn key(request: &reqwest::Request) -> Option<RequestKey> {
        RequestKey::new(&Uri::from_static(BOOTSTRAP_STATSIG_PATH), request)
    }

    fn response(status: StatusCode) -> BufferedResponse {
        let mut headers = HeaderMap::new();
        headers.insert(header::SET_COOKIE, HeaderValue::from_static("synthetic"));
        headers.insert("x-private", HeaderValue::from_static("synthetic"));
        BufferedResponse {
            status,
            headers,
            body: Bytes::from_static(b"native"),
        }
    }

    #[test]
    fn isolates_account_headers_body_target_and_query_without_tracking_ids() {
        let baseline = key(&request());
        assert!(baseline.is_some());
        for (name, value) in [
            ("authorization", "Bearer synthetic-b"),
            ("cookie", "synthetic"),
            ("x-team-id", "other"),
            ("x-cursor-client-version", "other"),
        ] {
            let mut other = request();
            other
                .headers_mut()
                .insert(name, HeaderValue::from_static(value));
            assert!(key(&other) != baseline);
        }
        let mut other = request();
        other
            .headers_mut()
            .insert("x-request-id", HeaderValue::from_static("other"));
        assert!(key(&other) == baseline);
        other.headers_mut().remove(header::AUTHORIZATION);
        assert!(key(&other).is_none());
        let mut other = request();
        *other.body_mut() = Some(Bytes::from_static(b"other").into());
        assert!(key(&other) != baseline);
        let mut other = request();
        other.url_mut().set_host(Some("other.invalid")).unwrap();
        assert!(key(&other) != baseline);
        let mut other = request();
        other.url_mut().set_query(Some("variant=2"));
        assert!(key(&other) != baseline);
        other.url_mut().set_path("/agent.v1.AgentService/RunSSE");
        assert!(key(&other).is_none());
    }

    #[tokio::test]
    async fn shared_and_fresh_hits_reprocess_only_native_data() {
        let cache = MetadataCache::default();
        let key = key(&request());
        let load = async {
            tokio::task::yield_now().await;
            Ok(response(StatusCode::OK))
        };
        let reuse = || {
            cache.resolve(
                key,
                async { panic!("duplicate upstream request") },
                |reply| {
                    assert!(!reply.headers.contains_key(header::SET_COOKIE));
                    assert!(!reply.headers.contains_key("x-private"));
                    assert_eq!(reply.body.as_ref(), b"native");
                    Ok("latest")
                },
            )
        };
        let (first, second) = tokio::join!(biased;
            cache.resolve(key, load, |_| Ok("initial")),
            reuse(),
        );
        assert_eq!(first.unwrap(), "initial");
        assert_eq!(second.unwrap(), "latest");
        assert_eq!(reuse().await.unwrap(), "latest");
    }

    #[tokio::test]
    async fn fresh_hit_can_refresh_without_blocking_other_readers() {
        let cache = MetadataCache::default();
        let key = key(&request()).unwrap();
        let mut current = Snapshot::from_response(&response(StatusCode::OK), FRESHNESS).unwrap();
        current.refresh_after = Instant::now();
        cache
            .entries
            .lock()
            .insert(key, watch::channel(Some(current)).1);
        let (send, wait) = tokio::sync::oneshot::channel();
        let refresh = async move {
            wait.await.unwrap();
            Ok(response(StatusCode::UNAUTHORIZED))
        };
        let first = cache.resolve(Some(key), refresh, Ok).await.unwrap();
        assert_eq!(first.body.as_ref(), b"native");
        let second = cache
            .resolve(Some(key), async { panic!("duplicate refresh") }, Ok)
            .await
            .unwrap();
        assert_eq!(second.body, first.body);
        send.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(1), async {
            while !cache.entries.lock().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn failed_or_rejected_requests_never_publish_or_revive_an_entry() {
        let cache = MetadataCache::default();
        let original = key(&request()).unwrap();
        let fetch = |status| async move { Ok(response(status)) };
        assert!(cache
            .resolve(Some(original), fetch(StatusCode::OK), |_| Err::<(), _>(
                Error::Protocol("invalid".into())
            ))
            .await
            .is_err());
        assert!(cache
            .resolve(Some(original), fetch(StatusCode::BAD_GATEWAY), Ok)
            .await
            .is_err());
        cache
            .resolve(Some(original), fetch(StatusCode::OK), Ok)
            .await
            .unwrap();
        let mut refresh = request();
        refresh
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        assert!(cache
            .resolve(key(&refresh), fetch(StatusCode::FORBIDDEN), Ok)
            .await
            .is_err());
        let Lookup::Fetch(cancelled) = cache.lookup(original) else {
            panic!("stale authorization")
        };
        drop(cancelled);
        assert!(matches!(cache.lookup(original), Lookup::Fetch(_)));
    }

    #[tokio::test]
    async fn expired_oversized_and_no_store_responses_are_not_reused() {
        let cache = MetadataCache::default();
        let key = key(&request()).unwrap();
        let mut reply = response(StatusCode::OK);
        let mut expired = Snapshot::from_response(&reply, FRESHNESS).unwrap();
        expired.expires_at = Instant::now();
        cache
            .entries
            .lock()
            .insert(key, watch::channel(Some(expired)).1);
        assert!(matches!(cache.lookup(key), Lookup::Fetch(_)));
        reply.headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
        let mut reply = cache
            .resolve(Some(key), async { Ok(reply) }, Ok)
            .await
            .unwrap();
        assert!(cache.entries.lock().is_empty());
        reply.headers.clear();
        reply.body = Bytes::from(vec![0; MAX_BODY + 1]);
        assert!(Snapshot::from_response(&reply, FRESHNESS).is_none());
    }
}
