//! Exposes the local desktop application integration.
mod account;
mod ca;
pub mod cpamc;
pub mod magpie;
mod process;
mod proxy;
mod settings;
pub mod ui_patch;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{
    network::NetworkClients,
    store::{Store, TabMode, TabSettings},
    Error, Result,
};

use self::{ca::CaManager, proxy::ProxyRuntime};

const UI_PATCH_WATCH_INTERVAL: Duration = Duration::from_secs(30);

fn gateway_binary_exists(name: &str) -> bool {
    let executable = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .collect::<Vec<_>>();
    if let Some(home) = dirs::home_dir() {
        dirs.extend([
            home.join(".local/bin"),
            home.join("bin"),
            home.join(".magpie/bin"),
        ]);
    }
    #[cfg(unix)]
    dirs.extend([
        std::path::PathBuf::from("/opt/homebrew/bin"),
        std::path::PathBuf::from("/usr/local/bin"),
    ]);
    dirs.iter().any(|dir| dir.join(&executable).is_file())
}

pub(crate) fn proxy_host_allowed(host: &str) -> bool {
    proxy::is_cursor_host(host)
}

pub(crate) fn request_uses_local_cursor_token(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(account::is_local_cursor_authorization)
}

#[cfg(test)]
pub(crate) fn local_cursor_authorization() -> String {
    format!("Bearer {}", account::local_token().unwrap())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaState {
    Missing,
    Untrusted,
    Ready,
    Invalid,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    Disabled,
    Enabled,
    Degraded,
}

#[derive(Clone, Debug, Serialize)]
pub struct CursorHarnessStatus {
    pub platform: &'static str,
    pub ca: CaState,
    pub configured_models: usize,
    pub enabled_models: usize,
    pub integration: IntegrationState,
    pub settings_applied: bool,
    pub proxy_url: Option<String>,
    pub ca_install_command: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct SetEnabled {
    pub enabled: bool,
}

#[derive(Clone)]
pub struct CursorHarness {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    clients: NetworkClients,
    ca: CaManager,
    ca_initialization: Mutex<()>,
    backend_addr: RwLock<Option<SocketAddr>>,
    tab_mode: Arc<RwLock<TabMode>>,
    proxy: Mutex<ProxyRuntime>,
    ui_patch_watch: Mutex<Option<(SocketAddr, CancellationToken)>>,
}

impl CursorHarness {
    pub fn new(store: Store, clients: NetworkClients) -> Result<Self> {
        Ok(Self {
            inner: Arc::new(Inner {
                store,
                clients,
                ca: CaManager::managed()?,
                ca_initialization: Mutex::new(()),
                backend_addr: RwLock::new(None),
                tab_mode: Arc::new(RwLock::new(TabMode::default())),
                proxy: Mutex::new(ProxyRuntime::default()),
                ui_patch_watch: Mutex::new(None),
            }),
        })
    }

    pub async fn sync_on_startup(&self) {
        let Ok(enabled) = self.inner.store.cursor_takeover_enabled().await else {
            return;
        };
        if !enabled {
            return;
        }
        let Ok(ca) = self.inner.ca.state() else {
            return;
        };
        if matches!(ca, CaState::Ready) && self.inner.backend_addr.read().is_some() {
            if let Err(error) = self.enable(false).await {
                tracing::warn!(%error, "startup Cursor harness enable skipped");
            }
        }
    }

    pub fn set_backend_addr(&self, addr: SocketAddr) {
        *self.inner.backend_addr.write() = Some(addr);
    }

    pub fn backend_addr(&self) -> Option<SocketAddr> {
        *self.inner.backend_addr.read()
    }

    pub async fn proxy_port(&self) -> Option<u16> {
        self.inner.proxy.lock().await.port()
    }

    pub async fn cleanup_stale_settings(&self) -> Result<()> {
        settings::clear_stale_managed_settings()
    }

    pub async fn status(&self) -> Result<CursorHarnessStatus> {
        let models = self.inner.store.models().await?;
        let configured_models = models.len();
        let enabled_models = configured_models;
        let ca = self.inner.ca.state()?;
        if self.inner.store.cursor_takeover_enabled().await?
            && matches!(ca, CaState::Ready)
            && self.inner.backend_addr.read().is_some()
        {
            self.enable(false).await?;
        }
        let proxy = self.inner.proxy.lock().await;
        let proxy_url = proxy.url();
        let settings_applied = proxy_url
            .as_deref()
            .map(settings::settings_match)
            .transpose()?
            .unwrap_or(false);
        let integration = match (proxy.running(), settings_applied) {
            (false, false) => IntegrationState::Disabled,
            (true, true) => IntegrationState::Enabled,
            _ => IntegrationState::Degraded,
        };
        Ok(CursorHarnessStatus {
            platform: std::env::consts::OS,
            ca,
            configured_models,
            enabled_models,
            integration,
            settings_applied,
            proxy_url,
            ca_install_command: self.inner.ca.install_command(),
        })
    }

    pub async fn initialize_ca(&self) -> Result<CursorHarnessStatus> {
        let _initialization = self.inner.ca_initialization.lock().await;
        let manager = self.inner.ca.clone();
        tokio::task::spawn_blocking(move || manager.initialize_local())
            .await
            .map_err(|error| Error::Store(format!("CA initialization task failed: {error}")))??;
        self.status().await
    }

    pub async fn set_enabled(&self, enabled: bool) -> Result<CursorHarnessStatus> {
        if enabled {
            self.inner.store.set_cursor_takeover_enabled(true).await?;
            self.enable(true).await?;
        } else {
            self.inner.store.set_cursor_takeover_enabled(false).await?;
            self.disable().await?;
        }
        self.status().await
    }

    pub async fn set_tab_settings(&self, settings: TabSettings) -> Result<TabSettings> {
        let saved = self.inner.store.set_tab_settings(settings).await?;
        *self.inner.tab_mode.write() = saved.mode;
        Ok(saved)
    }

    async fn enable(&self, explicit_takeover: bool) -> Result<()> {
        if !matches!(self.inner.ca.state()?, CaState::Ready) {
            return Err(Error::Config(
                "initialize and trust the CA before enabling Cursor".into(),
            ));
        }
        let backend_addr = self
            .inner
            .backend_addr
            .read()
            .ok_or_else(|| Error::Config("desktop management server is not ready".into()))?;
        let mut proxy = self.inner.proxy.lock().await;
        let settings_applied = proxy
            .url()
            .as_deref()
            .map(settings::settings_match)
            .transpose()?
            .unwrap_or(false);
        if explicit_takeover && !settings_applied {
            // Terminating Cursor only makes the freshly written http.proxy take effect
            // sooner; it is optional, so a failed probe or kill must not block takeover.
            if let Err(error) = process::terminate_cursor().await {
                tracing::warn!(%error, "could not terminate Cursor before applying proxy settings");
            }
        }
        if proxy.running() {
            if let Some(url) = proxy.url() {
                apply_cursor_configuration(&url, backend_addr, false).await?;
            }
            drop(proxy);
            self.start_ui_patch_watcher(backend_addr).await;
            return Ok(());
        }
        let ca = self.inner.ca.load()?;
        let requested_port = self.inner.store.port_settings().await?.proxy_port;
        *self.inner.tab_mode.write() = self.inner.store.tab_settings().await?.mode;
        let (url, actual_port) = proxy
            .start(
                backend_addr,
                ca,
                requested_port,
                self.inner.tab_mode.clone(),
                self.inner.clients.clone(),
            )
            .await?;
        if let Err(error) = self.inner.store.set_proxy_port(actual_port).await {
            proxy.stop().await;
            return Err(error);
        }
        if let Err(error) = apply_cursor_configuration(&url, backend_addr, true).await {
            proxy.stop().await;
            return Err(error);
        }
        drop(proxy);
        self.start_ui_patch_watcher(backend_addr).await;
        Ok(())
    }

    pub async fn disable(&self) -> Result<()> {
        self.stop_ui_patch_watcher().await;
        settings::clear_proxy_settings()?;
        let restore_task = async {
            if let Err(error) = tokio::task::spawn_blocking(ui_patch::restore_if_patched)
                .await
                .map_err(|error| Error::Store(format!("UI patch restore task failed: {error}")))
                .and_then(|res| res)
            {
                tracing::warn!(%error, "could not restore Grok Build UI patch");
            }
        };
        let proxy_stop = async {
            self.inner.proxy.lock().await.stop().await;
        };
        tokio::join!(restore_task, proxy_stop);
        Ok(())
    }

    async fn start_ui_patch_watcher(&self, backend_addr: SocketAddr) {
        let mut guard = self.inner.ui_patch_watch.lock().await;
        if let Some((current_addr, token)) = guard.as_ref() {
            if *current_addr == backend_addr && !token.is_cancelled() {
                return;
            }
            token.cancel();
        }
        let token = CancellationToken::new();
        *guard = Some((backend_addr, token.clone()));
        drop(guard);

        tokio::spawn(async move {
            let mut interval = tokio::time::interval(UI_PATCH_WATCH_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                tokio::select! {
                    () = token.cancelled() => break,
                    _ = interval.tick() => {
                        match tokio::task::spawn_blocking(move || ui_patch::ensure_applied_if_needed(backend_addr)).await {
                            Ok(Ok(Some(outcome))) => {
                                tracing::info!(
                                    app_dir = %outcome.app_dir.display(),
                                    applied_hooks = outcome.applied_hooks,
                                    "auto-reapplied PrismGate UI patch after Grok Build update"
                                );
                            }
                            Ok(Ok(None)) => {}
                            Ok(Err(error)) => {
                                tracing::warn!(%error, "auto UI patch follow check failed");
                            }
                            Err(error) => {
                                tracing::warn!(%error, "auto UI patch follow task panicked");
                            }
                        }
                    }
                }
            }
        });
    }

    async fn stop_ui_patch_watcher(&self) {
        if let Some((_, token)) = self.inner.ui_patch_watch.lock().await.take() {
            token.cancel();
        }
    }
}

async fn apply_cursor_configuration(
    proxy_url: &str,
    backend_addr: SocketAddr,
    force_ui_patch: bool,
) -> Result<()> {
    account::inject_if_missing().await?;
    settings::write_proxy_settings(proxy_url)?;
    let patch_result = tokio::task::spawn_blocking(move || {
        if force_ui_patch {
            ui_patch::ensure_applied(backend_addr)
        } else {
            ui_patch::ensure_applied_if_needed(backend_addr)
        }
    })
    .await
    .map_err(|error| Error::Store(format!("UI patch task failed: {error}")))
    .and_then(|res| res);
    if let Err(error) = patch_result {
        tracing::warn!(%error, "could not apply PrismGate UI patch to Grok Build");
    }
    Ok(())
}
