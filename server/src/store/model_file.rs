use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    model::{model_hash, normalize_model_input, ModelConfig, ModelConfigInput, ModelType},
    Error, Result,
};

use super::providers::{normalize_provider_input, ProviderConnection, ProviderConnectionInput};

const MODEL_CONFIG_FILE_NAME: &str = "models.json";
const MODEL_CONFIG_FILE_VERSION: u32 = 1;

const LEGACY_MODEL_COLUMNS: &str = r#"
    model_hash, sort_order, display_name, group_name, provider_id, model_type, base_url, use_full_url, api_key, tooltip_data,
    model_id, reasoning_effort, openai_endpoint, openai_extra_params_enabled,
    openai_extra_params_json, custom_headers_enabled, custom_headers_json,
    anthropic_extra_params_enabled, anthropic_extra_params_json, context_window_tokens,
    max_completion_tokens, anthropic_max_tokens, anthropic_thinking_effort,
    thinking_budget_tokens, created_at_ms, updated_at_ms
"#;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ModelConfigDocument {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    providers: Vec<StoredProviderConnection>,
    #[serde(default)]
    models: Vec<ModelConfig>,
}

impl Default for ModelConfigDocument {
    fn default() -> Self {
        Self {
            version: MODEL_CONFIG_FILE_VERSION,
            providers: Vec::new(),
            models: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredProviderConnection {
    provider_id: String,
    name: String,
    #[serde(rename = "type")]
    model_type: ModelType,
    base_url: String,
    #[serde(default)]
    use_full_url: bool,
    api_key: String,
    #[serde(default)]
    custom_headers_enabled: bool,
    #[serde(default = "empty_object")]
    custom_headers: serde_json::Value,
    #[serde(default)]
    created_at_ms: i64,
    #[serde(default)]
    updated_at_ms: i64,
}

#[derive(Clone)]
pub(crate) struct ModelConfigStore {
    path: Option<PathBuf>,
    state: Arc<Mutex<ModelConfigDocument>>,
}

impl ModelConfigStore {
    pub(crate) fn path_for_database(database_path: Option<&Path>) -> Option<PathBuf> {
        let database_path = database_path?;
        let directory = database_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        Some(directory.join(MODEL_CONFIG_FILE_NAME))
    }

    pub(crate) async fn load_or_migrate(pool: &SqlitePool, path: Option<PathBuf>) -> Result<Self> {
        if let Some(file_path) = path.as_deref() {
            if file_path.exists() {
                let mut document = read_document(file_path).await?;
                sort_document(&mut document);
                return Ok(Self {
                    path,
                    state: Arc::new(Mutex::new(document)),
                });
            }
        }

        let mut document = load_legacy_from_sqlite(pool).await?;
        sort_document(&mut document);
        let migrated_providers = document.providers.len();
        let migrated_models = document.models.len();

        if let Some(file_path) = path.as_deref() {
            write_document(file_path, &document).await?;
            if migrated_providers > 0 || migrated_models > 0 {
                clear_legacy_sqlite_tables(pool).await?;
                tracing::info!(
                    path = %file_path.display(),
                    providers = migrated_providers,
                    models = migrated_models,
                    "migrated model configuration out of SQLite into standalone file"
                );
            }
        }

        Ok(Self {
            path,
            state: Arc::new(Mutex::new(document)),
        })
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) async fn models(&self) -> Vec<ModelConfig> {
        let state = self.state.lock().await;
        let mut models = state.models.clone();
        sort_models(&mut models);
        models
    }

    pub(crate) async fn model(&self, hash: &str) -> Option<ModelConfig> {
        let state = self.state.lock().await;
        state
            .models
            .iter()
            .find(|model| model.model_hash == hash)
            .cloned()
    }

    pub(crate) async fn create_models(
        &self,
        inputs: &[ModelConfigInput],
        now: i64,
    ) -> Result<Vec<ModelConfig>> {
        if inputs.is_empty() {
            return Err(Error::Config("at least one model is required".into()));
        }
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let mut seen = HashSet::with_capacity(inputs.len());
        let mut created = Vec::with_capacity(inputs.len());
        for input in inputs {
            if let Some(provider_id) = input.provider_id.as_deref() {
                if !next
                    .providers
                    .iter()
                    .any(|provider| provider.provider_id == provider_id)
                {
                    return Err(Error::RunNotFound(format!("provider {provider_id}")));
                }
            }
            let input = normalize_model_input(input)?;
            let hash = model_hash(&input)?;
            if !seen.insert(hash.clone()) {
                return Err(Error::Config("model configurations must be unique".into()));
            }
            if next.models.iter().any(|model| model.model_hash == hash) {
                return Err(Error::Config("model configuration already exists".into()));
            }
            let model = model_from_input(hash, input, now, now);
            next.models.push(model.clone());
            created.push(model);
        }
        sort_document(&mut next);
        self.persist(&next).await?;
        *state = next;
        Ok(created)
    }

    pub(crate) async fn create_models_if_missing(
        &self,
        inputs: &[ModelConfigInput],
        now: i64,
    ) -> Result<usize> {
        if inputs.is_empty() {
            return Ok(0);
        }
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let mut seen = HashSet::with_capacity(inputs.len());
        let mut inserted = 0;
        for input in inputs {
            if let Some(provider_id) = input.provider_id.as_deref() {
                if !next
                    .providers
                    .iter()
                    .any(|provider| provider.provider_id == provider_id)
                {
                    return Err(Error::RunNotFound(format!("provider {provider_id}")));
                }
            }
            let input = normalize_model_input(input)?;
            let hash = model_hash(&input)?;
            if !seen.insert(hash.clone()) {
                continue;
            }
            if next.models.iter().any(|model| model.model_hash == hash) {
                continue;
            }
            next.models.push(model_from_input(hash, input, now, now));
            inserted += 1;
        }
        if inserted > 0 {
            sort_document(&mut next);
            self.persist(&next).await?;
            *state = next;
        }
        Ok(inserted)
    }

    pub(crate) async fn update_model(
        &self,
        current_hash: &str,
        input: &ModelConfigInput,
        now: i64,
    ) -> Result<(ModelConfig, String)> {
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let Some(index) = next
            .models
            .iter()
            .position(|model| model.model_hash == current_hash)
        else {
            return Err(Error::RunNotFound(format!("model {current_hash}")));
        };
        if let Some(provider_id) = input.provider_id.as_deref() {
            if !next
                .providers
                .iter()
                .any(|provider| provider.provider_id == provider_id)
            {
                return Err(Error::RunNotFound(format!("provider {provider_id}")));
            }
        }
        let input = normalize_model_input(input)?;
        let next_hash = model_hash(&input)?;
        if next_hash != current_hash
            && next
                .models
                .iter()
                .enumerate()
                .any(|(idx, model)| idx != index && model.model_hash == next_hash)
        {
            return Err(Error::Config("model configuration already exists".into()));
        }
        let created_at_ms = next.models[index].created_at_ms;
        let previous_hash = next.models[index].model_hash.clone();
        let updated = model_from_input(next_hash, input, created_at_ms, now);
        next.models[index] = updated.clone();
        sort_document(&mut next);
        self.persist(&next).await?;
        *state = next;
        Ok((updated, previous_hash))
    }

    pub(crate) async fn delete_model(&self, hash: &str) -> Result<()> {
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let Some(index) = next
            .models
            .iter()
            .position(|model| model.model_hash == hash)
        else {
            return Err(Error::RunNotFound(format!("model {hash}")));
        };
        next.models.remove(index);
        self.persist(&next).await?;
        *state = next;
        Ok(())
    }

    pub(crate) async fn reorder_models(
        &self,
        model_hashes: &[String],
        now: i64,
    ) -> Result<Vec<ModelConfig>> {
        let mut state = self.state.lock().await;
        let current_hashes = state
            .models
            .iter()
            .map(|model| model.model_hash.as_str())
            .collect::<HashSet<_>>();
        let requested_hashes = model_hashes
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        if model_hashes.len() != state.models.len()
            || requested_hashes.len() != state.models.len()
            || requested_hashes != current_hashes
        {
            return Err(Error::Config(
                "model configuration changed; refresh and try sorting again".into(),
            ));
        }

        let mut next = state.clone();
        for (index, hash) in model_hashes.iter().enumerate() {
            if let Some(model) = next
                .models
                .iter_mut()
                .find(|model| &model.model_hash == hash)
            {
                model.sort_order = i64::try_from(index + 1).expect("model order fits in i64");
                model.updated_at_ms = now;
            }
        }
        sort_document(&mut next);
        self.persist(&next).await?;
        let models = next.models.clone();
        *state = next;
        Ok(models)
    }

    pub(crate) async fn provider_connections(&self) -> Vec<ProviderConnection> {
        let state = self.state.lock().await;
        let mut providers = state
            .providers
            .iter()
            .map(|provider| provider_view(provider, &state.models))
            .collect::<Vec<_>>();
        providers.sort_by(|left, right| {
            left.name
                .cmp(&right.name)
                .then_with(|| left.provider_id.cmp(&right.provider_id))
        });
        providers
    }

    pub(crate) async fn provider_connection(
        &self,
        provider_id: &str,
    ) -> Option<ProviderConnection> {
        let state = self.state.lock().await;
        state
            .providers
            .iter()
            .find(|provider| provider.provider_id == provider_id)
            .map(|provider| provider_view(provider, &state.models))
    }

    pub(crate) async fn create_provider_connection(
        &self,
        input: &ProviderConnectionInput,
        now: i64,
    ) -> Result<ProviderConnection> {
        let input = normalize_provider_input(input)?;
        let provider = StoredProviderConnection {
            provider_id: format!("provider:fit-{}", Uuid::new_v4()),
            name: input.name,
            model_type: input.model_type,
            base_url: input.base_url,
            use_full_url: input.use_full_url,
            api_key: input.api_key,
            custom_headers_enabled: input.custom_headers_enabled,
            custom_headers: input.custom_headers,
            created_at_ms: now,
            updated_at_ms: now,
        };
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        next.providers.push(provider.clone());
        sort_document(&mut next);
        self.persist(&next).await?;
        let view = provider_view(&provider, &next.models);
        *state = next;
        Ok(view)
    }

    pub(crate) async fn update_provider_connection(
        &self,
        provider_id: &str,
        input: &ProviderConnectionInput,
        now: i64,
    ) -> Result<ProviderConnection> {
        let input = normalize_provider_input(input)?;
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let Some(index) = next
            .providers
            .iter()
            .position(|provider| provider.provider_id == provider_id)
        else {
            return Err(Error::RunNotFound(format!("provider {provider_id}")));
        };
        let model_count = count_provider_models(provider_id, &next.models);
        if model_count > 0 && next.providers[index].model_type != input.model_type {
            return Err(Error::Config(
                "cannot change provider protocol while models use it".into(),
            ));
        }
        next.providers[index].name = input.name;
        next.providers[index].model_type = input.model_type;
        next.providers[index].base_url = input.base_url.clone();
        next.providers[index].use_full_url = input.use_full_url;
        next.providers[index].api_key = input.api_key.clone();
        next.providers[index].custom_headers_enabled = input.custom_headers_enabled;
        next.providers[index].custom_headers = input.custom_headers.clone();
        next.providers[index].updated_at_ms = now;

        for model in &mut next.models {
            if model.provider_id.as_deref() == Some(provider_id) {
                model.model_type = input.model_type;
                model.base_url = input.base_url.clone();
                model.use_full_url = input.use_full_url;
                model.api_key = input.api_key.clone();
                model.custom_headers_enabled = input.custom_headers_enabled;
                model.custom_headers = input.custom_headers.clone();
                model.updated_at_ms = now;
            }
        }

        let updated = next.providers[index].clone();
        sort_document(&mut next);
        self.persist(&next).await?;
        let view = provider_view(&updated, &next.models);
        *state = next;
        Ok(view)
    }

    pub(crate) async fn delete_provider_connection(&self, provider_id: &str) -> Result<()> {
        let mut state = self.state.lock().await;
        let model_count = count_provider_models(provider_id, &state.models);
        if model_count > 0 {
            return Err(Error::Config(format!(
                "provider connection is used by {model_count} models"
            )));
        }
        let mut next = state.clone();
        let Some(index) = next
            .providers
            .iter()
            .position(|provider| provider.provider_id == provider_id)
        else {
            return Err(Error::RunNotFound(format!("provider {provider_id}")));
        };
        next.providers.remove(index);
        self.persist(&next).await?;
        *state = next;
        Ok(())
    }

    async fn persist(&self, document: &ModelConfigDocument) -> Result<()> {
        let Some(path) = self.path.as_deref() else {
            return Ok(());
        };
        write_document(path, document).await
    }
}

fn model_from_input(
    model_hash: String,
    input: ModelConfigInput,
    created_at_ms: i64,
    updated_at_ms: i64,
) -> ModelConfig {
    ModelConfig {
        model_hash,
        sort_order: input.sort_order,
        display_name: input.display_name,
        group_name: input.group_name,
        provider_id: input.provider_id,
        model_type: input.model_type,
        base_url: input.base_url,
        use_full_url: input.use_full_url,
        api_key: input.api_key,
        tooltip_data: input.tooltip_data,
        model_id: input.model_id,
        reasoning_effort: input.reasoning_effort,
        openai_endpoint: input.openai_endpoint,
        openai_extra_params_enabled: input.openai_extra_params_enabled,
        openai_extra_params: input.openai_extra_params,
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: input.custom_headers,
        anthropic_extra_params_enabled: input.anthropic_extra_params_enabled,
        anthropic_extra_params: input.anthropic_extra_params,
        context_window_tokens: input.context_window_tokens,
        max_completion_tokens: input.max_completion_tokens,
        anthropic_max_tokens: input.anthropic_max_tokens,
        anthropic_thinking_effort: input.anthropic_thinking_effort,
        thinking_budget_tokens: input.thinking_budget_tokens,
        created_at_ms,
        updated_at_ms,
    }
}

fn provider_view(
    provider: &StoredProviderConnection,
    models: &[ModelConfig],
) -> ProviderConnection {
    ProviderConnection {
        provider_id: provider.provider_id.clone(),
        name: provider.name.clone(),
        model_type: provider.model_type,
        base_url: provider.base_url.clone(),
        use_full_url: provider.use_full_url,
        api_key: provider.api_key.clone(),
        custom_headers_enabled: provider.custom_headers_enabled,
        custom_headers: provider.custom_headers.clone(),
        model_count: count_provider_models(&provider.provider_id, models),
        created_at_ms: provider.created_at_ms,
        updated_at_ms: provider.updated_at_ms,
    }
}

fn count_provider_models(provider_id: &str, models: &[ModelConfig]) -> i64 {
    models
        .iter()
        .filter(|model| model.provider_id.as_deref() == Some(provider_id))
        .count() as i64
}

fn sort_document(document: &mut ModelConfigDocument) {
    document.version = MODEL_CONFIG_FILE_VERSION;
    document.providers.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.provider_id.cmp(&right.provider_id))
    });
    sort_models(&mut document.models);
}

fn sort_models(models: &mut [ModelConfig]) {
    models.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.display_name.cmp(&right.display_name))
            .then_with(|| left.model_hash.cmp(&right.model_hash))
    });
}

async fn load_legacy_from_sqlite(pool: &SqlitePool) -> Result<ModelConfigDocument> {
    let provider_rows = sqlx::query(
        "SELECT provider_id, name, model_type, base_url, use_full_url, api_key,
                custom_headers_enabled, custom_headers_json, created_at_ms, updated_at_ms
         FROM provider_connections
         ORDER BY name, provider_id",
    )
    .fetch_all(pool)
    .await?;
    let mut providers = Vec::with_capacity(provider_rows.len());
    for row in provider_rows {
        providers.push(StoredProviderConnection {
            provider_id: row.try_get("provider_id")?,
            name: row.try_get("name")?,
            model_type: ModelType::from_str(row.try_get("model_type")?)?,
            base_url: row.try_get("base_url")?,
            use_full_url: row.try_get("use_full_url")?,
            api_key: row.try_get("api_key")?,
            custom_headers_enabled: row.try_get("custom_headers_enabled")?,
            custom_headers: serde_json::from_str(row.try_get("custom_headers_json")?)?,
            created_at_ms: row.try_get("created_at_ms")?,
            updated_at_ms: row.try_get("updated_at_ms")?,
        });
    }

    let model_query = format!(
        "SELECT {LEGACY_MODEL_COLUMNS} FROM model_configs ORDER BY sort_order, display_name"
    );
    let model_rows = sqlx::query(&model_query).fetch_all(pool).await?;
    let mut models = Vec::with_capacity(model_rows.len());
    for row in model_rows {
        models.push(ModelConfig {
            model_hash: row.try_get("model_hash")?,
            sort_order: row.try_get("sort_order")?,
            display_name: row.try_get("display_name")?,
            group_name: row.try_get("group_name")?,
            provider_id: row.try_get("provider_id")?,
            model_type: ModelType::from_str(row.try_get("model_type")?)?,
            base_url: row.try_get("base_url")?,
            use_full_url: row.try_get("use_full_url")?,
            api_key: row.try_get("api_key")?,
            tooltip_data: row.try_get("tooltip_data")?,
            model_id: row.try_get("model_id")?,
            reasoning_effort: row.try_get("reasoning_effort")?,
            openai_endpoint: row.try_get("openai_endpoint")?,
            openai_extra_params_enabled: row.try_get("openai_extra_params_enabled")?,
            openai_extra_params: serde_json::from_str(
                row.try_get::<String, _>("openai_extra_params_json")?
                    .as_str(),
            )?,
            custom_headers_enabled: row.try_get("custom_headers_enabled")?,
            custom_headers: serde_json::from_str(
                row.try_get::<String, _>("custom_headers_json")?.as_str(),
            )?,
            anthropic_extra_params_enabled: row.try_get("anthropic_extra_params_enabled")?,
            anthropic_extra_params: serde_json::from_str(
                row.try_get::<String, _>("anthropic_extra_params_json")?
                    .as_str(),
            )?,
            context_window_tokens: optional_u64(&row, "context_window_tokens")?,
            max_completion_tokens: optional_u64(&row, "max_completion_tokens")?,
            anthropic_max_tokens: optional_u64(&row, "anthropic_max_tokens")?,
            anthropic_thinking_effort: row.try_get("anthropic_thinking_effort")?,
            thinking_budget_tokens: optional_u64(&row, "thinking_budget_tokens")?,
            created_at_ms: row.try_get("created_at_ms")?,
            updated_at_ms: row.try_get("updated_at_ms")?,
        });
    }

    Ok(ModelConfigDocument {
        version: MODEL_CONFIG_FILE_VERSION,
        providers,
        models,
    })
}

async fn clear_legacy_sqlite_tables(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM model_configs")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM provider_connections")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn read_document(path: &Path) -> Result<ModelConfigDocument> {
    let bytes = tokio::fs::read(path).await.map_err(|error| {
        Error::Config(format!(
            "failed to read model configuration at {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        Error::Config(format!(
            "failed to parse model configuration at {}: {error}",
            path.display()
        ))
    })
}

async fn write_document(path: &Path, document: &ModelConfigDocument) -> Result<()> {
    let target = path.to_owned();
    let directory = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_owned();
    let temporary = directory.join(format!(".models.{}.tmp", Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(document)?;
    tokio::task::spawn_blocking(move || {
        let mut attempts = 0;
        loop {
            match write_once(&directory, &temporary, &target, &bytes) {
                Ok(()) => return Ok(()),
                Err((_step, error)) if attempts < 20 && is_transient_windows_error(&error) => {
                    attempts += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err((step, error)) => {
                    let _ = std::fs::remove_file(&temporary);
                    return Err(Error::Config(format!(
                        "failed to write model configuration at {} ({step}): {error}",
                        target.display()
                    )));
                }
            }
        }
    })
    .await
    .map_err(|error| Error::Store(format!("model configuration write task failed: {error}")))?
}

fn write_once(
    directory: &Path,
    temporary: &Path,
    target: &Path,
    bytes: &[u8],
) -> std::result::Result<(), (&'static str, std::io::Error)> {
    use std::io::Write;
    std::fs::create_dir_all(directory).map_err(|error| ("create config directory", error))?;
    let _ = set_directory_permissions(directory);
    let mut file =
        std::fs::File::create(temporary).map_err(|error| ("create temporary file", error))?;
    file.write_all(bytes)
        .map_err(|error| ("write temporary file", error))?;
    file.sync_all()
        .map_err(|error| ("sync temporary file", error))?;
    drop(file);
    let _ = set_file_permissions(temporary);
    std::fs::rename(temporary, target).map_err(|error| ("replace model config file", error))?;
    let _ = set_file_permissions(target);
    Ok(())
}

fn is_transient_windows_error(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        const ACCESS_DENIED: i32 = 5;
        const SHARING_VIOLATION: i32 = 32;
        matches!(
            error.raw_os_error(),
            Some(ACCESS_DENIED | SHARING_VIOLATION)
        )
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn set_directory_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn set_file_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn optional_u64(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<Option<u64>> {
    row.try_get::<Option<i64>, _>(column)?
        .map(|value| {
            u64::try_from(value).map_err(|_| Error::Config(format!("{column} cannot be negative")))
        })
        .transpose()
}

fn default_version() -> u32 {
    MODEL_CONFIG_FILE_VERSION
}

fn empty_object() -> serde_json::Value {
    serde_json::json!({})
}
