use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};

use crate::{
    store::{ProviderConnection, ProviderConnectionInput},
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

pub async fn gateway_setup(State(service): State<ControlService>) -> Result<Json<bool>> {
    let store = service.store();
    if !store.claim_gateway_setup().await?
        || store.cpamc_auto_dismissed().await?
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
        return Ok(Json(false));
    }
    let (cpamc, magpie) = tokio::join!(cpamc::is_present(), magpie::is_present());
    Ok(Json(!cpamc && !magpie))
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
