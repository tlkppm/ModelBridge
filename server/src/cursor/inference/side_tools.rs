use std::{collections::HashSet, time::Duration};

use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{Extension, State},
    http::{header, HeaderMap, HeaderValue, Request, Response, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::DateTime;
use prost::Message;
use sha2::{Digest, Sha256};

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    cursor::{
        protocol::{
            connect,
            inference::{
                run_generate_image_response, run_web_fetch_response, run_x_search_response,
                RunDescribeImageRequest, RunDescribeImageResponse, RunGenerateImageError,
                RunGenerateImageRequest, RunGenerateImageResponse, RunGenerateImageSuccess,
                RunWebFetchError, RunWebFetchRequest, RunWebFetchResponse, RunWebFetchSuccess,
                RunWebSearchRequest, RunWebSearchResponse, RunXSearchCitation, RunXSearchError,
                RunXSearchRequest, RunXSearchResponse, RunXSearchSuccess,
                StartRunInferenceImagePrecaptionRequest, StartRunInferenceImagePrecaptionResponse,
                WebSearchDocument, PRECAPTION_OUTCOME_NOT_NEEDED,
            },
        },
        services::images::{self, ReferenceImage},
        transport::TransportRegistry,
    },
    local_app,
    search::{SearchHit, WebFetch, WebSearch},
    Error, Result,
};

use super::run_ready::is_local_model_id;
use crate::cursor::protocol::image::decode_base64_or_data_url;

pub const RUN_WEB_SEARCH_PATH: &str = "/aiserver.v1.AiService/RunWebSearch";
pub const RUN_WEB_FETCH_PATH: &str = "/aiserver.v1.AiService/RunWebFetch";
pub const RUN_X_SEARCH_PATH: &str = "/aiserver.v1.AiService/RunXSearch";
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
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: RunWebSearchRequest = connect::decode_unary(&body)?;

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

pub async fn run_x_search(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffer_request(request).await?;
    let payload: RunXSearchRequest = connect::decode_unary(&body)?;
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
        let request_headers = parts.headers.clone();
        let upstream =
            proxy::forward_buffered(&proxy, Request::from_parts(parts, Body::from(body))).await?;
        let fallback_needed = upstream.status == StatusCode::UNAUTHORIZED
            || upstream.status == StatusCode::FORBIDDEN
            || (upstream.status.is_success()
                && connect::decode_unary::<RunXSearchResponse>(&upstream.body)
                    .ok()
                    .is_some_and(|decoded| should_fallback_upstream_x_search(&decoded)));
        if !fallback_needed {
            return Ok(upstream.into_response());
        }
        tracing::info!(
            query = %payload.query.trim(),
            status = %upstream.status,
            "upstream RunXSearch unavailable for account; handling locally"
        );
        let response = execute_local_x_search(&registry, &payload).await;
        return encode_unary_response(&request_headers, &response);
    }

    let response = execute_local_x_search(&registry, &payload).await;
    encode_unary_response(&parts.headers, &response)
}

async fn execute_local_x_search(
    registry: &TransportRegistry,
    payload: &RunXSearchRequest,
) -> RunXSearchResponse {
    let query = payload.query.trim();
    if query.is_empty() {
        return RunXSearchResponse {
            result: Some(run_x_search_response::Result::Error(RunXSearchError {
                error: "X search query is empty.".into(),
                provider_status_code: None,
            })),
        };
    }

    let allowed = normalize_x_handles(&payload.allowed_x_handles);
    let excluded = normalize_x_handles(&payload.excluded_x_handles);
    let from_date = payload
        .from_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let to_date = payload
        .to_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let mut any_backend_succeeded = false;
    let mut last_error = None;

    match search_x_via_news_rss(
        registry.store(),
        query,
        from_date,
        to_date,
        &allowed,
        &excluded,
    )
    .await
    {
        Ok(posts) => {
            any_backend_succeeded = true;
            if !posts.is_empty() {
                tracing::info!(
                    query = %query,
                    hits = posts.len(),
                    source = "google_news_rss",
                    "handled RunXSearch locally"
                );
                return build_x_search_success_from_posts(posts);
            }
        }
        Err(error) => {
            tracing::warn!(query = %query, %error, "Google News RSS X search failed");
            last_error = Some(error);
        }
    }

    let web_queries = build_x_web_fallback_queries(query, from_date, to_date, &allowed, &excluded);
    let search = WebSearch::managed_web_only(registry.store().clone());
    for candidate in &web_queries {
        match search.search(candidate).await {
            Ok(found) => {
                any_backend_succeeded = true;
                let filtered = filter_and_rank_x_hits_strict(found, &allowed, &excluded);
                if !filtered.is_empty() {
                    tracing::info!(
                        query = %query,
                        hits = filtered.len(),
                        source = "web_only_fallback",
                        "handled RunXSearch locally"
                    );
                    return build_x_search_success_from_hits(filtered, &allowed);
                }
            }
            Err(error) => {
                tracing::warn!(
                    query = %candidate,
                    %error,
                    "local RunXSearch web fallback query failed"
                );
                last_error = Some(error.to_string());
            }
        }
    }

    if !any_backend_succeeded {
        if let Some(error) = last_error {
            tracing::warn!(query = %query, %error, "local RunXSearch failed across all sources");
            return RunXSearchResponse {
                result: Some(run_x_search_response::Result::Error(RunXSearchError {
                    error,
                    provider_status_code: None,
                })),
            };
        }
    }

    RunXSearchResponse {
        result: Some(run_x_search_response::Result::Success(RunXSearchSuccess {
            answer: "No matching X posts were found for this query.".into(),
            citations: Vec::new(),
        })),
    }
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
            tracing::warn!(
                index,
                "RunGenerateImage rejected invalid reference image data"
            );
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
        Ok(generated) => {
            tracing::info!(
                mime_type = %generated.mime_type,
                image_bytes = generated.bytes.len(),
                reference_count = references.len(),
                "RunGenerateImage decoded image for client"
            );
            RunGenerateImageResponse {
                result: Some(run_generate_image_response::Result::Success(
                    RunGenerateImageSuccess {
                        image_data: STANDARD.encode(&generated.bytes),
                        mime_type: generated.mime_type,
                    },
                )),
            }
        }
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
            let reason = match &error {
                Error::Config(_) => "configuration",
                Error::Http(source) if source.is_timeout() => "timeout",
                Error::Http(_) => "transport",
                Error::Protocol(_) => "input",
                Error::Json(_) => "invalid_json",
                Error::Provider(_) if provider_status_code.is_some() => "provider_status",
                Error::Provider(_) => "invalid_image_response",
                _ => "internal",
            };
            tracing::warn!(
                reason,
                provider_status_code,
                content_safety_blocked,
                "RunGenerateImage failed"
            );
            RunGenerateImageResponse {
                result: Some(run_generate_image_response::Result::Error(
                    RunGenerateImageError {
                        error: crate::cursor::protocol::errors::user_message(&error),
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct XPostHit {
    author: Option<String>,
    published_date: Option<String>,
    text: String,
    snippet: String,
    url: String,
    is_profile_stub: bool,
}

fn should_fallback_upstream_x_search(response: &RunXSearchResponse) -> bool {
    let Some(run_x_search_response::Result::Error(error)) = &response.result else {
        return false;
    };
    let lower = error.error.to_ascii_lowercase();
    lower.contains("not available for this account")
        || lower.contains("not enabled for this account")
        || lower.contains("permission")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
}

fn normalize_x_handles(raw: &[String]) -> Vec<String> {
    let mut handles = Vec::new();
    for item in raw {
        let cleaned = item.trim().trim_start_matches('@').to_ascii_lowercase();
        if !cleaned.is_empty()
            && cleaned
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !handles.contains(&cleaned)
        {
            handles.push(cleaned);
        }
    }
    handles
}

fn build_x_news_rss_query(
    query: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
    allowed: &[String],
    excluded: &[String],
) -> String {
    let mut parts = Vec::new();
    if allowed.len() == 1 {
        parts.push(format!("site:x.com/{}", allowed[0]));
    } else if allowed.len() > 1 && allowed.len() <= 6 {
        let scoped = allowed
            .iter()
            .map(|handle| format!("site:x.com/{handle}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        parts.push(format!("({scoped})"));
    } else {
        parts.push("site:x.com".to_owned());
        if !allowed.is_empty() {
            let group = allowed
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(" OR ");
            parts.push(format!("({group})"));
        }
    }
    for handle in excluded.iter().take(6) {
        parts.push(format!("-site:x.com/{handle}"));
    }
    if let Some(date) = from_date {
        parts.push(format!("after:{date}"));
    }
    if let Some(date) = to_date {
        parts.push(format!("before:{date}"));
    }
    parts.push(query.to_owned());
    parts.join(" ")
}

fn google_news_locale(query: &str) -> (&'static str, &'static str, &'static str) {
    let mut has_han = false;
    for ch in query.chars() {
        if matches!(ch, '\u{3040}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}') {
            return ("ja", "JP", "JP:ja");
        }
        if matches!(ch, '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}') {
            return ("ko", "KR", "KR:ko");
        }
        if matches!(ch, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}') {
            has_han = true;
        }
    }
    if has_han {
        ("zh-CN", "CN", "CN:zh-Hans")
    } else {
        ("en-US", "US", "US:en")
    }
}

async fn search_x_via_news_rss(
    store: &crate::store::Store,
    query: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
    allowed: &[String],
    excluded: &[String],
) -> std::result::Result<Vec<XPostHit>, String> {
    let rss_query = build_x_news_rss_query(query, from_date, to_date, allowed, excluded);
    let primary_locale = google_news_locale(query);
    let client = crate::network::client(store)
        .await
        .map_err(|error| format!("HTTP client failed: {error}"))?;

    let mut posts =
        fetch_x_news_rss_once(&client, &rss_query, primary_locale, allowed, excluded).await?;
    if posts.is_empty() && primary_locale.0 != "en-US" {
        if let Ok(en_posts) = fetch_x_news_rss_once(
            &client,
            &rss_query,
            ("en-US", "US", "US:en"),
            allowed,
            excluded,
        )
        .await
        {
            posts = en_posts;
        }
    }
    Ok(posts)
}

async fn fetch_x_news_rss_once(
    client: &reqwest::Client,
    rss_query: &str,
    locale: (&str, &str, &str),
    allowed: &[String],
    excluded: &[String],
) -> std::result::Result<Vec<XPostHit>, String> {
    let encoded: String = url::form_urlencoded::byte_serialize(rss_query.as_bytes()).collect();
    let url = format!(
        "https://news.google.com/rss/search?q={encoded}&hl={}&gl={}&ceid={}",
        locale.0, locale.1, locale.2
    );
    let response = client
        .get(&url)
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (compatible; PrismGate/1.0; +https://github.com/tlkppm/ModelBridge)",
        )
        .header(
            reqwest::header::ACCEPT,
            "application/rss+xml, application/xml, text/xml;q=0.9, */*;q=0.1",
        )
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|error| format!("X RSS search request failed: {error}"))?;
    if !response.status().is_success() {
        return Err(format!("X RSS search returned HTTP {}", response.status()));
    }
    let body = response
        .text()
        .await
        .map_err(|error| format!("X RSS search body failed: {error}"))?;
    Ok(parse_x_rss_items(&body, allowed, excluded))
}

fn parse_x_rss_items(xml: &str, allowed: &[String], excluded: &[String]) -> Vec<XPostHit> {
    let default_author = (allowed.len() == 1).then(|| allowed[0].clone());
    let mut seen = HashSet::new();
    let mut posts = Vec::new();

    for chunk in xml.split("<item>").skip(1) {
        let Some(end) = chunk.find("</item>") else {
            continue;
        };
        let item_xml = &chunk[..end];
        let Some(raw_title) = extract_xml_tag_value(item_xml, "title") else {
            continue;
        };
        let Some(link) = extract_xml_tag_value(item_xml, "link") else {
            continue;
        };
        let link = link.trim().to_owned();
        if link.is_empty() {
            continue;
        }
        let source_url = extract_source_url(item_xml);
        let source_is_x = source_url
            .as_deref()
            .and_then(|value| reqwest::Url::parse(value).ok())
            .and_then(|parsed| parsed.host_str().map(is_x_host))
            .unwrap_or(false);
        let link_is_x = reqwest::Url::parse(&link)
            .ok()
            .and_then(|parsed| parsed.host_str().map(is_x_host))
            .unwrap_or(false);
        if !source_is_x && !link_is_x {
            continue;
        }

        let text = clean_x_post_title(&raw_title);
        if text.is_empty() {
            continue;
        }

        let author = extract_x_handle_from_url(&link)
            .or_else(|| extract_at_handle_in_parens(&text))
            .or_else(|| default_author.clone());
        if author
            .as_deref()
            .is_some_and(|handle| excluded.iter().any(|item| item == handle))
        {
            continue;
        }

        let dedup_key = text.to_ascii_lowercase();
        if !seen.insert(dedup_key) {
            continue;
        }

        let published_date =
            extract_xml_tag_value(item_xml, "pubDate").and_then(|raw| parse_rfc2822_date(&raw));
        let is_profile_stub = is_bare_x_profile_stub(&text);

        posts.push(XPostHit {
            author,
            published_date,
            text,
            snippet: String::new(),
            url: link,
            is_profile_stub,
        });
    }

    posts.sort_by_key(|post| post.is_profile_stub);
    posts.truncate(10);
    posts
}

fn extract_xml_tag_value(xml: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut search_start = 0;
    while let Some(rel_start) = xml[search_start..].find(&open_prefix) {
        let start = search_start + rel_start;
        let after_name = start + open_prefix.len();
        let next_byte = xml.as_bytes().get(after_name).copied()?;
        if next_byte == b'>' || next_byte.is_ascii_whitespace() {
            let open_end = xml[after_name..].find('>')? + after_name + 1;
            let close_start = xml[open_end..].find(&close_tag)? + open_end;
            let raw = xml[open_end..close_start].trim();
            let inner = raw
                .strip_prefix("<![CDATA[")
                .and_then(|value| value.strip_suffix("]]>"))
                .unwrap_or(raw);
            return Some(decode_xml_entities(inner));
        }
        search_start = after_name;
    }
    None
}

fn extract_source_url(item_xml: &str) -> Option<String> {
    let start = item_xml.find("<source")?;
    let end = item_xml[start..].find('>')? + start;
    let tag = &item_xml[start..end];
    for quote in ['"', '\''] {
        let needle = format!("url={quote}");
        if let Some(pos) = tag.find(&needle) {
            let value_start = pos + needle.len();
            if let Some(value_end) = tag[value_start..].find(quote) {
                return Some(decode_xml_entities(
                    &tag[value_start..value_start + value_end],
                ));
            }
        }
    }
    None
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let entity = &after_amp[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn clean_x_post_title(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .strip_suffix(" - X")
        .or_else(|| collapsed.strip_suffix(" - Twitter"))
        .or_else(|| collapsed.strip_suffix(" / X"))
        .or_else(|| collapsed.strip_suffix(" / Twitter"))
        .or_else(|| collapsed.strip_suffix(" | X"))
        .unwrap_or(&collapsed);
    trimmed.trim().to_owned()
}

fn is_bare_x_profile_stub(cleaned: &str) -> bool {
    let char_count = cleaned.chars().count();
    if char_count < 24 && !cleaned.contains(' ') {
        return true;
    }
    if cleaned.ends_with(" on X") && char_count < 80 {
        return true;
    }
    cleaned.contains("(@") && cleaned.ends_with(')') && char_count < 60
}

fn extract_at_handle_in_parens(text: &str) -> Option<String> {
    let start = text.find("(@")? + 2;
    let end = text[start..].find(')')? + start;
    let candidate = text[start..end].trim().to_ascii_lowercase();
    if !candidate.is_empty()
        && candidate
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        Some(candidate)
    } else {
        None
    }
}

fn parse_rfc2822_date(raw: &str) -> Option<String> {
    DateTime::parse_from_rfc2822(raw.trim())
        .ok()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn build_x_web_fallback_queries(
    query: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
    allowed: &[String],
    excluded: &[String],
) -> Vec<String> {
    let mut queries = Vec::new();
    let mut primary = Vec::new();
    if allowed.len() == 1 {
        primary.push(format!("site:x.com/{}", allowed[0]));
    } else {
        primary.push("site:x.com".to_owned());
        if !allowed.is_empty() {
            primary.push(
                allowed
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }
    for handle in excluded.iter().take(4) {
        primary.push(format!("-site:x.com/{handle}"));
    }
    if let Some(date) = from_date {
        primary.push(format!("after:{date}"));
    }
    if let Some(date) = to_date {
        primary.push(format!("before:{date}"));
    }
    primary.push(query.to_owned());
    queries.push(primary.join(" "));

    let mut twitter_query = Vec::new();
    if allowed.len() == 1 {
        twitter_query.push(format!("site:twitter.com/{}", allowed[0]));
    } else {
        twitter_query.push("site:twitter.com".to_owned());
        if !allowed.is_empty() {
            twitter_query.push(
                allowed
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }
    twitter_query.push(query.to_owned());
    let secondary = twitter_query.join(" ");
    if !queries.contains(&secondary) {
        queries.push(secondary);
    }
    queries
}

fn is_x_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower == "x.com"
        || lower.ends_with(".x.com")
        || lower == "twitter.com"
        || lower.ends_with(".twitter.com")
}

fn extract_x_handle_from_url(raw_url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw_url).ok()?;
    let host = parsed.host_str()?;
    if !is_x_host(host) {
        return None;
    }
    let first = parsed
        .path_segments()?
        .find(|segment| !segment.is_empty())?
        .trim_start_matches('@')
        .to_ascii_lowercase();
    if matches!(
        first.as_str(),
        "i" | "home" | "explore" | "search" | "hashtag" | "intent" | "share" | "settings"
    ) {
        return None;
    }
    (!first.is_empty()).then_some(first)
}

fn x_hit_priority(url: &str) -> u8 {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return 3;
    };
    let Some(host) = parsed.host_str() else {
        return 3;
    };
    if !is_x_host(host) {
        return 2;
    }
    if parsed.path().contains("/status/") {
        0
    } else {
        1
    }
}

fn filter_and_rank_x_hits_strict(
    hits: Vec<SearchHit>,
    allowed: &[String],
    excluded: &[String],
) -> Vec<SearchHit> {
    let mut x_only: Vec<SearchHit> = hits
        .into_iter()
        .filter(|hit| {
            reqwest::Url::parse(&hit.url)
                .ok()
                .and_then(|parsed| parsed.host_str().map(is_x_host))
                .unwrap_or(false)
        })
        .filter(|hit| {
            let Some(handle) = extract_x_handle_from_url(&hit.url) else {
                return true;
            };
            !excluded.contains(&handle)
        })
        .collect();

    x_only.sort_by_key(|hit| x_hit_priority(&hit.url));

    if !allowed.is_empty() {
        let strict: Vec<SearchHit> = x_only
            .iter()
            .filter(|hit| {
                extract_x_handle_from_url(&hit.url).is_some_and(|handle| allowed.contains(&handle))
            })
            .cloned()
            .collect();
        if !strict.is_empty() {
            return strict.into_iter().take(10).collect();
        }
    }

    x_only.into_iter().take(10).collect()
}

fn build_x_search_success_from_hits(
    hits: Vec<SearchHit>,
    allowed: &[String],
) -> RunXSearchResponse {
    let default_author = (allowed.len() == 1).then(|| allowed[0].clone());
    let posts = hits
        .into_iter()
        .map(|hit| {
            let text = clean_x_post_title(&hit.title);
            let author = extract_x_handle_from_url(&hit.url)
                .or_else(|| extract_at_handle_in_parens(&text))
                .or_else(|| default_author.clone());
            XPostHit {
                author,
                published_date: None,
                is_profile_stub: is_bare_x_profile_stub(&text),
                text,
                snippet: hit.chunk.trim().to_owned(),
                url: hit.url,
            }
        })
        .collect();
    build_x_search_success_from_posts(posts)
}

fn build_x_search_success_from_posts(posts: Vec<XPostHit>) -> RunXSearchResponse {
    let mut lines = Vec::with_capacity(posts.len());
    let mut citations = Vec::with_capacity(posts.len());

    for (index, post) in posts.into_iter().enumerate() {
        let mut prefix_parts = Vec::new();
        if let Some(author) = post.author.as_deref() {
            prefix_parts.push(format!("@{author}"));
        }
        if let Some(date) = post.published_date.as_deref() {
            prefix_parts.push(format!("[{date}]"));
        }
        let body_text = if post.text.is_empty() {
            post.url.clone()
        } else {
            post.text.clone()
        };
        let heading = if prefix_parts.is_empty() {
            body_text.clone()
        } else {
            format!("{} {}", prefix_parts.join(" "), body_text)
        };
        if post.snippet.is_empty() {
            lines.push(format!("{}. {}", index + 1, heading));
        } else {
            lines.push(format!("{}. {}\n   {}", index + 1, heading, post.snippet));
        }
        let citation_title = if post.text.is_empty() {
            truncate_chars(&heading, 120)
        } else {
            truncate_chars(&post.text, 120)
        };
        citations.push(RunXSearchCitation {
            url: post.url,
            title: citation_title,
        });
    }

    RunXSearchResponse {
        result: Some(run_x_search_response::Result::Success(RunXSearchSuccess {
            answer: lines.join("\n\n"),
            citations,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hit(url: &str, title: &str, chunk: &str) -> SearchHit {
        SearchHit::new(title, url, chunk, vec!["google"])
    }

    #[test]
    fn builds_x_news_rss_query_with_handles_and_dates() {
        let allowed = normalize_x_handles(&["@OpenAI".into(), "xai".into(), "@openai".into()]);
        let excluded = normalize_x_handles(&["@spam_bot".into()]);
        assert_eq!(allowed, vec!["openai", "xai"]);
        assert_eq!(excluded, vec!["spam_bot"]);

        let multi = build_x_news_rss_query(
            "grok release",
            Some("2026-01-01"),
            Some("2026-12-31"),
            &allowed,
            &excluded,
        );
        assert_eq!(
            multi,
            "(site:x.com/openai OR site:x.com/xai) -site:x.com/spam_bot after:2026-01-01 before:2026-12-31 grok release"
        );

        let single = build_x_news_rss_query("Grok", None, None, &["xai".into()], &[]);
        assert_eq!(single, "site:x.com/xai Grok");

        assert_eq!(google_news_locale("Grok release").0, "en-US");
        assert_eq!(google_news_locale("人工智能 Grok").0, "zh-CN");
        assert_eq!(google_news_locale("クロード 最新").0, "ja");
        assert_eq!(google_news_locale("클로드 출시").0, "ko");
    }

    #[test]
    fn parses_x_rss_items_strictly_and_deprioritizes_profile_stubs() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><rss><channel>
            <item>
                <title>Grok - X</title>
                <link>https://news.google.com/rss/articles/profile1</link>
                <pubDate>Fri, 10 Nov 2023 00:26:15 GMT</pubDate>
                <source url="https://x.com">X</source>
            </item>
            <item>
                <title>Unrelated paper on arXiv</title>
                <link>https://arxiv.org/abs/2601.00001</link>
                <pubDate>Sat, 12 Dec 2026 10:00:00 GMT</pubDate>
                <source url="https://arxiv.org">arXiv</source>
            </item>
            <item>
                <title>Blocked account (@spam_bot) post - X</title>
                <link>https://news.google.com/rss/articles/spam1</link>
                <pubDate>Sat, 12 Dec 2026 12:00:00 GMT</pubDate>
                <source url="https://x.com">X</source>
            </item>
            <item>
                <title><![CDATA[Grok &amp; Build shipped today &#8212; try it now! - X]]></title>
                <link>https://news.google.com/rss/articles/post1</link>
                <pubDate>Sat, 12 Dec 2026 19:25:52 GMT</pubDate>
                <source url="https://x.com">X</source>
            </item>
        </channel></rss>"#;

        let posts = parse_x_rss_items(xml, &["xai".into()], &["spam_bot".into()]);
        assert_eq!(posts.len(), 2);
        assert_eq!(
            posts[0].text,
            "Grok & Build shipped today \u{2014} try it now!"
        );
        assert_eq!(posts[0].published_date.as_deref(), Some("2026-12-12"));
        assert_eq!(posts[0].author.as_deref(), Some("xai"));
        assert_eq!(posts[1].text, "Grok");

        let response = build_x_search_success_from_posts(posts);
        let Some(run_x_search_response::Result::Success(success)) = response.result else {
            panic!("expected RunXSearchSuccess");
        };
        assert!(success
            .answer
            .contains("@xai [2026-12-12] Grok & Build shipped today"));
        assert_eq!(success.citations.len(), 2);
        assert_eq!(
            success.citations[0].url,
            "https://news.google.com/rss/articles/post1"
        );
    }

    #[test]
    fn filters_non_x_and_excluded_handles_and_prioritizes_x_status_urls() {
        let hits = vec![
            sample_hit("https://arxiv.org/abs/1234", "Paper", "Irrelevant"),
            sample_hit("https://en.wikipedia.org/wiki/Grok", "Wiki", "Irrelevant"),
            sample_hit("https://x.com/spam_bot/status/1", "Spam", "Ignored post"),
            sample_hit(
                "https://x.com/xai/status/2",
                "xAI Announcement - X",
                "Grok Build update",
            ),
            sample_hit("https://twitter.com/xai", "xAI Profile", "Official"),
        ];
        let filtered = filter_and_rank_x_hits_strict(hits, &["xai".into()], &["spam_bot".into()]);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].url, "https://x.com/xai/status/2");
        assert_eq!(filtered[1].url, "https://twitter.com/xai");

        let response = build_x_search_success_from_hits(filtered, &["xai".into()]);
        let Some(run_x_search_response::Result::Success(success)) = response.result else {
            panic!("expected RunXSearchSuccess");
        };
        assert!(success.answer.contains("@xai xAI Announcement"));
        assert!(success.answer.contains("Grok Build update"));
        assert_eq!(success.citations.len(), 2);
        assert_eq!(success.citations[0].url, "https://x.com/xai/status/2");
    }

    #[test]
    fn detects_upstream_account_unavailability_errors() {
        let unavailable = RunXSearchResponse {
            result: Some(run_x_search_response::Result::Error(RunXSearchError {
                error: "X search is not available for this account.".into(),
                provider_status_code: None,
            })),
        };
        assert!(should_fallback_upstream_x_search(&unavailable));

        let invalid = RunXSearchResponse {
            result: Some(run_x_search_response::Result::Error(RunXSearchError {
                error: "X search query is empty.".into(),
                provider_status_code: None,
            })),
        };
        assert!(!should_fallback_upstream_x_search(&invalid));
    }
}
