use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{model::ModelType, Error, Result};

use super::{now_ms, Store};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProviderConnectionInput {
    pub name: String,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    #[serde(default)]
    pub use_full_url: bool,
    pub api_key: String,
    #[serde(default)]
    pub custom_headers_enabled: bool,
    #[serde(default = "empty_object")]
    pub custom_headers: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProviderConnection {
    pub provider_id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    pub use_full_url: bool,
    pub api_key: String,
    pub custom_headers_enabled: bool,
    pub custom_headers: serde_json::Value,
    pub model_count: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl Store {
    pub async fn provider_connections(&self) -> Result<Vec<ProviderConnection>> {
        sqlx::query(
            "SELECT p.provider_id, p.name, p.model_type, p.base_url, p.use_full_url,
                    p.api_key, p.custom_headers_enabled, p.custom_headers_json,
                    COUNT(m.model_hash) AS model_count, p.created_at_ms, p.updated_at_ms
             FROM provider_connections p
             LEFT JOIN model_configs m ON m.provider_id = p.provider_id
             GROUP BY p.provider_id
             ORDER BY p.name, p.provider_id",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(provider_from_row)
        .collect()
    }

    pub async fn provider_connection(
        &self,
        provider_id: &str,
    ) -> Result<Option<ProviderConnection>> {
        sqlx::query(
            "SELECT p.provider_id, p.name, p.model_type, p.base_url, p.use_full_url,
                    p.api_key, p.custom_headers_enabled, p.custom_headers_json,
                    COUNT(m.model_hash) AS model_count, p.created_at_ms, p.updated_at_ms
             FROM provider_connections p
             LEFT JOIN model_configs m ON m.provider_id = p.provider_id
             WHERE p.provider_id = ?
             GROUP BY p.provider_id",
        )
        .bind(provider_id)
        .fetch_optional(&self.pool)
        .await?
        .map(provider_from_row)
        .transpose()
    }

    pub async fn create_provider_connection(
        &self,
        input: &ProviderConnectionInput,
    ) -> Result<ProviderConnection> {
        let input = normalize_provider_input(input)?;
        let provider_id = format!("provider:fit-{}", Uuid::new_v4());
        let now = now_ms();
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO provider_connections(
                provider_id, name, model_type, base_url, use_full_url, api_key,
                custom_headers_enabled, custom_headers_json, created_at_ms, updated_at_ms
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&provider_id)
        .bind(&input.name)
        .bind(input.model_type.as_str())
        .bind(&input.base_url)
        .bind(input.use_full_url)
        .bind(&input.api_key)
        .bind(input.custom_headers_enabled)
        .bind(serde_json::to_string(&input.custom_headers)?)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.provider_connection(&provider_id)
            .await?
            .ok_or_else(|| Error::Store("created provider connection disappeared".into()))
    }

    pub async fn update_provider_connection(
        &self,
        provider_id: &str,
        input: &ProviderConnectionInput,
    ) -> Result<ProviderConnection> {
        let input = normalize_provider_input(input)?;
        let current = self
            .provider_connection(provider_id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {provider_id}")))?;
        if current.model_count > 0 && current.model_type != input.model_type {
            return Err(Error::Config(
                "cannot change provider protocol while models use it".into(),
            ));
        }
        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE provider_connections SET name = ?, model_type = ?, base_url = ?,
                use_full_url = ?, api_key = ?, custom_headers_enabled = ?,
                custom_headers_json = ?, updated_at_ms = ? WHERE provider_id = ?",
        )
        .bind(&input.name)
        .bind(input.model_type.as_str())
        .bind(&input.base_url)
        .bind(input.use_full_url)
        .bind(&input.api_key)
        .bind(input.custom_headers_enabled)
        .bind(serde_json::to_string(&input.custom_headers)?)
        .bind(now)
        .bind(provider_id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("provider {provider_id}")));
        }
        sqlx::query(
            "UPDATE model_configs SET model_type = ?, base_url = ?, use_full_url = ?,
                api_key = ?, custom_headers_enabled = ?, custom_headers_json = ?, updated_at_ms = ?
             WHERE provider_id = ?",
        )
        .bind(input.model_type.as_str())
        .bind(&input.base_url)
        .bind(input.use_full_url)
        .bind(&input.api_key)
        .bind(input.custom_headers_enabled)
        .bind(serde_json::to_string(&input.custom_headers)?)
        .bind(now)
        .bind(provider_id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        self.provider_connection(provider_id)
            .await?
            .ok_or_else(|| Error::Store("updated provider connection disappeared".into()))
    }

    pub async fn delete_provider_connection(&self, provider_id: &str) -> Result<()> {
        let _write = self.writes.lock().await;
        let model_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM model_configs WHERE provider_id = ?")
                .bind(provider_id)
                .fetch_one(&self.pool)
                .await?;
        if model_count > 0 {
            return Err(Error::Config(format!(
                "provider connection is used by {model_count} models"
            )));
        }
        let result = sqlx::query("DELETE FROM provider_connections WHERE provider_id = ?")
            .bind(provider_id)
            .execute(&self.pool)
            .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("provider {provider_id}")));
        }
        Ok(())
    }
}

fn normalize_provider_input(input: &ProviderConnectionInput) -> Result<ProviderConnectionInput> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(Error::Config("provider name cannot be empty".into()));
    }
    let base_url = crate::model::normalize_request_url(&input.base_url)?;
    let api_key = input.api_key.trim();
    if api_key.is_empty() {
        return Err(Error::Config("provider API key cannot be empty".into()));
    }
    if !input.custom_headers.is_object() {
        return Err(Error::Config(
            "provider custom headers must be an object".into(),
        ));
    }
    if let Some(headers) = input.custom_headers.as_object() {
        for value in headers.values() {
            if !value.is_string() {
                return Err(Error::Config(
                    "provider custom header values must be strings".into(),
                ));
            }
        }
    }
    Ok(ProviderConnectionInput {
        name: name.to_owned(),
        model_type: input.model_type,
        base_url,
        use_full_url: input.use_full_url,
        api_key: api_key.to_owned(),
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: input.custom_headers.clone(),
    })
}

fn provider_from_row(row: sqlx::sqlite::SqliteRow) -> Result<ProviderConnection> {
    Ok(ProviderConnection {
        provider_id: row.try_get("provider_id")?,
        name: row.try_get("name")?,
        model_type: row.try_get::<String, _>("model_type")?.parse()?,
        base_url: row.try_get("base_url")?,
        use_full_url: row.try_get("use_full_url")?,
        api_key: row.try_get("api_key")?,
        custom_headers_enabled: row.try_get("custom_headers_enabled")?,
        custom_headers: serde_json::from_str(row.try_get("custom_headers_json")?)?,
        model_count: row.try_get("model_count")?,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn empty_object() -> serde_json::Value {
    serde_json::json!({})
}
