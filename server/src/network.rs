//! Owns reusable outbound HTTP clients configured from persisted proxy settings.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::Arc,
    time::Duration,
};

use tokio::sync::RwLock;

use crate::{
    store::{ProxySettingsSecret, Store},
    Error, Result,
};

const LOCAL_NO_PROXY: &str = "localhost,127.0.0.0/8,::1";

#[derive(Clone)]
pub struct NetworkClients {
    store: Store,
    cache: Arc<RwLock<ClientCache>>,
}

#[derive(Default)]
struct ClientCache {
    proxy_settings: Option<ProxySettingsSecret>,
    system_proxy_fingerprint: Option<u64>,
    default: Option<reqwest::Client>,
    cursor: Option<reqwest::Client>,
    passthrough: Option<reqwest::Client>,
    provider: Option<(Duration, reqwest::Client)>,
}

impl NetworkClients {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            cache: Arc::new(RwLock::new(ClientCache::default())),
        }
    }

    pub(crate) async fn proxy_settings(&self) -> Result<ProxySettingsSecret> {
        if let Some(settings) = self.cache.read().await.proxy_settings.clone() {
            return Ok(settings);
        }
        let mut cache = self.cache.write().await;
        if let Some(settings) = cache.proxy_settings.clone() {
            return Ok(settings);
        }
        let settings = self.store.proxy_settings_secret().await?;
        cache.proxy_settings = Some(settings.clone());
        Ok(settings)
    }

    async fn current_proxy_state(&self) -> Result<(ProxySettingsSecret, Option<u64>)> {
        let settings = self.proxy_settings().await?;
        let fingerprint = (!settings.mode.is_custom()).then(system_proxy_fingerprint);
        Ok((settings, fingerprint))
    }

    fn sync_system_proxy_fingerprint(cache: &mut ClientCache, fingerprint: Option<u64>) {
        if cache.system_proxy_fingerprint != fingerprint {
            cache.system_proxy_fingerprint = fingerprint;
            cache.default = None;
            cache.cursor = None;
            cache.passthrough = None;
            cache.provider = None;
        }
    }

    pub async fn default_client(&self) -> Result<reqwest::Client> {
        let (settings, fingerprint) = self.current_proxy_state().await?;
        {
            let cache = self.cache.read().await;
            if cache.system_proxy_fingerprint == fingerprint {
                if let Some(client) = cache.default.clone() {
                    return Ok(client);
                }
            }
        }
        let mut cache = self.cache.write().await;
        Self::sync_system_proxy_fingerprint(&mut cache, fingerprint);
        if let Some(client) = cache.default.clone() {
            return Ok(client);
        }
        let client = client_builder_from_settings(&settings)?.build()?;
        cache.default = Some(client.clone());
        Ok(client)
    }

    pub async fn cursor_client(&self) -> Result<reqwest::Client> {
        let (settings, fingerprint) = self.current_proxy_state().await?;
        {
            let cache = self.cache.read().await;
            if cache.system_proxy_fingerprint == fingerprint {
                if let Some(client) = cache.cursor.clone() {
                    return Ok(client);
                }
            }
        }
        let mut cache = self.cache.write().await;
        Self::sync_system_proxy_fingerprint(&mut cache, fingerprint);
        if let Some(client) = cache.cursor.clone() {
            return Ok(client);
        }
        let client = client_builder_from_settings(&settings)?
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        cache.cursor = Some(client.clone());
        Ok(client)
    }

    pub async fn passthrough_client(&self) -> Result<reqwest::Client> {
        let (settings, fingerprint) = self.current_proxy_state().await?;
        {
            let cache = self.cache.read().await;
            if cache.system_proxy_fingerprint == fingerprint {
                if let Some(client) = cache.passthrough.clone() {
                    return Ok(client);
                }
            }
        }
        let mut cache = self.cache.write().await;
        Self::sync_system_proxy_fingerprint(&mut cache, fingerprint);
        if let Some(client) = cache.passthrough.clone() {
            return Ok(client);
        }
        let client = client_builder_from_settings(&settings)?
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .build()?;
        cache.passthrough = Some(client.clone());
        Ok(client)
    }

    pub async fn provider_client(&self, timeout: Duration) -> Result<reqwest::Client> {
        let (settings, fingerprint) = self.current_proxy_state().await?;
        {
            let cache = self.cache.read().await;
            if cache.system_proxy_fingerprint == fingerprint {
                if let Some((_, client)) = cache
                    .provider
                    .as_ref()
                    .filter(|(cached_timeout, _)| *cached_timeout == timeout)
                {
                    return Ok(client.clone());
                }
            }
        }
        let mut cache = self.cache.write().await;
        Self::sync_system_proxy_fingerprint(&mut cache, fingerprint);
        if let Some((_, client)) = cache
            .provider
            .as_ref()
            .filter(|(cached_timeout, _)| *cached_timeout == timeout)
        {
            return Ok(client.clone());
        }
        let client = client_builder_from_settings(&settings)?
            .timeout(timeout)
            .build()?;
        cache.provider = Some((timeout, client.clone()));
        Ok(client)
    }

    pub async fn invalidate(&self) {
        *self.cache.write().await = ClientCache::default();
    }
}

pub async fn client_builder(store: &Store) -> Result<reqwest::ClientBuilder> {
    let settings = store.proxy_settings_secret().await?;
    client_builder_from_settings(&settings)
}

fn client_builder_from_settings(settings: &ProxySettingsSecret) -> Result<reqwest::ClientBuilder> {
    // Use the platform TLS stack for compatibility with provider gateways that
    // only offer legacy TLS 1.2 cipher suites unsupported by rustls.
    let mut builder = reqwest::Client::builder().use_native_tls();
    if settings.mode.is_custom() {
        builder = builder.proxy(custom_proxy(settings)?);
    }
    Ok(builder)
}

fn system_proxy_fingerprint() -> u64 {
    let matcher = hudsucker::hyper_util::client::proxy::matcher::Matcher::from_system();
    let mut hasher = DefaultHasher::new();
    for probe in [
        "http://proxy-probe.invalid/",
        "https://proxy-probe.invalid/",
    ] {
        let uri = hudsucker::hyper::Uri::from_static(probe);
        if let Some(intercept) = matcher.intercept(&uri) {
            true.hash(&mut hasher);
            intercept.uri().to_string().hash(&mut hasher);
            intercept
                .basic_auth()
                .map(|value| value.as_bytes())
                .hash(&mut hasher);
            intercept.raw_auth().hash(&mut hasher);
        } else {
            false.hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub async fn client(store: &Store) -> Result<reqwest::Client> {
    Ok(client_builder(store).await?.build()?)
}

pub async fn blocking_client_builder(store: &Store) -> Result<reqwest::blocking::ClientBuilder> {
    let settings = store.proxy_settings_secret().await?;
    let mut builder = reqwest::blocking::Client::builder().use_native_tls();
    if settings.mode.is_custom() {
        builder = builder.proxy(custom_proxy(&settings)?);
    }
    Ok(builder)
}

fn custom_proxy(settings: &ProxySettingsSecret) -> Result<reqwest::Proxy> {
    let mut proxy = reqwest::Proxy::all(&settings.address)?
        .no_proxy(reqwest::NoProxy::from_string(LOCAL_NO_PROXY));
    if settings.auth_enabled {
        proxy = proxy.basic_auth(&settings.username, &settings.password);
    }
    Ok(proxy)
}

pub fn reject_self_proxy(address: &str, local_proxy_port: u16) -> Result<()> {
    if local_proxy_port == 0 {
        return Ok(());
    }
    let url = url::Url::parse(address)
        .map_err(|error| Error::Config(format!("invalid proxy address: {error}")))?;
    if url.port_or_known_default() == Some(local_proxy_port) && url_host_is_loopback(&url) {
        return Err(Error::Config(
            "proxy address cannot point to the Cursor BYOK local proxy".into(),
        ));
    }
    Ok(())
}

fn url_host_is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => {
            host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        }
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::store::ProxyMode;

    fn custom_settings(address: String) -> ProxySettingsSecret {
        ProxySettingsSecret {
            mode: ProxyMode::Custom,
            address,
            auth_enabled: false,
            username: String::new(),
            password: String::new(),
        }
    }

    #[test]
    fn rejects_only_own_loopback_proxy_port() {
        for address in [
            "http://localhost:15721",
            "http://localhost.:15721",
            "http://127.0.0.2:15721",
            "http://[::1]:15721",
        ] {
            assert!(reject_self_proxy(address, 15721).is_err(), "{address}");
        }
        assert!(reject_self_proxy("http://127.0.0.1:7890", 15721).is_ok());
        assert!(reject_self_proxy("http://192.168.1.2:15721", 15721).is_ok());
        assert!(reject_self_proxy("http://127.0.0.1:15721", 0).is_ok());
    }

    #[tokio::test]
    async fn custom_proxy_bypasses_loopback_destinations() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_address = proxy_listener.local_addr().unwrap();
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_address = target_listener.local_addr().unwrap();
        let target = tokio::spawn(async move {
            let (mut socket, _) = target_listener.accept().await.unwrap();
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
        });
        let settings = custom_settings(format!("http://{proxy_address}"));
        let client = reqwest::Client::builder()
            .proxy(custom_proxy(&settings).unwrap())
            .build()
            .unwrap();

        let body = client
            .get(format!("http://{target_address}"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        assert_eq!(body, "ok");
        target.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), proxy_listener.accept())
                .await
                .is_err(),
            "loopback destination unexpectedly reached the configured proxy"
        );
    }

    #[tokio::test]
    async fn passthrough_client_preserves_encoded_body_and_redirects() {
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_address = target_listener.local_addr().unwrap();
        let raw_payload = b"compressed-raw-bytes";
        let server = tokio::spawn(async move {
            let (mut socket, _) = target_listener.accept().await.unwrap();
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            let response = format!(
                "HTTP/1.1 302 Found\r\nLocation: https://example.test/next\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                raw_payload.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.write_all(raw_payload).await.unwrap();
        });

        let store = Store::connect("sqlite::memory:").await.unwrap();
        let clients = NetworkClients::new(store);
        let client = clients.passthrough_client().await.unwrap();
        let response = client
            .get(format!("http://{target_address}/asset"))
            .send()
            .await
            .unwrap();

        assert_eq!(response.status(), reqwest::StatusCode::FOUND);
        assert_eq!(
            response
                .headers()
                .get(reqwest::header::CONTENT_ENCODING)
                .and_then(|value| value.to_str().ok()),
            Some("gzip")
        );
        assert_eq!(response.bytes().await.unwrap().as_ref(), raw_payload);
        server.await.unwrap();
    }
}
