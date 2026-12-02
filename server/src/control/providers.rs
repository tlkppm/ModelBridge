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
