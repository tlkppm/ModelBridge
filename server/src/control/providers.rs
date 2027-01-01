use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};

use crate::{
    store::{ProviderConnection, ProviderConnectionInput, Store},
    Result,
};

use super::ControlService;
use crate::local_app::{cpamc, magpie};

fn known_gateway(name: &str, base_url: &str) -> bool {
    if cpamc::is_cpamc_connection(name, base_url) || magpie::is_magpie_url(base_url, name) {
        return true;
    }
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    matches!(
        url.port(),
        Some(cpamc::DEFAULT_PORT | magpie::DEFAULT_MAGPIE_PORT)
    ) || url.host_str().is_some_and(|host| {
        host.split('.')
            .any(|part| matches!(part, "cpamc" | "cliproxyapi" | "cli-proxy-api" | "magpie"))
    })
}

#[derive(serde::Deserialize)]
pub struct GatewaySetupQuery {
    #[serde(default)]
    welcome: bool,
}

pub async fn gateway_setup(
    State(service): State<ControlService>,
    Query(query): Query<GatewaySetupQuery>,
) -> Result<Json<serde_json::Value>> {
    let status = gateway_setup_status(service.store(), query.welcome).await?;
    Ok(Json(status))
}

async fn gateway_setup_status(store: &Store, welcome: bool) -> Result<serde_json::Value> {
    let first_visit = store.claim_gateway_setup().await?;
    let suggest_gateway = first_visit
        && match needs_gateway(store).await {
            Ok(suggest) => suggest,
            Err(error) if welcome => {
                tracing::warn!(%error, "gateway detection failed during first launch");
                false
            }
            Err(error) => return Err(error),
        };
    if welcome {
        return Ok(serde_json::json!({
            "first_visit": first_visit,
            "suggest_gateway": suggest_gateway,
        }));
    }
    Ok(suggest_gateway.into())
}

async fn needs_gateway(store: &Store) -> Result<bool> {
    if store.cpamc_auto_dismissed().await?
        || store.magpie_auto_dismissed().await?
        || store
            .provider_connections()
            .await?
            .iter()
            .any(|entry| known_gateway(&entry.name, &entry.base_url))
        || store.models().await?.iter().any(|model| {
            known_gateway(
                model.group_name.as_deref().unwrap_or_default(),
                &model.base_url,
            )
        })
    {
        return Ok(false);
    }
    let (cpamc, magpie) = tokio::join!(cpamc::is_present(), magpie::is_present());
    Ok(!cpamc && !magpie)
}

pub async fn list(State(service): State<ControlService>) -> Result<Json<Vec<ProviderConnection>>> {
    Ok(Json(service.provider_connections().await?))
}

pub async fn create(
    State(service): State<ControlService>,
    Json(input): Json<ProviderConnectionInput>,
) -> Result<(StatusCode, Json<ProviderConnection>)> {
    Ok((
        StatusCode::CREATED,
        Json(service.create_provider_connection(input).await?),
    ))
}

pub async fn update(
    State(service): State<ControlService>,
    Path(provider_id): Path<String>,
    Json(input): Json<ProviderConnectionInput>,
) -> Result<Json<ProviderConnection>> {
    Ok(Json(
        service
            .update_provider_connection(&provider_id, input)
            .await?,
    ))
}

pub async fn remove(
    State(service): State<ControlService>,
    Path(provider_id): Path<String>,
) -> Result<StatusCode> {
    service.delete_provider_connection(&provider_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn welcome_is_shown_once_even_when_installation_is_not_suggested() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        store.set_magpie_auto_dismissed(true).await.unwrap();
        let first = gateway_setup_status(&store, true).await.unwrap();
        assert_eq!(
            first,
            serde_json::json!({"first_visit": true, "suggest_gateway": false})
        );
        let repeat = gateway_setup_status(&store, true).await.unwrap();
        assert_eq!(
            repeat,
            serde_json::json!({"first_visit": false, "suggest_gateway": false})
        );
        assert_eq!(gateway_setup_status(&store, false).await.unwrap(), false);
    }

    #[tokio::test]
    async fn existing_gateway_setup_dismissal_survives_the_welcome_update() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        store.set_cpamc_auto_dismissed(true).await.unwrap();
        assert_eq!(gateway_setup_status(&store, false).await.unwrap(), false);
        let status = gateway_setup_status(&store, true).await.unwrap();
        assert_eq!(status["first_visit"], false);
        assert_eq!(status["suggest_gateway"], false);
    }

    #[test]
    fn detects_saved_gateways_without_contacting_remote_servers() {
        for (name, url) in [
            ("CPAMC remote", "https://gateway.example/v1"),
            ("Magpie", "https://gateway.example/proxy"),
            ("Other", "https://magpie.example/v1"),
            ("Other", "https://server.example:8317/v1"),
            ("Other", "http://127.0.0.1:3425"),
        ] {
            assert!(known_gateway(name, url));
        }
        assert!(!known_gateway("Other", "https://gateway.example/magpie"));
        assert!(!known_gateway("Other", "https://notmagpie.example/v1"));
    }
}
