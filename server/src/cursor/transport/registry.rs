//! Maps request IDs to active transport handles.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use bytes::Bytes;
use futures_util::future::join_all;
use tokio::sync::{mpsc, Mutex, Notify};

use crate::{
    cursor::{
        conversation::ConversationRegistry,
        inference::{self, InferenceSessionHandle, ReplayStateCache},
        prompting::PromptCompiler,
        services::observability::CursorTraceService,
    },
    plugin::PluginRegistry,
    provider::Provider,
    search::WebCache,
    store::Store,
    Error, Result,
};

use super::{OrderedInbox, OutputHub, TransportHandle};

#[derive(Clone)]
pub struct TransportRegistry {
    inner: Arc<RegistryInner>,
}

struct RegistryInner {
    local: Mutex<HashMap<String, LocalTransport>>,
    local_inference: Mutex<HashMap<String, LocalInferenceTransport>>,
    next_generation: AtomicU64,
    upstream: Mutex<HashMap<String, UpstreamRoute>>,
    health: Mutex<HashMap<String, HealthTransport>>,
    route_changed: Notify,
    store: Store,
    native_provider: Arc<dyn Provider>,
    replay_cache: Arc<ReplayStateCache>,
    traces: CursorTraceService,
    web_cache: WebCache,
    plugins: Option<PluginRegistry>,
    local_rules_dir: Option<std::path::PathBuf>,
    conversations: ConversationRegistry,
}

#[derive(Clone)]
struct LocalTransport {
    generation: u64,
    handle: TransportHandle,
}

#[derive(Clone)]
struct LocalInferenceTransport {
    generation: u64,
    handle: InferenceSessionHandle,
}

struct HealthTransport {
    generation: u64,
    inbox: OrderedInbox<Bytes>,
    sender: mpsc::UnboundedSender<Bytes>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpstreamKind {
    Agent,
    Inference,
    SpeechToText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpstreamRoute {
    pub kind: UpstreamKind,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportRoute {
    Local,
    LocalInference,
    Upstream(UpstreamRoute),
    Health,
}

impl TransportRegistry {
    pub fn new(store: Store, provider: Arc<dyn Provider>, compiler: PromptCompiler) -> Self {
        Self::with_web_cache(store, provider, compiler, WebCache::default())
    }

    pub fn with_web_cache(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
    ) -> Self {
        Self::build(store, provider, compiler, web_cache, None, None)
    }

    /// 附带本地 rules 目录的构造;编译请求上下文时会合并该目录下的 md 规则。
    pub fn with_local_rules(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        local_rules_dir: std::path::PathBuf,
    ) -> Self {
        Self::build(
            store,
            provider,
            compiler,
            WebCache::default(),
            None,
            Some(local_rules_dir),
        )
    }

    pub fn with_plugins(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
        plugins: PluginRegistry,
        local_rules_dir: std::path::PathBuf,
    ) -> Self {
        Self::build(
            store,
            provider,
            compiler,
            web_cache,
            Some(plugins),
            Some(local_rules_dir),
        )
    }

    fn build(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
        plugins: Option<PluginRegistry>,
        local_rules_dir: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                local: Mutex::new(HashMap::new()),
                local_inference: Mutex::new(HashMap::new()),
                next_generation: AtomicU64::new(1),
                upstream: Mutex::new(HashMap::new()),
                health: Mutex::new(HashMap::new()),
                route_changed: Notify::new(),
                traces: CursorTraceService::new(store.clone()),
                conversations: ConversationRegistry::new(
                    store.clone(),
                    Arc::new(super::image_previews::ImagePreviewProvider(
                        provider.clone(),
                    )),
                    compiler,
                    web_cache.clone(),
                    local_rules_dir.clone(),
                ),
                store,
                native_provider: provider,
                replay_cache: Arc::new(ReplayStateCache::default()),
                web_cache,
                plugins,
                local_rules_dir,
            }),
        }
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn trace(
        &self,
        request_id: &str,
    ) -> crate::cursor::services::observability::CursorTraceRecorder {
        self.inner.traces.recorder(request_id)
    }

    pub fn web_cache(&self) -> &WebCache {
        &self.inner.web_cache
    }

    pub fn plugins(&self) -> Option<&PluginRegistry> {
        self.inner.plugins.as_ref()
    }

    pub fn conversations(&self) -> &ConversationRegistry {
        &self.inner.conversations
    }

    pub async fn get_or_create(&self, request_id: &str) -> Result<TransportHandle> {
        self.get_or_create_for_append(request_id, false).await
    }

    pub(crate) async fn get_or_create_for_append(
        &self,
        request_id: &str,
        replace_closing: bool,
    ) -> Result<TransportHandle> {
        let mut local = self.inner.local.lock().await;
        if let Some(transport) = local.get(request_id) {
            if transport.handle.accepting_appends() || !replace_closing {
                return Ok(transport.handle.clone());
            }
        }
        if self.upstream(request_id).await
            || self.health(request_id).await
            || self.local_inference(request_id).await.is_some()
        {
            return Err(Error::Protocol(
                "local Agent cannot reuse an active request_id".into(),
            ));
        }
        let replaced = local.remove(request_id);
        let (commands, receiver) = mpsc::channel(128);
        let output = Arc::new(OutputHub::default());
        let trace = self.inner.traces.recorder(request_id);
        trace.resume();
        let handle = TransportHandle::new(request_id.into(), commands, output, trace);
        let generation = self.inner.next_generation.fetch_add(1, Ordering::Relaxed);
        local.insert(
            request_id.into(),
            LocalTransport {
                generation,
                handle: handle.clone(),
            },
        );
        drop(local);
        if let Some(previous) = replaced {
            previous.handle.disconnect().await;
        }
        self.inner.route_changed.notify_waiters();
        self.inner
            .conversations
            .bind_transport(handle.clone(), receiver);

        let registry = Arc::downgrade(&self.inner);
        let request_id = request_id.to_string();
        let lifecycle = handle.clone();
        tokio::spawn(async move {
            lifecycle.wait_transport_closed().await;
            if let Some(registry) = registry.upgrade() {
                let mut local = registry.local.lock().await;
                if local
                    .get(&request_id)
                    .is_some_and(|transport| transport.generation == generation)
                {
                    local.remove(&request_id);
                }
            }
        });
        Ok(handle)
    }

    pub async fn local(&self, request_id: &str) -> Option<TransportHandle> {
        self.inner
            .local
            .lock()
            .await
            .get(request_id)
            .map(|transport| transport.handle.clone())
    }

    pub async fn open_local_inference(&self, request_id: &str) -> Result<InferenceSessionHandle> {
        if request_id.is_empty() {
            return Err(Error::Protocol(
                "local RunInference requires a nonempty request_id".into(),
            ));
        }
        let settings = self.inner.store.cursor_runtime_settings().await?;
        let local = self.inner.local.lock().await;
        let mut local_inference = self.inner.local_inference.lock().await;
        let upstream = self.inner.upstream.lock().await;
        let health = self.inner.health.lock().await;
        if let Some(existing) = local_inference.get(request_id) {
            if existing.handle.accepting_appends() {
                return Ok(existing.handle.clone());
            }
        }
        if local.contains_key(request_id)
            || upstream.contains_key(request_id)
            || health.contains_key(request_id)
        {
            return Err(Error::Protocol(
                "local RunInference cannot reuse an active request_id".into(),
            ));
        }
        let replaced = local_inference.remove(request_id);
        let trace = self.inner.traces.recorder(request_id);
        trace.resume();
        let native_presentation = settings.uses_native_presentation();
        let provider = if native_presentation {
            self.inner.native_provider.clone()
        } else {
            self.inner.conversations.dependencies().provider.clone()
        };
        tracing::debug!(native_presentation, "opening Grok Build inference session");
        let handle = inference::spawn_session(
            request_id.to_owned(),
            self.inner.store.clone(),
            provider,
            self.inner.plugins.clone(),
            self.inner.local_rules_dir.clone(),
            self.inner.replay_cache.clone(),
            trace,
        );
        let generation = self.inner.next_generation.fetch_add(1, Ordering::Relaxed);
        local_inference.insert(
            request_id.to_owned(),
            LocalInferenceTransport {
                generation,
                handle: handle.clone(),
            },
        );
        drop(health);
        drop(upstream);
        drop(local_inference);
        drop(local);
        if let Some(previous) = replaced {
            previous.handle.disconnect();
        }
        self.inner.route_changed.notify_waiters();

        let registry = Arc::downgrade(&self.inner);
        let request_id_owned = request_id.to_owned();
        let lifecycle = handle.clone();
        tokio::spawn(async move {
            lifecycle.wait_closed().await;
            if let Some(registry) = registry.upgrade() {
                let mut map = registry.local_inference.lock().await;
                if map
                    .get(&request_id_owned)
                    .is_some_and(|entry| entry.generation == generation)
                {
                    map.remove(&request_id_owned);
                }
            }
        });
        Ok(handle)
    }

    pub async fn local_inference(&self, request_id: &str) -> Option<InferenceSessionHandle> {
        self.inner
            .local_inference
            .lock()
            .await
            .get(request_id)
            .map(|transport| transport.handle.clone())
    }

    pub async fn mark_upstream(
        &self,
        request_id: &str,
        kind: UpstreamKind,
    ) -> Result<UpstreamRoute> {
        let local = self.inner.local.lock().await;
        let local_inference = self.inner.local_inference.lock().await;
        let mut upstream = self.inner.upstream.lock().await;
        let health = self.inner.health.lock().await;
        if request_id.is_empty()
            || local.contains_key(request_id)
            || local_inference.contains_key(request_id)
            || health.contains_key(request_id)
            || upstream
                .get(request_id)
                .is_some_and(|route| route.kind != kind)
        {
            return Err(Error::Protocol(
                "upstream stream cannot reuse this request_id".into(),
            ));
        }
        let route = UpstreamRoute {
            kind,
            generation: self.inner.next_generation.fetch_add(1, Ordering::Relaxed),
        };
        upstream.insert(request_id.into(), route);
        self.inner.route_changed.notify_waiters();
        Ok(route)
    }

    pub async fn upstream(&self, request_id: &str) -> bool {
        self.upstream_route(request_id).await.is_some()
    }

    pub async fn upstream_route(&self, request_id: &str) -> Option<UpstreamRoute> {
        self.inner.upstream.lock().await.get(request_id).copied()
    }

    pub async fn open_health(
        &self,
        request_id: &str,
    ) -> Result<(u64, mpsc::UnboundedReceiver<Bytes>)> {
        let local = self.inner.local.lock().await;
        let local_inference = self.inner.local_inference.lock().await;
        let upstream = self.inner.upstream.lock().await;
        let mut health = self.inner.health.lock().await;
        if request_id.is_empty()
            || local.contains_key(request_id)
            || local_inference.contains_key(request_id)
            || upstream.contains_key(request_id)
            || health.contains_key(request_id)
        {
            return Err(Error::Protocol(
                "Health stream requires a new nonempty request_id".into(),
            ));
        }
        let generation = self.inner.next_generation.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded_channel();
        health.insert(
            request_id.into(),
            HealthTransport {
                generation,
                inbox: OrderedInbox::starting_at(0),
                sender,
            },
        );
        drop(health);
        drop(upstream);
        drop(local_inference);
        drop(local);
        self.inner.route_changed.notify_waiters();
        Ok((generation, receiver))
    }

    pub async fn health(&self, request_id: &str) -> bool {
        self.inner.health.lock().await.contains_key(request_id)
    }

    pub async fn append_health(&self, request_id: &str, seqno: i64, frame: Bytes) -> Result<()> {
        if seqno < 0 {
            return Err(Error::Protocol(
                "Health append_seqno cannot be negative".into(),
            ));
        }
        let mut health = self.inner.health.lock().await;
        let transport = health
            .get_mut(request_id)
            .ok_or_else(|| Error::Protocol("Health diagnostic stream is closed".into()))?;
        for (_, frame) in transport.inbox.push(seqno, frame) {
            transport
                .sender
                .send(frame)
                .map_err(|_| Error::Protocol("Health diagnostic stream is closed".into()))?;
        }
        Ok(())
    }

    pub fn finish_health(&self, request_id: String, generation: u64) {
        let registry = self.clone();
        tokio::spawn(async move {
            let mut health = registry.inner.health.lock().await;
            if health
                .get(&request_id)
                .is_some_and(|transport| transport.generation == generation)
            {
                health.remove(&request_id);
            }
        });
    }

    pub async fn wait_route(&self, request_id: &str) -> TransportRoute {
        loop {
            let changed = self.inner.route_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.inner.local.lock().await.contains_key(request_id) {
                return TransportRoute::Local;
            }
            if self
                .inner
                .local_inference
                .lock()
                .await
                .contains_key(request_id)
            {
                return TransportRoute::LocalInference;
            }
            if let Some(route) = self.upstream_route(request_id).await {
                return TransportRoute::Upstream(route);
            }
            if self.inner.health.lock().await.contains_key(request_id) {
                return TransportRoute::Health;
            }
            changed.await;
        }
    }

    pub fn finish_upstream(&self, request_id: String, generation: u64, delay: std::time::Duration) {
        let registry = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let Some(registry) = registry.upgrade() else {
                return;
            };
            let mut upstream = registry.upstream.lock().await;
            if upstream
                .get(&request_id)
                .is_some_and(|route| route.generation == generation)
            {
                upstream.remove(&request_id);
            }
        });
    }

    pub async fn shutdown(&self) {
        self.inner.conversations.shutdown().await;
        let handles = std::mem::take(&mut *self.inner.local.lock().await);
        let inference_handles = std::mem::take(&mut *self.inner.local_inference.lock().await);
        self.inner.upstream.lock().await.clear();
        self.inner.health.lock().await.clear();
        let close = async {
            let local = handles.into_values().map(|transport| async move {
                transport.handle.disconnect().await;
                transport.handle.wait_transport_closed().await;
            });
            let inference = inference_handles.into_values().map(|transport| async move {
                transport.handle.disconnect();
                transport.handle.wait_closed().await;
            });
            tokio::join!(join_all(local), join_all(inference));
        };
        if tokio::time::timeout(std::time::Duration::from_secs(2), close)
            .await
            .is_err()
        {
            tracing::warn!("timed out waiting for Cursor transports to close");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cursor::prompting::PromptAssets, model::ModelInvocation, provider::ProviderStream,
    };
    use tokio_util::sync::CancellationToken;

    struct UnusedProvider;

    impl Provider for UnusedProvider {
        fn stream(&self, _: ModelInvocation, _: CancellationToken) -> ProviderStream {
            panic!("shutdown must not start a model call")
        }
    }

    #[tokio::test]
    async fn shutdown_disconnects_all_sessions_before_waiting_for_slow_transports() {
        let registry = TransportRegistry::new(
            Store::connect("sqlite::memory:").await.unwrap(),
            Arc::new(UnusedProvider),
            PromptCompiler::new(PromptAssets::embedded().unwrap()),
        );
        let inference = registry.open_local_inference("inference").await.unwrap();
        let mut blocked = Vec::new();
        for id in ["one", "two"] {
            let (commands, receiver) = mpsc::channel(1);
            let handle = TransportHandle::new(
                id.into(),
                commands,
                Arc::new(OutputHub::default()),
                registry.trace(id),
            );
            registry.inner.local.lock().await.insert(
                id.into(),
                LocalTransport {
                    generation: 1,
                    handle: handle.clone(),
                },
            );
            blocked.push((handle, receiver));
        }
        let shutdown = registry.shutdown();
        tokio::pin!(shutdown);
        assert!(futures_util::poll!(&mut shutdown).is_pending());
        for (handle, _receiver) in &blocked {
            assert!(handle.disconnect_token().is_cancelled());
            handle.close_transport();
        }
        assert!(!inference.accepting_appends());
        shutdown.await;
        inference.wait_closed().await;
    }
}
