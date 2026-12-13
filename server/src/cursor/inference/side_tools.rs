use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{Extension, State},
    http::{header, HeaderMap, HeaderValue, Request, Response, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use prost::Message;
use sha2::{Digest, Sha256};

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    cursor::{
        protocol::{
            connect,
            inference::{
                run_generate_image_response, run_web_fetch_response, RunDescribeImageRequest,
                RunDescribeImageResponse, RunGenerateImageError, RunGenerateImageRequest,
                RunGenerateImageResponse, RunGenerateImageSuccess, RunWebFetchError,
                RunWebFetchRequest, RunWebFetchResponse, RunWebFetchSuccess, RunWebSearchRequest,
                RunWebSearchResponse, StartRunInferenceImagePrecaptionRequest,
                StartRunInferenceImagePrecaptionResponse, WebSearchDocument,
                PRECAPTION_OUTCOME_NOT_NEEDED,
            },
        },
        services::images::{self, ReferenceImage},
        transport::TransportRegistry,
    },
    local_app,
    search::{WebFetch, WebSearch},
    Error, Result,
};

use super::{request::decode_base64_or_data_url, run_ready::is_local_model_id};

pub const RUN_WEB_SEARCH_PATH: &str = "/aiserver.v1.AiService/RunWebSearch";
pub const RUN_WEB_FETCH_PATH: &str = "/aiserver.v1.AiService/RunWebFetch";
pub const RUN_GENERATE_IMAGE_PATH: &str = "/aiserver.v1.AiService/RunGenerateImage";
pub const RUN_DESCRIBE_IMAGE_PATH: &str = "/aiserver.v1.AiService/RunDescribeImage";
pub const START_IMAGE_PRECAPTION_PATH: &str =
    "/aiserver.v1.InferenceService/StartRunInferenceImagePrecaption";
pub const RECORD_FOLLOWUP_CLASSIFICATION_PATH: &str =
    "/aiserver.v1.InferenceService/RecordAgentFollowupClassification";
pub const RECORD_POST_TURN_LABELING_PATH: &str =
    "/aiserver.v1.InferenceService/RecordAgentPostTurnLabeling";

#[derive(Clone, Copy, PartialEq, Message)]
struct EmptyProto {}

pub async fn run_web_search(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: RunWebSearchRequest = connect::decode_unary(&body)?;
    let local_loop = registry
        .store()
        .cursor_runtime_settings()
        .await?
        .local_loop_enabled;
    let unsigned = payload
        .call_signature
        .as_deref()
        .is_none_or(|sig| sig.trim().is_empty());
    let handle_locally = is_local_model_id(&payload.model_id, registry.store()).await?
        || local_app::request_uses_local_cursor_token(&parts.headers)
        || (local_loop && unsigned);
    if !handle_locally {
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }

    let search = WebSearch::managed(registry.store().clone());
    let response = match search.search(&payload.search_term).await {
        Ok(hits) => RunWebSearchResponse {
            answer: None,
            documents: hits
                .into_iter()
                .map(|hit| WebSearchDocument {
                    url: hit.url,
                    title: hit.title,
                    text: hit.chunk,
                })
                .collect(),
        },
        Err(error) => RunWebSearchResponse {
            answer: Some(format!("Web search failed: {error}")),
            documents: Vec::new(),
        },
    };
    encode_unary_response(&parts.headers, &response)
}

pub async fn run_web_fetch(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: RunWebFetchRequest = connect::decode_unary(&body)?;
    let local_loop = registry
        .store()
        .cursor_runtime_settings()
        .await?
        .local_loop_enabled;
    let unsigned = payload
        .call_signature
        .as_deref()
        .is_none_or(|sig| sig.trim().is_empty());
    let handle_locally =
        local_app::request_uses_local_cursor_token(&parts.headers) || (local_loop && unsigned);
    if !handle_locally {
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }

    let fetcher = WebFetch::managed(registry.store().clone(), registry.web_cache().clone());
    let response = match fetcher.fetch(&payload.url).await {
        Ok(page) => RunWebFetchResponse {
            result: Some(run_web_fetch_response::Result::Success(
                RunWebFetchSuccess {
                    content: page.markdown,
                },
            )),
        },
        Err(error) => {
            let message = error.to_string();
            let is_timeout = message.to_ascii_lowercase().contains("timed out");
            RunWebFetchResponse {
                result: Some(run_web_fetch_response::Result::Error(RunWebFetchError {
                    error: message,
                    is_timeout,
                })),
            }
        }
    };
    encode_unary_response(&parts.headers, &response)
}

pub async fn run_generate_image(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: RunGenerateImageRequest = connect::decode_unary(&body)?;
    let handle_locally = is_local_model_id(&payload.model_id, registry.store()).await?
        || local_app::request_uses_local_cursor_token(&parts.headers);
    if !handle_locally {
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }

    let mut references = Vec::with_capacity(payload.reference_images.len());
    for (index, reference) in payload.reference_images.iter().enumerate() {
        let Some((mime_type, bytes)) =
            decode_base64_or_data_url(&reference.data, &reference.mime_type)
        else {
            let response = RunGenerateImageResponse {
                result: Some(run_generate_image_response::Result::Error(
                    RunGenerateImageError {
                        error: format!("invalid base64 reference image at index {index}"),
                        model_restricted: false,
                        provider_status_code: None,
                        content_safety_blocked: false,
                    },
                )),
            };
            return encode_unary_response(&parts.headers, &response);
        };
        let ext = extension_for_mime(&mime_type);
        references.push(ReferenceImage {
            filename: format!("reference-{index}.{ext}"),
            bytes,
            mime_type,
        });
    }

    let response = match images::generate(
        registry.store(),
        "run-inference",
        &payload.description,
        payload.aspect_ratio.as_deref(),
        &references,
    )
    .await
    {
        Ok(generated) => RunGenerateImageResponse {
            result: Some(run_generate_image_response::Result::Success(
                RunGenerateImageSuccess {
                    image_data: STANDARD.encode(&generated.bytes),
                    mime_type: generated.mime_type,
                },
            )),
        },
        Err(error) => {
            let (provider_status_code, content_safety_blocked) = match &error {
                Error::Provider(failure) => {
                    let lower = failure.message.to_ascii_lowercase();
                    let blocked = lower.contains("safety")
                        || lower.contains("content_policy")
                        || lower.contains("content filter");
                    (failure.status.map(i32::from), blocked)
                }
                _ => (None, false),
            };
            RunGenerateImageResponse {
                result: Some(run_generate_image_response::Result::Error(
                    RunGenerateImageError {
                        error: error.to_string(),
                        model_restricted: false,
                        provider_status_code,
                        content_safety_blocked,
                    },
                )),
            }
        }
    };
    encode_unary_response(&parts.headers, &response)
}

pub async fn run_describe_image(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: RunDescribeImageRequest = connect::decode_unary(&body)?;
    let handle_locally = is_local_model_id(&payload.model_id, registry.store()).await?
        || local_app::request_uses_local_cursor_token(&parts.headers);
    if !handle_locally {
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }

    let response = RunDescribeImageResponse {
        applicable: false,
        description: None,
    };
    encode_unary_response(&parts.headers, &response)
}

pub async fn start_image_precaption(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: StartRunInferenceImagePrecaptionRequest = connect::decode_unary(&body)?;
    let handle_locally = is_local_model_id(&payload.model_name, registry.store()).await?
        || local_app::request_uses_local_cursor_token(&parts.headers);
    if !handle_locally {
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }

    let content_sha256 = hex::encode(Sha256::digest(&payload.image));
    let response = StartRunInferenceImagePrecaptionResponse {
        outcome: PRECAPTION_OUTCOME_NOT_NEEDED,
        content_sha256,
    };
    encode_unary_response(&parts.headers, &response)
}

pub async fn record_telemetry(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let local_loop = registry
        .store()
        .cursor_runtime_settings()
        .await?
        .local_loop_enabled;
    let handle_locally =
        local_loop || local_app::request_uses_local_cursor_token(request.headers());
    if !handle_locally {
        return proxy::forward(Extension(proxy), request).await;
    }
    let (parts, _body) = buffer_request(request).await?;
    encode_unary_response(&parts.headers, &EmptyProto {})
}

async fn buffer_request(request: Request<Body>) -> Result<(axum::http::request::Parts, Bytes)> {
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| Error::Protocol(format!("cannot read request body: {error}")))?;
    Ok((parts, bytes))
}

fn encode_unary_response<M: Message>(
    request_headers: &HeaderMap,
    message: &M,
) -> Result<Response<Body>> {
    let framed = request_headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| {
            ct.to_ascii_lowercase()
                .starts_with("application/connect+proto")
        });

    if framed {
        let frame = connect::encode_message(message)?;
        let end = connect::encode_end_stream();
        let mut combined = Vec::with_capacity(frame.len() + end.len());
        combined.extend_from_slice(&frame);
        combined.extend_from_slice(&end);
        let mut response = Response::new(Body::from(combined));
        *response.status_mut() = StatusCode::OK;
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/connect+proto"),
        );
        response
            .headers_mut()
            .insert("connect-protocol-version", HeaderValue::from_static("1"));
        return Ok(response);
    }

    let body = message.encode_to_vec();
    let length = body.len();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&length.to_string()).expect("valid content length"),
    );
    Ok(response)
}

fn extension_for_mime(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    }
}
