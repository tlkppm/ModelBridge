use axum::{
    body::Body,
    extract::Path,
    http::{Response, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use crate::Result;

#[derive(Clone, Debug, Default, Serialize)]
pub struct AdRuntime {
    pub slots: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AdDismissalInput {
    pub reason: String,
}

pub async fn get() -> Result<Json<AdRuntime>> {
    Ok(Json(AdRuntime::default()))
}

pub async fn image(
    Path(_file_name): Path<String>,
) -> std::result::Result<Response<Body>, StatusCode> {
    Err(StatusCode::NOT_FOUND)
}

pub async fn dismiss(
    Path(_ad_id): Path<String>,
    Json(_input): Json<AdDismissalInput>,
) -> Result<StatusCode> {
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn promotions_return_empty_without_remote_requests() {
        let Json(runtime) = get().await.unwrap();
        assert!(runtime.slots.is_empty());

        let status = dismiss(
            Path("ad-1".into()),
            Json(AdDismissalInput {
                reason: String::new(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::NO_CONTENT);

        let image_result = image(Path("missing.png".into())).await;
        assert_eq!(image_result.unwrap_err(), StatusCode::NOT_FOUND);
    }
}
