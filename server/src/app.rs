//! Assembles server dependencies and starts the application services.
use std::{
    future::{Future, IntoFuture},
    net::SocketAddr,
    time::{Duration, Instant},
};

use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::{
    api,
    config::{Config, ConsoleSource},
    control,
    cursor::{
        prompting::{PromptAssets, PromptCompiler},
        transport::TransportRegistry,
    },
    local_app::CursorHarness,
    plugin::{PluginRegistry, PluginRuntime},
    provider::ProviderRouter,
    search::WebCache,
    store::Store,
    Result,
};

pub struct App {
    config: Config,
    router: axum::Router,
    registry: TransportRegistry,
    harness: CursorHarness,
    store: Store,
}

impl App {
    pub async fn new(mut config: Config) -> Result<Self> {
        let store = Store::connect(&config.database_url).await?;
        if config.use_persisted_ports {
            config
                .listen_addr
                .set_port(store.port_settings().await?.service_port);
        }
        let assets = PromptAssets::embedded()?;
        let compiler = PromptCompiler::new(assets);
        let plugin_runtime = PluginRuntime::managed()?;
        let plugins = PluginRegistry::managed(
            store.clone(),
            plugin_runtime.clone(),
            config.app_version.clone(),
        )?;
        let clients = crate::network::NetworkClients::new(store.clone());
        let provider = std::sync::Arc::new(ProviderRouter::new(
            store.clone(),
            plugins.clone(),
            clients.clone(),
            config.provider_request_timeout,
            config.provider_stream_idle_timeout,
        ));
        let byok = api::byok::router(
            store.clone(),
            plugins.clone(),
            provider.clone(),
            Some(api::byok::NativeForwarder::new(
                store.clone(),
                clients.clone(),
                config.provider_request_timeout,
                config.provider_stream_idle_timeout,
            )),
        );
        let registry = TransportRegistry::with_plugins(
            store.clone(),
            provider.clone(),
            compiler,
            WebCache::managed()?,
            plugins.clone(),
            crate::config::managed_data_dir()?.join("rules"),
        );
        let pricing_catalog =
            crate::model::OfficialPricingCatalog::load(store.clone(), clients.clone()).await;
        pricing_catalog.spawn_background_sync();
        let updater = crate::cursor::services::app_update::AppUpdateService::new(
            config.app_version.clone(),
            clients.clone(),
        );
        let quotas = crate::cursor::services::provider_quotas::ProviderQuotaService::new(
            store.clone(),
            clients.clone(),
        );
        let control = control::ControlService::with_services(
            store.clone(),
            provider,
            plugin_runtime,
            plugins,
            clients.clone(),
            config.app_version.clone(),
            pricing_catalog.clone(),
            quotas.clone(),
            updater.clone(),
        )?;
        let harness = control.cursor_harness().clone();
        let startup_store = store.clone();
        tokio::spawn(async move {
            if let Err(error) = crate::local_app::magpie::sync_magpie_provider(&startup_store).await
            {
                tracing::debug!(%error, "startup Magpie auto-discovery skipped");
            }
            if let Err(error) = crate::local_app::cpamc::sync_cpamc_provider(&startup_store).await {
                tracing::debug!(%error, "startup CPAMC auto-discovery skipped");
            }
        });
        let mut router = api::router_with_services(
            registry.clone(),
            clients,
            config.app_version.clone(),
            updater,
            quotas,
            pricing_catalog,
        )?
        .merge(byok);
        router = match &config.console {
            Some(ConsoleSource::Directory(directory)) => {
                router.merge(control::web_router(control.clone(), directory))
            }
            Some(ConsoleSource::Proxy(target)) => {
                router.merge(control::proxy_web_router(control.clone(), target.clone()))
            }
            None => router.merge(control::api_router(control.clone())),
        };
        Ok(Self {
            router,
            registry,
            harness,
            store,
            config,
        })
    }

    pub fn merge_router(mut self, router: axum::Router) -> Self {
        self.router = self.router.merge(router);
        self
    }

    pub async fn bind(&self) -> Result<TcpListener> {
        let requested = self.config.listen_addr;
        let listener = bind_service_listener(requested, self.config.use_persisted_ports).await?;
        if self.config.use_persisted_ports {
            self.store
                .set_service_port(listener.local_addr()?.port())
                .await?;
        }
        Ok(listener)
    }

    pub fn harness(&self) -> CursorHarness {
        self.harness.clone()
    }

    pub fn store(&self) -> Store {
        self.store.clone()
    }

    pub async fn serve(self) -> Result<()> {
        let listener = self.bind().await?;
        let shutdown = CancellationToken::new();
        let signal_shutdown = shutdown.clone();
        let running = self.serve_on(listener, shutdown);
        tokio::pin!(running);
        tokio::select! {
            result = &mut running => result,
            () = shutdown_signal() => {
                tracing::info!("shutdown signal received; cancelling active runs");
                signal_shutdown.cancel();
                running.await
            }
        }
    }

    pub async fn serve_on(self, listener: TcpListener, shutdown: CancellationToken) -> Result<()> {
        let address = listener.local_addr()?;
        self.registry.web_cache().set_service_addr(address);
        self.harness.set_backend_addr(address);
        let startup_harness = self.harness.clone();
        let startup = tokio::spawn(async move {
            startup_harness.sync_on_startup().await;
        });
        tracing::info!(%address, "cursor server listening");
        let registry = self.registry;
        let harness = self.harness;
        let graceful = shutdown.clone();
        let server = axum::serve(listener, self.router)
            .with_graceful_shutdown(async move {
                graceful.cancelled().await;
            })
            .into_future();
        tokio::pin!(server);

        let stopped = tokio::select! {
            biased;
            () = shutdown.cancelled() => None,
            result = &mut server => Some(result),
        };
        harness.begin_shutdown();
        startup.abort();
        let drain = async {
            match stopped {
                Some(result) => result,
                None => server.await,
            }
        };
        let (startup, disabled, _, http) = tokio::join!(
            shutdown_phase("startup", Duration::from_secs(1), startup),
            shutdown_phase("harness", Duration::from_secs(10), harness.disable()),
            shutdown_phase("registry", Duration::from_secs(4), registry.shutdown()),
            shutdown_phase("http", Duration::from_secs(4), drain),
        );
        if let Some(Err(error)) = startup {
            if !error.is_cancelled() {
                tracing::warn!(%error, "Cursor harness startup task failed");
            }
        }
        if let Some(Err(error)) = disabled {
            tracing::warn!(%error, "failed to disable Cursor harness during shutdown");
        }
        if let Some(result) = http {
            result?;
        }
        Ok(())
    }
}

async fn shutdown_phase<T>(
    phase: &'static str,
    limit: Duration,
    work: impl Future<Output = T>,
) -> Option<T> {
    let started = Instant::now();
    let result = tokio::time::timeout(limit, work).await;
    let elapsed_ms = started.elapsed().as_millis();
    match result {
        Ok(value) => {
            tracing::info!(phase, elapsed_ms, "server shutdown phase finished");
            Some(value)
        }
        Err(_) => {
            tracing::warn!(
                phase,
                elapsed_ms,
                limit_ms = limit.as_millis(),
                "server shutdown phase timed out"
            );
            None
        }
    }
}

async fn bind_service_listener(
    requested: SocketAddr,
    allow_random_fallback: bool,
) -> Result<TcpListener> {
    match TcpListener::bind(requested).await {
        Ok(listener) => Ok(listener),
        Err(error) if allow_random_fallback && requested.port() != 0 => {
            tracing::warn!(%requested, %error, "configured service port unavailable; selecting a random port");
            Ok(TcpListener::bind(SocketAddr::new(requested.ip(), 0)).await?)
        }
        Err(error) => Err(error.into()),
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_bounds_stalled_work_and_keeps_other_errors() {
        let (stalled, failed) = tokio::join!(
            shutdown_phase("stalled", Duration::ZERO, std::future::pending::<()>()),
            shutdown_phase("failed", Duration::from_secs(1), async {
                Err::<(), _>("failure")
            }),
        );
        assert!(stalled.is_none());
        assert_eq!(failed, Some(Err("failure")));
    }
}
