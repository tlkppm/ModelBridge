use std::{io::Cursor, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{
    header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE},
    Url,
};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    model::{append_standard_endpoint, is_sensitive_header, ModelType},
    store::{
        ImageGenerationKeyAction, ImageGenerationMode, ImageGenerationSettings,
        ImageGenerationSettingsInput, ImageGenerationSettingsView, Store,
    },
    Error, Result,
};

const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_TOTAL_REFERENCE_BYTES: usize = 40 * 1024 * 1024;
pub const MAX_REFERENCE_IMAGES: usize = 16;
const MAX_RESPONSE_BYTES: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4 + 1024 * 1024;
const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;
const MAX_ERROR_BYTES: usize = 16 * 1024;

pub struct GeneratedImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub file_path: String,
}

#[derive(Clone, Debug)]
pub struct ReferenceImage {
    pub filename: String,
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

struct ImageConnection {
    url: Url,
    api_key: String,
    custom_headers: Value,
}

impl ImageConnection {
    fn headers(&self, conversation_id: &str) -> Result<HeaderMap> {
        let mut headers = crate::provider::custom_headers(&self.custom_headers, conversation_id)?;
        if !self.api_key.is_empty() && !headers.contains_key(AUTHORIZATION) {
            let value = HeaderValue::from_str(&format!("Bearer {}", self.api_key))
                .map_err(|_| Error::Config("invalid image API key".into()))?;
            headers.insert(AUTHORIZATION, value);
        }
        for (name, value) in &mut headers {
            if is_sensitive_header(name.as_str()) {
                value.set_sensitive(true);
            }
        }
        Ok(headers)
    }

    fn models_url(&self) -> Result<Url> {
        let mut url = self.url.clone();
        let path = url.path().trim_end_matches('/');
        let prefix = path
            .strip_suffix("/images/generations")
            .or_else(|| path.strip_suffix("/images/edits"))
            .ok_or_else(|| {
                Error::Config(
                    "cannot derive a model catalog from this image URL; enter the image model manually"
                        .into(),
                )
            })?;
        url.set_path(&format!("{prefix}/models"));
        Ok(url)
    }

    fn edits_url(&self) -> Result<Url> {
        let mut url = self.url.clone();
        let path = url.path().trim_end_matches('/');
        if path.ends_with("/images/edits") {
            return Ok(url);
        }
        let prefix = path.strip_suffix("/images/generations").ok_or_else(|| {
            Error::Config(
                "cannot derive an image edit endpoint from this image URL; configure a standard base URL or an /images/generations endpoint"
                    .into(),
            )
        })?;
        url.set_path(&format!("{prefix}/images/edits"));
        Ok(url)
    }
}

pub async fn settings_view(
    store: &Store,
    settings: ImageGenerationSettings,
) -> Result<ImageGenerationSettingsView> {
    let has_selection = match settings.mode {
        ImageGenerationMode::Existing => !settings.connection_model_hash.is_empty(),
        ImageGenerationMode::Independent => !settings.base_url.is_empty(),
    };
    let (available, endpoint_url, configuration_error) = if settings.enabled || has_selection {
        match resolve_connection(store, &settings).await {
            Ok(connection) => {
                let mut url = connection.url;
                url.set_query(None);
                (true, Some(url.to_string()), None)
            }
            Err(Error::Config(message)) => (false, None, Some(message)),
            Err(error) => return Err(error),
        }
    } else {
        (false, None, None)
    };
    Ok(ImageGenerationSettingsView {
        enabled: settings.enabled,
        mode: settings.mode,
        connection_model_hash: settings.connection_model_hash,
        base_url: settings.base_url,
        use_full_url: settings.use_full_url,
        image_model: settings.image_model,
        has_api_key: !settings.api_key.is_empty(),
        configured: settings.enabled && available,
        configuration_error,
        endpoint_url,
    })
}

pub async fn prepare_settings(
    store: &Store,
    input: ImageGenerationSettingsInput,
) -> Result<ImageGenerationSettings> {
    let current = store.image_generation_settings().await?;
    if input.mode == ImageGenerationMode::Existing {
        let settings = ImageGenerationSettings {
            enabled: input.enabled,
            mode: ImageGenerationMode::Existing,
            connection_model_hash: input.connection_model_hash.trim().to_owned(),
            image_model: input.image_model.trim().to_owned(),
            ..current
        };
        if settings.enabled {
            resolve_connection(store, &settings).await?;
        }
        return Ok(settings);
    }
    let base_url = input.base_url.trim().to_owned();
    if !base_url.is_empty() {
        validate_url(&base_url)?;
    }
    let supplied_key = input.api_key.as_deref().unwrap_or("").trim();
    let api_key = match input.key_action {
        ImageGenerationKeyAction::Keep => {
            if !supplied_key.is_empty() {
                return Err(Error::Config(
                    "select replace to update the image API key".into(),
                ));
            }
            if !current.api_key.is_empty() && origin(&base_url)? != origin(&current.base_url)? {
                return Err(Error::Config(
                    "the image API origin changed; replace or explicitly clear the saved API key"
                        .into(),
                ));
            }
            current.api_key
        }
        ImageGenerationKeyAction::Replace => {
            if supplied_key.is_empty() {
                return Err(Error::Config(
                    "a replacement image API key is required".into(),
                ));
            }
            supplied_key.to_owned()
        }
        ImageGenerationKeyAction::Clear => {
            if !supplied_key.is_empty() {
                return Err(Error::Config(
                    "cannot replace and clear the image API key together".into(),
                ));
            }
            String::new()
        }
    };
    let settings = ImageGenerationSettings {
        enabled: input.enabled,
        mode: input.mode,
        connection_model_hash: input.connection_model_hash.trim().to_owned(),
        base_url,
        use_full_url: input.use_full_url,
        api_key,
        image_model: input.image_model.trim().to_owned(),
    };
    if settings.enabled {
        resolve_connection(store, &settings).await?;
    }
    Ok(settings)
}

pub async fn is_available(store: &Store) -> Result<bool> {
    let settings = store.image_generation_settings().await?;
    if !settings.is_configured() {
        return Ok(false);
    }
    match resolve_connection(store, &settings).await {
        Ok(_) => Ok(true),
        Err(Error::Config(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

pub async fn model_catalog(store: &Store, input: ImageGenerationSettingsInput) -> Result<Value> {
    let settings = prepare_settings(store, input).await?;
    let connection = resolve_connection(store, &settings).await?;
    let headers = connection.headers("")?;
    let response = image_client(store, Duration::from_secs(30))
        .await?
        .get(connection.models_url()?)
        .headers(headers.clone())
        .send()
        .await
        .map_err(|error| Error::Http(error.without_url()))?;
    let body = response_body(response, MAX_CATALOG_BYTES, "Image model catalog", &headers).await?;
    let value: Value = serde_json::from_slice(&body)?;
    if !value.get("data").unwrap_or(&value).is_array() {
        return Err(Error::provider(
            "image model catalog does not contain a model list".into(),
        ));
    }
    Ok(value)
}

pub async fn generate(
    store: &Store,
    conversation_id: &str,
    description: &str,
    aspect_ratio: Option<&str>,
    reference_images: &[ReferenceImage],
) -> Result<GeneratedImage> {
    if reference_images.len() > MAX_REFERENCE_IMAGES {
        return Err(Error::Protocol(format!(
            "GenerateImage supports at most {MAX_REFERENCE_IMAGES} reference images"
        )));
    }
    let total_reference_bytes = reference_images
        .iter()
        .try_fold(0usize, |total, image| total.checked_add(image.bytes.len()))
        .unwrap_or(usize::MAX);
    if total_reference_bytes > MAX_TOTAL_REFERENCE_BYTES {
        return Err(Error::Protocol(
            "reference images exceed the total size limit".into(),
        ));
    }
    let settings = store.image_generation_settings().await?;
    if !settings.is_configured() {
        return Err(Error::Config(
            "image generation is disabled or not configured".into(),
        ));
    }
    let connection = resolve_connection(store, &settings).await?;
    let headers = connection.headers(conversation_id)?;
    let size = aspect_ratio.map(image_size).transpose()?;
    let client = image_client(store, Duration::from_secs(180)).await?;
    let response_bytes = if reference_images.is_empty() {
        tracing::info!("sending independent image generation request");
        match send_generation_request(
            &client,
            connection.url.clone(),
            &headers,
            description,
            &settings.image_model,
            size,
            true,
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(error) if should_retry_without_response_format(&error) => {
                send_generation_request(
                    &client,
                    connection.url,
                    &headers,
                    description,
                    &settings.image_model,
                    size,
                    false,
                )
                .await?
            }
            Err(error) => return Err(error),
        }
    } else {
        let edit_url = connection.edits_url()?;
        tracing::info!(
            reference_count = reference_images.len(),
            "sending independent image edit request"
        );
        match send_edit_request(
            &client,
            edit_url.clone(),
            &headers,
            description,
            &settings.image_model,
            size,
            reference_images,
            true,
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(error) if should_retry_without_response_format(&error) => {
                send_edit_request(
                    &client,
                    edit_url,
                    &headers,
                    description,
                    &settings.image_model,
                    size,
                    reference_images,
                    false,
                )
                .await?
            }
            Err(error) => return Err(error),
        }
    };
    decode_generated_image(&response_bytes)
}

pub fn validate_reference_image(
    bytes: Vec<u8>,
    path: &str,
    index: usize,
) -> Result<ReferenceImage> {
    if bytes.is_empty() {
        return Err(Error::Protocol(format!(
            "Not an image: {path}. No image was generated."
        )));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(Error::Protocol(format!(
            "Reference image exceeds the size limit: {path}. No image was generated."
        )));
    }
    let format = image::guess_format(&bytes)
        .map_err(|_| Error::Protocol(format!("Not an image: {path}. No image was generated.")))?;
    let (mime_type, ext) = match format {
        image::ImageFormat::Png => ("image/png", ".png"),
        image::ImageFormat::Jpeg => ("image/jpeg", ".jpg"),
        image::ImageFormat::WebP => ("image/webp", ".webp"),
        image::ImageFormat::Gif => ("image/gif", ".gif"),
        _ => {
            return Err(Error::Protocol(format!(
                "Unsupported reference image format for {path}; must be PNG, JPEG, WebP, or GIF. No image was generated."
            )))
        }
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| {
        Error::Protocol(format!(
            "Could not read {path}: image exceeds decoder limits or cannot be decoded. No image was generated."
        ))
    })?;
    if decoded.width() == 0 || decoded.height() == 0 {
        return Err(Error::Protocol(format!(
            "Not an image: {path}. No image was generated."
        )));
    }
    Ok(ReferenceImage {
        filename: sanitize_reference_filename(path, ext, index),
        bytes,
        mime_type: mime_type.into(),
    })
}

pub fn build_output_path(
    save_folder: &str,
    requested_filename: Option<&str>,
    mime_type: &str,
    timestamp_ms: u64,
) -> String {
    let separator = if save_folder.contains('\\') || has_windows_drive_prefix(save_folder) {
        '\\'
    } else {
        '/'
    };
    let trimmed_root = trim_trailing_separators(save_folder.trim());
    let ext = extension_for_mime(mime_type);
    let stem = requested_filename
        .and_then(extract_safe_basename)
        .map(|name| apply_extension(&name, ext))
        .unwrap_or_else(|| format!("generated-image-{timestamp_ms}{ext}"));
    if trimmed_root.ends_with(separator) {
        format!("{trimmed_root}assets{separator}{stem}")
    } else {
        format!("{trimmed_root}{separator}assets{separator}{stem}")
    }
}

pub fn resolve_saved_path(asked: &str, reported: &str) -> String {
    let reported = reported.trim();
    if reported.is_empty() {
        return asked.to_owned();
    }
    if is_absolute_path(reported) {
        return reported.to_owned();
    }
    let Some(basename) = extract_safe_basename(reported) else {
        return asked.to_owned();
    };
    match asked.rfind(['/', '\\']) {
        Some(pos) => format!("{}{basename}", &asked[..=pos]),
        None => basename,
    }
}

async fn send_generation_request(
    client: &reqwest::Client,
    url: Url,
    headers: &HeaderMap,
    description: &str,
    model: &str,
    size: Option<&str>,
    include_response_format: bool,
) -> Result<Vec<u8>> {
    let mut body = serde_json::json!({
        "prompt": description,
        "n": 1,
    });
    if include_response_format {
        body["response_format"] = Value::String("b64_json".into());
    }
    if !model.is_empty() {
        body["model"] = Value::String(model.into());
    }
    if let Some(size) = size {
        body["size"] = Value::String(size.into());
    }
    let response = client
        .post(url)
        .headers(headers.clone())
        .json(&body)
        .send()
        .await
        .map_err(|error| Error::Http(error.without_url()))?;
    response_body(response, MAX_RESPONSE_BYTES, "OpenAI Images", headers).await
}

#[allow(clippy::too_many_arguments)]
async fn send_edit_request(
    client: &reqwest::Client,
    url: Url,
    headers: &HeaderMap,
    description: &str,
    model: &str,
    size: Option<&str>,
    reference_images: &[ReferenceImage],
    include_response_format: bool,
) -> Result<Vec<u8>> {
    let (content_type, body) = build_multipart_edit_body(
        description,
        model,
        size,
        reference_images,
        include_response_format,
    );
    let mut request_headers = headers.clone();
    let content_type_value = HeaderValue::from_str(&content_type)
        .map_err(|_| Error::Protocol("invalid multipart content type".into()))?;
    request_headers.insert(CONTENT_TYPE, content_type_value);
    let response = client
        .post(url)
        .headers(request_headers.clone())
        .body(body)
        .send()
        .await
        .map_err(|error| Error::Http(error.without_url()))?;
    response_body(
        response,
        MAX_RESPONSE_BYTES,
        "OpenAI Images",
        &request_headers,
    )
    .await
}

fn build_multipart_edit_body(
    description: &str,
    model: &str,
    size: Option<&str>,
    reference_images: &[ReferenceImage],
    include_response_format: bool,
) -> (String, Vec<u8>) {
    let boundary = format!("----ModelBridgeBoundary{}", Uuid::new_v4().simple());
    let estimated_bytes = reference_images
        .iter()
        .map(|image| image.bytes.len() + 256)
        .sum::<usize>()
        + description.len()
        + 512;
    let mut body = Vec::with_capacity(estimated_bytes);
    push_multipart_text(&mut body, &boundary, "prompt", description);
    push_multipart_text(&mut body, &boundary, "n", "1");
    if include_response_format {
        push_multipart_text(&mut body, &boundary, "response_format", "b64_json");
    }
    if !model.is_empty() {
        push_multipart_text(&mut body, &boundary, "model", model);
    }
    if let Some(size) = size {
        push_multipart_text(&mut body, &boundary, "size", size);
    }
    let field_name = if reference_images.len() == 1 {
        "image"
    } else {
        "image[]"
    };
    for image in reference_images {
        push_multipart_file(
            &mut body,
            &boundary,
            field_name,
            &image.filename,
            &image.mime_type,
            &image.bytes,
        );
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn push_multipart_text(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(value.as_bytes());
    body.extend_from_slice(b"\r\n");
}

fn push_multipart_file(
    body: &mut Vec<u8>,
    boundary: &str,
    name: &str,
    filename: &str,
    mime_type: &str,
    bytes: &[u8],
) {
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {mime_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
}

fn should_retry_without_response_format(error: &Error) -> bool {
    matches!(
        error,
        Error::Provider(failure)
            if failure.status == Some(400)
                && (failure.param.as_deref() == Some("response_format")
                    || failure.message.to_ascii_lowercase().contains("response_format"))
    )
}

fn decode_generated_image(response_bytes: &[u8]) -> Result<GeneratedImage> {
    let payload: Value = serde_json::from_slice(response_bytes)?;
    let encoded = payload
        .pointer("/data/0/b64_json")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Error::provider(
                "image response does not contain b64_json; no image was generated for display"
                    .into(),
            )
        })?;
    let encoded = strip_data_url_prefix(encoded.trim());
    if encoded.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
        return Err(Error::provider(
            "generated image exceeds the size limit".into(),
        ));
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| Error::provider("generated image is not valid base64".into()))?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err(Error::provider(
            "generated image exceeds the size limit".into(),
        ));
    }
    let format = image::guess_format(&bytes)
        .map_err(|_| Error::provider("generated image format is invalid".into()))?;
    let mime_type = match format {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::WebP => "image/webp",
        _ => {
            return Err(Error::provider(
                "generated image must be PNG, JPEG, or WebP".into(),
            ))
        }
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| {
        Error::provider("generated image exceeds decoder limits or cannot be decoded".into())
    })?;
    Ok(GeneratedImage {
        bytes,
        mime_type: mime_type.into(),
        file_path: String::new(),
    })
}

fn strip_data_url_prefix(encoded: &str) -> &str {
    if let Some(rest) = encoded.strip_prefix("data:") {
        if let Some((_, payload)) = rest.split_once(";base64,") {
            return payload;
        }
    }
    encoded
}

fn extension_for_mime(mime_type: &str) -> &'static str {
    match mime_type.split(';').next().unwrap_or("").trim() {
        "image/jpeg" => ".jpg",
        "image/webp" => ".webp",
        "image/gif" => ".gif",
        _ => ".png",
    }
}

fn sanitize_reference_filename(path: &str, ext: &str, index: usize) -> String {
    let stem = extract_safe_basename(path)
        .map(|name| {
            let stem = match name.rfind('.') {
                Some(dot) if dot > 0 => &name[..dot],
                _ => name.as_str(),
            };
            stem.chars()
                .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
                .collect::<String>()
        })
        .map(|stem| stem.trim_matches('.').to_owned())
        .filter(|stem| !stem.is_empty());
    match stem {
        Some(stem) => format!("{stem}{ext}"),
        None => format!("reference-{}{ext}", index + 1),
    }
}

fn extract_safe_basename(raw: &str) -> Option<String> {
    let segment = raw
        .trim()
        .split(['/', '\\'])
        .rfind(|part| !part.is_empty())?;
    let cleaned = segment
        .chars()
        .filter(|ch| {
            !ch.is_control() && !matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect::<String>();
    let cleaned = cleaned.trim().trim_end_matches('.');
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return None;
    }
    Some(cleaned.to_owned())
}

fn apply_extension(filename: &str, ext: &str) -> String {
    match filename.rfind('.') {
        Some(dot) if dot > 0 => format!("{}{ext}", &filename[..dot]),
        _ => format!("{filename}{ext}"),
    }
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn is_absolute_path(path: &str) -> bool {
    path.starts_with('/') || path.starts_with('\\') || has_windows_drive_prefix(path)
}

fn trim_trailing_separators(path: &str) -> &str {
    if path == "/" || path == "\\" {
        return path;
    }
    if has_windows_drive_prefix(path)
        && path.len() == 3
        && matches!(path.as_bytes()[2], b'/' | b'\\')
    {
        return path;
    }
    path.trim_end_matches(['/', '\\'])
}

async fn resolve_connection(
    store: &Store,
    settings: &ImageGenerationSettings,
) -> Result<ImageConnection> {
    let connection = match settings.mode {
        ImageGenerationMode::Independent => {
            if settings.base_url.is_empty() {
                return Err(Error::Config(
                    "an independent image API address is required".into(),
                ));
            }
            let base = validate_url(&settings.base_url)?;
            let url = if settings.use_full_url {
                base
            } else {
                Url::parse(&append_standard_endpoint(
                    base.as_str(),
                    "/v1/images/generations",
                )?)
                .map_err(|_| Error::Config("invalid image API endpoint".into()))?
            };
            ImageConnection {
                url,
                api_key: settings.api_key.clone(),
                custom_headers: serde_json::json!({}),
            }
        }
        ImageGenerationMode::Existing => {
            if settings.connection_model_hash.is_empty() {
                return Err(Error::Config(
                    "select an existing image API connection".into(),
                ));
            }
            let model = store
                .model(&settings.connection_model_hash)
                .await?
                .ok_or_else(|| {
                    Error::Config(
                        "the selected image API connection no longer exists; select it again"
                            .into(),
                    )
                })?;
            if model.model_type != ModelType::OpenAi {
                return Err(Error::Config(
                    "the image API connection must be OpenAI-compatible".into(),
                ));
            }
            let mut url = validate_url(&model.base_url)?;
            if model.use_full_url {
                let path = url.path().trim_end_matches('/');
                let path = if path.ends_with("/images/generations") {
                    path.to_owned()
                } else if let Some(prefix) = path
                    .strip_suffix("/responses")
                    .or_else(|| path.strip_suffix("/chat/completions"))
                {
                    format!("{prefix}/images/generations")
                } else {
                    return Err(Error::Config("cannot derive an image endpoint from this complete chat URL; configure an independent complete image URL".into()));
                };
                url.set_path(&path);
            } else {
                url = Url::parse(&append_standard_endpoint(
                    url.as_str(),
                    "/v1/images/generations",
                )?)
                .map_err(|_| Error::Config("invalid image API endpoint".into()))?;
            }
            ImageConnection {
                url,
                api_key: model.api_key,
                custom_headers: if model.custom_headers_enabled {
                    model.custom_headers
                } else {
                    serde_json::json!({})
                },
            }
        }
    };
    connection.headers("")?;
    Ok(connection)
}

fn validate_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| Error::Config("invalid image API address".into()))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(Error::Config(
            "the image API address must be an HTTP(S) URL with a host".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(Error::Config(
            "the image API address cannot contain credentials or a fragment".into(),
        ));
    }
    if url.query_pairs().any(|(name, _)| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "api_key" | "api-key" | "key" | "token" | "access_token" | "authorization" | "password"
        )
    }) {
        return Err(Error::Config(
            "put image API credentials in the API key field, not the URL".into(),
        ));
    }
    Ok(url)
}

fn origin(value: &str) -> Result<Option<url::Origin>> {
    if value.is_empty() {
        Ok(None)
    } else {
        Ok(Some(validate_url(value)?.origin()))
    }
}

async fn image_client(store: &Store, timeout: Duration) -> Result<reqwest::Client> {
    Ok(crate::network::client_builder(store)
        .await?
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

async fn response_body(
    mut response: reqwest::Response,
    max_bytes: usize,
    label: &str,
    headers: &HeaderMap,
) -> Result<Vec<u8>> {
    let status = response.status();
    let limit = if status.is_success() {
        max_bytes
    } else {
        MAX_ERROR_BYTES
    };
    if status.is_success()
        && response
            .content_length()
            .is_some_and(|length| length > limit as u64)
    {
        return Err(Error::provider(format!(
            "{label} response exceeds the size limit"
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| Error::Http(error.without_url()))?
    {
        if body.len().saturating_add(chunk.len()) > limit {
            if status.is_success() {
                return Err(Error::provider(format!(
                    "{label} response exceeds the size limit"
                )));
            }
            body.extend_from_slice(&chunk[..limit.saturating_sub(body.len())]);
            break;
        }
        body.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let mut message = if status.as_u16() == 404 {
            "endpoint not found; check the image API URL in settings. No image was generated."
                .to_owned()
        } else if status.is_redirection() {
            "redirects are not followed; configure the final API URL".to_owned()
        } else {
            String::from_utf8_lossy(&body).into_owned()
        };
        let mut parsed = serde_json::from_str::<Value>(&message).ok();
        for (name, value) in headers {
            if is_sensitive_header(name.as_str()) {
                if let Ok(secret) = std::str::from_utf8(value.as_bytes()) {
                    for secret in [secret, secret.strip_prefix("Bearer ").unwrap_or(secret)] {
                        if !secret.is_empty() {
                            message = message.replace(secret, "[REDACTED]");
                            if let Some(value) = &mut parsed {
                                redact_error_value(value, secret);
                            }
                        }
                    }
                }
            }
        }
        if let Some(value) = parsed {
            message = serde_json::to_string(&value)?;
        }
        return Err(Error::Provider(crate::ProviderFailure::http(
            label,
            status.as_u16(),
            &message,
        )));
    }
    Ok(body)
}

fn redact_error_value(value: &mut Value, secret: &str) {
    match value {
        Value::String(text) => *text = text.replace(secret, "[REDACTED]"),
        Value::Array(values) => {
            for value in values {
                redact_error_value(value, secret);
            }
        }
        Value::Object(fields) => {
            for value in fields.values_mut() {
                redact_error_value(value, secret);
            }
        }
        _ => {}
    }
}

fn image_size(aspect_ratio: &str) -> Result<&'static str> {
    match aspect_ratio {
        "1:1" => Ok("1024x1024"),
        "4:3" | "16:9" => Ok("1536x1024"),
        "3:4" | "9:16" => Ok("1024x1536"),
        _ => Err(Error::Protocol(format!(
            "unsupported GenerateImage aspect_ratio: {aspect_ratio}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use axum::{
        body::Bytes,
        extract::State,
        http::{HeaderMap as AxumHeaderMap, StatusCode},
        routing::post,
        Router,
    };
    use tokio::{net::TcpListener, sync::Mutex};

    use super::*;

    fn sample_png_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([r, g, b, 255]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn sample_jpeg_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(2, 2, image::Rgb([r, g, b]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .unwrap();
        out
    }

    async fn temp_store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();
        (directory, store)
    }

    #[test]
    fn edits_and_models_url_derivation() {
        let generations = ImageConnection {
            url: Url::parse("http://127.0.0.1:8317/v1/images/generations").unwrap(),
            api_key: String::new(),
            custom_headers: serde_json::json!({}),
        };
        assert_eq!(
            generations.edits_url().unwrap().as_str(),
            "http://127.0.0.1:8317/v1/images/edits"
        );
        assert_eq!(
            generations.models_url().unwrap().as_str(),
            "http://127.0.0.1:8317/v1/models"
        );

        let edits = ImageConnection {
            url: Url::parse("http://127.0.0.1:8317/v1/images/edits").unwrap(),
            api_key: String::new(),
            custom_headers: serde_json::json!({}),
        };
        assert_eq!(
            edits.edits_url().unwrap().as_str(),
            "http://127.0.0.1:8317/v1/images/edits"
        );
        assert_eq!(
            edits.models_url().unwrap().as_str(),
            "http://127.0.0.1:8317/v1/models"
        );

        let custom = ImageConnection {
            url: Url::parse("http://127.0.0.1:8317/custom/image-endpoint").unwrap(),
            api_key: String::new(),
            custom_headers: serde_json::json!({}),
        };
        assert!(custom.edits_url().is_err());
        assert!(custom.models_url().is_err());
    }

    #[test]
    fn build_output_path_handles_windows_unix_extension_and_traversal() {
        assert_eq!(
            build_output_path(
                r"C:\Users\demo\.cursor\projects\app",
                Some("badge.png"),
                "image/png",
                12345,
            ),
            r"C:\Users\demo\.cursor\projects\app\assets\badge.png"
        );
        assert_eq!(
            build_output_path("/tmp/project/", Some("nested/logo.png"), "image/jpeg", 99),
            "/tmp/project/assets/logo.jpg"
        );
        assert_eq!(
            build_output_path("/tmp/project", Some(".."), "image/webp", 777),
            "/tmp/project/assets/generated-image-777.webp"
        );
        assert_eq!(
            build_output_path(r"C:\", None, "image/png", 888),
            r"C:\assets\generated-image-888.png"
        );
    }

    #[test]
    fn resolve_saved_path_handles_empty_absolute_and_relative_dedup() {
        let asked = r"C:\Users\demo\project\assets\badge.png";
        assert_eq!(resolve_saved_path(asked, ""), asked);
        assert_eq!(
            resolve_saved_path(asked, r"C:\Users\demo\project\assets\badge-2.png"),
            r"C:\Users\demo\project\assets\badge-2.png"
        );
        assert_eq!(
            resolve_saved_path(asked, "assets/badge-3.png"),
            r"C:\Users\demo\project\assets\badge-3.png"
        );
        assert_eq!(
            resolve_saved_path("/tmp/project/assets/logo.png", "logo-2.png"),
            "/tmp/project/assets/logo-2.png"
        );
    }

    #[test]
    fn validate_reference_image_accepts_png_and_jpeg_and_rejects_invalid() {
        let png = sample_png_bytes(10, 20, 30);
        let validated = validate_reference_image(png.clone(), r"C:\tmp\photo one.PNG", 0).unwrap();
        assert_eq!(validated.mime_type, "image/png");
        assert_eq!(validated.filename, "photoone.png");
        assert_eq!(validated.bytes, png);

        let jpeg = sample_jpeg_bytes(40, 50, 60);
        let validated = validate_reference_image(jpeg.clone(), "中文图.png", 1).unwrap();
        assert_eq!(validated.mime_type, "image/jpeg");
        assert_eq!(validated.filename, "reference-2.jpg");
        assert_eq!(validated.bytes, jpeg);

        assert!(validate_reference_image(Vec::new(), "empty.png", 0)
            .unwrap_err()
            .to_string()
            .contains("Not an image"));
        assert!(
            validate_reference_image(b"not-an-image".to_vec(), "bad.png", 0)
                .unwrap_err()
                .to_string()
                .contains("Not an image")
        );
    }

    #[test]
    fn multipart_edit_body_uses_image_for_single_and_image_array_for_multiple() {
        let png = sample_png_bytes(1, 2, 3);
        let jpeg = sample_jpeg_bytes(4, 5, 6);
        let single_ref = vec![ReferenceImage {
            filename: "one.png".into(),
            bytes: png.clone(),
            mime_type: "image/png".into(),
        }];
        let (ct_single, body_single) = build_multipart_edit_body(
            "draw a badge",
            "gpt-image-1",
            Some("1024x1024"),
            &single_ref,
            true,
        );
        assert!(ct_single.starts_with("multipart/form-data; boundary="));
        let single_text = String::from_utf8_lossy(&body_single);
        assert!(single_text.contains("name=\"prompt\"\r\n\r\ndraw a badge\r\n"));
        assert!(single_text.contains("name=\"model\"\r\n\r\ngpt-image-1\r\n"));
        assert!(single_text.contains("name=\"size\"\r\n\r\n1024x1024\r\n"));
        assert!(single_text.contains("name=\"response_format\"\r\n\r\nb64_json\r\n"));
        assert!(single_text.contains("name=\"image\"; filename=\"one.png\""));
        assert!(!single_text.contains("name=\"image[]\""));
        assert!(body_single.windows(png.len()).any(|window| window == png));

        let multi_ref = vec![
            ReferenceImage {
                filename: "one.png".into(),
                bytes: png.clone(),
                mime_type: "image/png".into(),
            },
            ReferenceImage {
                filename: "two.jpg".into(),
                bytes: jpeg.clone(),
                mime_type: "image/jpeg".into(),
            },
        ];
        let (_, body_multi) =
            build_multipart_edit_body("merge both", "gpt-image-1", None, &multi_ref, false);
        let multi_text = String::from_utf8_lossy(&body_multi);
        assert!(!multi_text.contains("name=\"response_format\""));
        assert!(multi_text.contains("name=\"image[]\"; filename=\"one.png\""));
        assert!(multi_text.contains("name=\"image[]\"; filename=\"two.jpg\""));
        assert!(body_multi.windows(png.len()).any(|window| window == png));
        assert!(body_multi.windows(jpeg.len()).any(|window| window == jpeg));
    }

    #[test]
    fn decode_generated_image_accepts_plain_and_data_url_b64() {
        let png = sample_png_bytes(12, 34, 56);
        let encoded = STANDARD.encode(&png);
        let plain = serde_json::json!({"data": [{"b64_json": encoded}]}).to_string();
        let decoded_plain = decode_generated_image(plain.as_bytes()).unwrap();
        assert_eq!(decoded_plain.bytes, png);
        assert_eq!(decoded_plain.mime_type, "image/png");

        let data_url =
            serde_json::json!({"data": [{"b64_json": format!("data:image/png;base64,{encoded}")}]})
                .to_string();
        let decoded_url = decode_generated_image(data_url.as_bytes()).unwrap();
        assert_eq!(decoded_url.bytes, png);
        assert_eq!(decoded_url.mime_type, "image/png");
    }

    #[tokio::test]
    async fn generate_without_reference_images_calls_generations_and_retries_without_response_format(
    ) {
        let (_dir, store) = temp_store().await;
        let expected_png = sample_png_bytes(20, 40, 200);
        let encoded_png = STANDARD.encode(&expected_png);
        let calls = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));

        let app = Router::new().route(
            "/v1/images/generations",
            post({
                let calls = calls.clone();
                let captured = captured.clone();
                let encoded_png = encoded_png.clone();
                move |body: Bytes| {
                    let calls = calls.clone();
                    let captured = captured.clone();
                    let encoded_png = encoded_png.clone();
                    async move {
                        let payload: Value = serde_json::from_slice(&body).unwrap();
                        captured.lock().await.push(payload);
                        let attempt = calls.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            (
                                StatusCode::BAD_REQUEST,
                                serde_json::json!({
                                    "error": {
                                        "message": "Unknown parameter: 'response_format'",
                                        "param": "response_format"
                                    }
                                })
                                .to_string(),
                            )
                        } else {
                            (
                                StatusCode::OK,
                                serde_json::json!({
                                    "data": [{"b64_json": encoded_png}]
                                })
                                .to_string(),
                            )
                        }
                    }
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        store
            .set_image_generation_settings(ImageGenerationSettings {
                enabled: true,
                mode: ImageGenerationMode::Independent,
                connection_model_hash: String::new(),
                base_url: format!("http://{addr}"),
                use_full_url: false,
                image_model: "gpt-image-test".into(),
                api_key: "secret-key".into(),
            })
            .await
            .unwrap();

        let generated = generate(&store, "conv-1", "blue badge", Some("1:1"), &[])
            .await
            .unwrap();
        assert_eq!(generated.bytes, expected_png);
        assert_eq!(generated.mime_type, "image/png");
        let requests = captured.lock().await;
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["response_format"], "b64_json");
        assert!(requests[1].get("response_format").is_none());
        assert_eq!(requests[1]["prompt"], "blue badge");
        assert_eq!(requests[1]["model"], "gpt-image-test");
        assert_eq!(requests[1]["size"], "1024x1024");
        server.abort();
    }

    #[tokio::test]
    async fn generate_with_reference_images_calls_edits_multipart_and_retries_without_response_format(
    ) {
        let (_dir, store) = temp_store().await;
        let expected_png = sample_png_bytes(90, 180, 250);
        let encoded_png = STANDARD.encode(&expected_png);
        let ref1 = validate_reference_image(sample_png_bytes(1, 1, 1), "ref1.png", 0).unwrap();
        let ref2 = validate_reference_image(sample_jpeg_bytes(2, 2, 2), "ref2.jpg", 1).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(Mutex::new(Vec::<(String, Vec<u8>)>::new()));

        let app = Router::new().route(
            "/v1/images/edits",
            post({
                let calls = calls.clone();
                let captured = captured.clone();
                let encoded_png = encoded_png.clone();
                move |State(()): State<()>, headers: AxumHeaderMap, body: Bytes| {
                    let calls = calls.clone();
                    let captured = captured.clone();
                    let encoded_png = encoded_png.clone();
                    async move {
                        let ct = headers
                            .get(CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_owned();
                        captured.lock().await.push((ct, body.to_vec()));
                        let attempt = calls.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            (
                                StatusCode::BAD_REQUEST,
                                serde_json::json!({
                                    "error": {
                                        "message": "response_format is not supported for edits",
                                        "param": "response_format"
                                    }
                                })
                                .to_string(),
                            )
                        } else {
                            (
                                StatusCode::OK,
                                serde_json::json!({
                                    "data": [{"b64_json": encoded_png}]
                                })
                                .to_string(),
                            )
                        }
                    }
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        store
            .set_image_generation_settings(ImageGenerationSettings {
                enabled: true,
                mode: ImageGenerationMode::Independent,
                connection_model_hash: String::new(),
                base_url: format!("http://{addr}"),
                use_full_url: false,
                image_model: "gpt-image-edit".into(),
                api_key: "secret-key".into(),
            })
            .await
            .unwrap();

        let generated = generate(
            &store,
            "conv-2",
            "combine icons",
            Some("16:9"),
            &[ref1.clone(), ref2.clone()],
        )
        .await
        .unwrap();
        assert_eq!(generated.bytes, expected_png);
        assert_eq!(generated.mime_type, "image/png");
        let requests = captured.lock().await;
        assert_eq!(requests.len(), 2);
        assert!(requests[0].0.starts_with("multipart/form-data; boundary="));
        assert!(String::from_utf8_lossy(&requests[0].1).contains("name=\"response_format\""));
        let second_text = String::from_utf8_lossy(&requests[1].1);
        assert!(!second_text.contains("name=\"response_format\""));
        assert!(second_text.contains("name=\"prompt\"\r\n\r\ncombine icons\r\n"));
        assert!(second_text.contains("name=\"size\"\r\n\r\n1536x1024\r\n"));
        assert!(second_text.contains("name=\"image[]\"; filename=\"ref1.png\""));
        assert!(second_text.contains("name=\"image[]\"; filename=\"ref2.jpg\""));
        assert!(requests[1]
            .1
            .windows(ref1.bytes.len())
            .any(|window| window == ref1.bytes));
        assert!(requests[1]
            .1
            .windows(ref2.bytes.len())
            .any(|window| window == ref2.bytes));
        server.abort();
    }
}
