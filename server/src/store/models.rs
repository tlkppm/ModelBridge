//! Persists model and provider configuration.
use crate::{
    model::{ModelConfig, ModelConfigInput},
    Result,
};

use super::{now_ms, Store};

impl Store {
    pub async fn models(&self) -> Result<Vec<ModelConfig>> {
        Ok(self.models.models().await)
    }

    pub async fn model(&self, hash: &str) -> Result<Option<ModelConfig>> {
        Ok(self.models.model(hash).await)
    }

    pub async fn create_model(&self, input: &ModelConfigInput) -> Result<ModelConfig> {
        let mut models = self.create_models(std::slice::from_ref(input)).await?;
        Ok(models.remove(0))
    }

    pub async fn create_models(&self, inputs: &[ModelConfigInput]) -> Result<Vec<ModelConfig>> {
        self.models.create_models(inputs, now_ms()).await
    }

    pub(super) async fn create_models_if_missing(
        &self,
        inputs: &[ModelConfigInput],
    ) -> Result<usize> {
        self.models.create_models_if_missing(inputs, now_ms()).await
    }

    pub async fn update_model(
        &self,
        current_hash: &str,
        input: &ModelConfigInput,
    ) -> Result<ModelConfig> {
        let now = now_ms();
        let (updated, previous_hash) = self.models.update_model(current_hash, input, now).await?;
        if updated.model_hash != previous_hash {
            let _write = self.writes.lock().await;
            let mut transaction = self.pool.begin().await?;
            sqlx::query("UPDATE llm_calls SET model_hash = NULL WHERE model_hash = ?")
                .bind(&previous_hash)
                .execute(&mut *transaction)
                .await?;
            sqlx::query(
                "UPDATE service_settings SET value_json = json_set(value_json, '$.connection_model_hash', ?), updated_at_ms = ? WHERE setting_key = 'image_generation' AND json_extract(value_json, '$.connection_model_hash') = ?",
            )
            .bind(&updated.model_hash)
            .bind(now)
            .bind(&previous_hash)
            .execute(&mut *transaction)
            .await?;
            transaction.commit().await?;
        }
        Ok(updated)
    }

    pub async fn delete_model(&self, hash: &str) -> Result<()> {
        self.models.delete_model(hash).await?;
        let _write = self.writes.lock().await;
        sqlx::query("UPDATE llm_calls SET model_hash = NULL WHERE model_hash = ?")
            .bind(hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn reorder_models(&self, model_hashes: &[String]) -> Result<Vec<ModelConfig>> {
        self.models.reorder_models(model_hashes, now_ms()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::ModelType,
        store::{ProviderConnectionInput, Store},
    };

    fn model_input(group_name: Option<&str>) -> ModelConfigInput {
        ModelConfigInput {
            sort_order: 0,
            display_name: "Test Model".into(),
            group_name: group_name.map(String::from),
            provider_id: None,
            model_type: ModelType::OpenAi,
            base_url: "https://example.com/v1/chat/completions".into(),
            use_full_url: true,
            api_key: "test-key".into(),
            tooltip_data: "Test Model".into(),
            model_id: "test-model".into(),
            reasoning_effort: None,
            openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: None,
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
        }
    }

    /// 分组名是纯展示字段:入库时去除首尾空白、空串归一为 NULL,
    /// 更新分组名不得改变模型身份哈希。
    #[tokio::test]
    async fn group_name_round_trips_without_changing_model_identity() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();

        let created = store
            .create_model(&model_input(Some("  My Group  ")))
            .await
            .unwrap();
        assert_eq!(created.group_name.as_deref(), Some("My Group"));

        let renamed = store
            .update_model(&created.model_hash, &model_input(Some("Renamed")))
            .await
            .unwrap();
        assert_eq!(renamed.model_hash, created.model_hash);
        assert_eq!(renamed.group_name.as_deref(), Some("Renamed"));

        let cleared = store
            .update_model(&created.model_hash, &model_input(Some("   ")))
            .await
            .unwrap();
        assert_eq!(cleared.model_hash, created.model_hash);
        assert_eq!(cleared.group_name, None);
    }

    #[tokio::test]
    async fn model_configs_migrate_from_sqlite_to_standalone_file_and_survive_database_reset() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("cursor-byok.db");
        let models_path = directory.path().join("models.json");
        let url = format!("sqlite://{}", db_path.display());

        let initial = Store::connect(&url).await.unwrap();
        std::fs::remove_file(&models_path).unwrap();
        sqlx::query(
            "INSERT INTO provider_connections(
                provider_id, name, model_type, base_url, use_full_url, api_key,
                custom_headers_enabled, custom_headers_json, created_at_ms, updated_at_ms
             ) VALUES ('provider:legacy-1', 'Legacy Provider', 'openai', 'https://example.com', 0, 'legacy-key', 0, '{}', 100, 100)",
        )
        .execute(initial.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO model_configs(
                model_hash, sort_order, display_name, group_name, provider_id, model_type, base_url,
                use_full_url, api_key, tooltip_data, model_id, reasoning_effort, openai_endpoint,
                openai_extra_params_enabled, openai_extra_params_json, custom_headers_enabled,
                custom_headers_json, anthropic_extra_params_enabled, anthropic_extra_params_json,
                context_window_tokens, max_completion_tokens, anthropic_max_tokens,
                anthropic_thinking_effort, thinking_budget_tokens, created_at_ms, updated_at_ms
             ) VALUES (
                'hash0001', 1, 'Legacy Model', 'Legacy Group', 'provider:legacy-1', 'openai',
                'https://example.com', 0, 'legacy-key', 'Legacy Model', 'gpt-test', NULL,
                '/chat/completions', 0, '{}', 0, '{}', 0, '{}', NULL, NULL, NULL, NULL, NULL, 100, 100
             )",
        )
        .execute(initial.pool())
        .await
        .unwrap();
        initial.pool().close().await;

        let migrated = Store::connect(&url).await.unwrap();
        assert!(models_path.exists());
        assert_eq!(migrated.models_config_path(), Some(models_path.as_path()));

        let providers = migrated.provider_connections().await.unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].provider_id, "provider:legacy-1");
        assert_eq!(providers[0].model_count, 1);

        let models = migrated.models().await.unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model_hash, "hash0001");
        assert_eq!(models[0].display_name, "Legacy Model");

        let sqlite_model_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM model_configs")
            .fetch_one(migrated.pool())
            .await
            .unwrap();
        let sqlite_provider_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_connections")
                .fetch_one(migrated.pool())
                .await
                .unwrap();
        assert_eq!(sqlite_model_rows, 0);
        assert_eq!(sqlite_provider_rows, 0);
        migrated.pool().close().await;

        for suffix in ["", "-wal", "-shm"] {
            let mut target = db_path.as_os_str().to_os_string();
            target.push(suffix);
            let _ = std::fs::remove_file(target);
        }

        let reopened = Store::connect(&url).await.unwrap();
        assert_eq!(reopened.provider_connections().await.unwrap().len(), 1);
        let reopened_models = reopened.models().await.unwrap();
        assert_eq!(reopened_models.len(), 1);
        assert_eq!(reopened_models[0].model_hash, "hash0001");
    }

    #[tokio::test]
    async fn provider_updates_propagate_to_linked_models_and_delete_is_guarded() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        let provider = store
            .create_provider_connection(&ProviderConnectionInput {
                name: "Primary".into(),
                model_type: ModelType::OpenAi,
                base_url: "https://api.example.com".into(),
                use_full_url: false,
                api_key: "key-one".into(),
                custom_headers_enabled: false,
                custom_headers: serde_json::json!({}),
            })
            .await
            .unwrap();

        let mut input = model_input(Some("Primary"));
        input.provider_id = Some(provider.provider_id.clone());
        input.base_url = provider.base_url.clone();
        input.use_full_url = false;
        input.api_key = provider.api_key.clone();
        let created = store.create_model(&input).await.unwrap();

        assert!(store
            .delete_provider_connection(&provider.provider_id)
            .await
            .is_err());

        let updated_provider = store
            .update_provider_connection(
                &provider.provider_id,
                &ProviderConnectionInput {
                    name: "Primary Renamed".into(),
                    model_type: ModelType::OpenAi,
                    base_url: "https://api2.example.com".into(),
                    use_full_url: false,
                    api_key: "key-two".into(),
                    custom_headers_enabled: true,
                    custom_headers: serde_json::json!({"x-env": "prod"}),
                },
            )
            .await
            .unwrap();
        assert_eq!(updated_provider.model_count, 1);

        let linked_model = store.model(&created.model_hash).await.unwrap().unwrap();
        assert_eq!(linked_model.base_url, "https://api2.example.com");
        assert_eq!(linked_model.api_key, "key-two");
        assert!(linked_model.custom_headers_enabled);

        store.delete_model(&created.model_hash).await.unwrap();
        store
            .delete_provider_connection(&provider.provider_id)
            .await
            .unwrap();
        assert!(store.provider_connections().await.unwrap().is_empty());
    }
}
