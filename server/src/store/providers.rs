use serde::{Deserialize, Serialize};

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
        Ok(self.models.provider_connections().await)
    }

    pub async fn provider_connection(
        &self,
        provider_id: &str,
    ) -> Result<Option<ProviderConnection>> {
        Ok(self.models.provider_connection(provider_id).await)
    }

    pub async fn create_provider_connection(
        &self,
        input: &ProviderConnectionInput,
    ) -> Result<ProviderConnection> {
        self.models
            .create_provider_connection(input, now_ms())
            .await
    }

    pub async fn update_provider_connection(
        &self,
        provider_id: &str,
        input: &ProviderConnectionInput,
    ) -> Result<ProviderConnection> {
        self.models
            .update_provider_connection(provider_id, input, now_ms())
            .await
    }

    pub async fn delete_provider_connection(&self, provider_id: &str) -> Result<()> {
        self.models.delete_provider_connection(provider_id).await
    }
}

pub(super) fn normalize_provider_input(
    input: &ProviderConnectionInput,
) -> Result<ProviderConnectionInput> {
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

fn empty_object() -> serde_json::Value {
    serde_json::json!({})
}
