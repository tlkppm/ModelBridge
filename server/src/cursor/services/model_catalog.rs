//! Publishes the configured model catalog to Cursor.
use axum::{
    body::{Body, Bytes},
    extract::{Extension, State},
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use bytes::{BufMut, BytesMut};
use prost::{
    encoding::{
        decode_key, decode_varint, encode_key, encode_varint, skip_field, DecodeContext, WireType,
    },
    Message,
};

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    cursor::{protocol::proto::agent::v1 as agent, transport::TransportRegistry},
    model::{format_token_count, parse_token_count, ModelConfig},
    plugin::PluginModelDescriptor,
    Error, Result,
};

#[derive(Clone, PartialEq, Message)]
struct AvailableModelsAddition {
    #[prost(string, repeated, tag = "1")]
    model_names: Vec<String>,
    #[prost(message, repeated, tag = "2")]
    models: Vec<AvailableModel>,
}

#[derive(Clone, PartialEq, Message)]
struct AvailableModel {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(bool, tag = "2")]
    default_on: bool,
    #[prost(bool, optional, tag = "5")]
    supports_agent: Option<bool>,
    #[prost(int32, optional, tag = "6")]
    degradation_status: Option<i32>,
    #[prost(message, optional, tag = "8")]
    tooltip_data: Option<TooltipData>,
    #[prost(bool, optional, tag = "9")]
    supports_thinking: Option<bool>,
    #[prost(bool, optional, tag = "10")]
    supports_images: Option<bool>,
    #[prost(bool, optional, tag = "14")]
    supports_max_mode: Option<bool>,
    #[prost(string, optional, tag = "17")]
    client_display_name: Option<String>,
    #[prost(string, optional, tag = "18")]
    server_model_name: Option<String>,
    #[prost(bool, optional, tag = "19")]
    supports_non_max_mode: Option<bool>,
    #[prost(message, optional, tag = "20")]
    tooltip_data_for_max_mode: Option<TooltipData>,
    #[prost(bool, optional, tag = "21")]
    is_recommended_for_background_composer: Option<bool>,
    #[prost(bool, optional, tag = "22")]
    supports_plan_mode: Option<bool>,
    #[prost(string, optional, tag = "24")]
    inputbox_short_model_name: Option<String>,
    #[prost(bool, optional, tag = "25")]
    supports_sandboxing: Option<bool>,
    #[prost(bool, optional, tag = "26")]
    supports_cmd_k: Option<bool>,
    #[prost(message, repeated, tag = "29")]
    parameter_definitions: Vec<ModelParameterDefinition>,
    #[prost(message, repeated, tag = "30")]
    variants: Vec<ModelVariant>,
    #[prost(string, repeated, tag = "36")]
    legacy_slugs: Vec<String>,
    #[prost(string, repeated, tag = "37")]
    id_aliases: Vec<String>,
    #[prost(int32, optional, tag = "38")]
    named_model_section_index: Option<i32>,
    #[prost(string, optional, tag = "41")]
    vendor_name: Option<String>,
    #[prost(message, optional, tag = "42")]
    vendor: Option<AvailableModelVendor>,
    #[prost(message, repeated, tag = "48")]
    model_picker_badges: Vec<ModelPickerBadge>,
}

#[derive(Clone, PartialEq, Message)]
struct TooltipData {
    #[prost(string, optional, tag = "7")]
    markdown_content: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelParameterDefinition {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    name: String,
    #[prost(string, optional, tag = "3")]
    markdown_tooltip: Option<String>,
    #[prost(message, optional, tag = "4")]
    parameter_type: Option<ModelParameterType>,
    #[prost(bool, optional, tag = "5")]
    is_cycleable_by_hotkey: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelParameterType {
    #[prost(message, optional, tag = "1")]
    boolean_parameter: Option<BooleanParameter>,
    #[prost(message, optional, tag = "2")]
    enum_parameter: Option<EnumParameter>,
}

#[derive(Clone, PartialEq, Message)]
struct BooleanParameter {
    #[prost(message, repeated, tag = "1")]
    values: Vec<BooleanParameterValue>,
}

#[derive(Clone, PartialEq, Message)]
struct BooleanParameterValue {
    #[prost(string, tag = "1")]
    value: String,
    #[prost(string, optional, tag = "2")]
    display_name: Option<String>,
    #[prost(bool, optional, tag = "3")]
    increases_model_cost: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct EnumParameter {
    #[prost(message, repeated, tag = "1")]
    values: Vec<EnumParameterValue>,
}

#[derive(Clone, PartialEq, Message)]
struct EnumParameterValue {
    #[prost(string, tag = "1")]
    value: String,
    #[prost(string, optional, tag = "2")]
    display_name: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelVariant {
    #[prost(message, repeated, tag = "1")]
    parameter_values: Vec<ModelParameterValue>,
    #[prost(string, tag = "2")]
    display_name: String,
    #[prost(bool, tag = "3")]
    is_max_mode: bool,
    #[prost(bool, optional, tag = "4")]
    is_default_max_config: Option<bool>,
    #[prost(bool, optional, tag = "5")]
    is_default_non_max_config: Option<bool>,
    #[prost(message, optional, tag = "6")]
    tooltip_data: Option<TooltipData>,
    #[prost(string, optional, tag = "8")]
    display_name_outside_picker: Option<String>,
    #[prost(string, optional, tag = "9")]
    variant_string_representation: Option<String>,
    #[prost(string, optional, tag = "11")]
    legacy_slug: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelParameterValue {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    value: String,
}

#[derive(Clone, PartialEq, Message)]
struct ModelPickerBadge {
    #[prost(string, tag = "1")]
    label: String,
    #[prost(int32, tag = "2")]
    variant: i32,
    #[prost(bool, tag = "3")]
    dismiss_on_selection: bool,
}

#[derive(Clone, PartialEq, Message)]
struct AvailableModelVendor {
    #[prost(int32, tag = "1")]
    id: i32,
    #[prost(string, tag = "2")]
    display_name: String,
}

#[derive(Clone, PartialEq, Message)]
struct UsableModelsAddition {
    #[prost(message, repeated, tag = "1")]
    models: Vec<agent::ModelDetails>,
}

#[derive(Clone, PartialEq, Message)]
struct DefaultModelResponse {
    #[prost(string, tag = "1")]
    model: String,
    #[prost(string, tag = "2")]
    thinking_model: String,
    #[prost(bool, tag = "3")]
    max_mode: bool,
    #[prost(string, tag = "4")]
    next_default_set_date: String,
}

#[derive(Clone, PartialEq, Message)]
struct DefaultModelNudgeDataResponse {
    #[prost(string, tag = "1")]
    nudge_date: String,
    #[prost(bool, tag = "2")]
    should_default_switch_on_new_chat: bool,
    #[prost(string, repeated, tag = "3")]
    models_with_no_default_switch: Vec<String>,
    #[prost(string, tag = "4")]
    conversion_model_override: String,
}

const CLI_LOCAL_MODEL_API_KEY: &str = "cursor-byok-local";

const CONTEXTS: [(&str, &str); 5] = [
    ("200k", "200K"),
    ("356k", "356K"),
    ("500k", "500K"),
    ("800k", "800K"),
    ("1m", "1M"),
];
const EFFORTS: [(&str, &str); 5] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
    ("max", "Max"),
];
const DEFAULT_CONTEXT: &str = "200k";

fn context_options(context_window_tokens: Option<u64>) -> Vec<(String, String)> {
    let mut contexts = CONTEXTS
        .into_iter()
        .map(|(value, display_name)| (value.to_owned(), display_name.to_owned()))
        .collect::<Vec<_>>();
    if let Some(tokens) = context_window_tokens {
        let value = tokens.to_string();
        let duplicate = contexts
            .iter()
            .any(|(existing, _)| parse_token_count(existing) == Some(tokens));
        if !duplicate {
            contexts.push((value, format!("{} (Custom)", format_token_count(tokens))));
        }
    }
    contexts
}

pub async fn available_models(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let models = registry.store().models().await?;
    let plugin_models = match registry.plugins() {
        Some(plugins) => plugins.configured_models().await,
        None => Vec::new(),
    };
    tracing::info!(
        model_count = models.len(),
        plugin_model_count = plugin_models.len(),
        "appending BYOK models to Cursor AvailableModels"
    );
    let upstream = proxy::forward_buffered(&proxy, request).await;
    let mut local = AvailableModelsAddition::default();
    let entries = models
        .iter()
        .map(|model| (model.model_id.as_str(), available_model(model)))
        .chain(
            plugin_models
                .iter()
                .map(|model| (model.model_id.as_str(), available_plugin_model(model))),
        );
    let native = match &upstream {
        Ok(response) if response.status.is_success() => {
            let (_, payload) = unary_payload(&response.body)?;
            match AvailableModelsAddition::decode(payload) {
                Ok(catalog) => catalog.models,
                Err(error) => {
                    tracing::debug!(%error, "could not read native model picker metadata");
                    Vec::new()
                }
            }
        }
        _ => Vec::new(),
    };
    for (model_id, mut model) in entries {
        apply_native_picker(&mut model, model_id, &native);
        local.model_names.push(model.name.clone());
        local.models.push(model);
    }
    let local = local.encode_to_vec();
    match upstream {
        Ok(upstream) => merge_available_models_response(upstream, local),
        Err(error) => {
            tracing::debug!(%error, "Cursor AvailableModels upstream unavailable; using local catalog");
            Ok(local_response(local))
        }
    }
}

pub async fn usable_models(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let models = registry.store().models().await?;
    let plugin_models = match registry.plugins() {
        Some(plugins) => plugins.configured_models().await,
        None => Vec::new(),
    };
    tracing::info!(
        model_count = models.len(),
        plugin_model_count = plugin_models.len(),
        "appending BYOK models to Cursor GetUsableModels"
    );
    let local = UsableModelsAddition {
        models: models
            .iter()
            .map(usable_model)
            .chain(plugin_models.iter().map(usable_plugin_model))
            .collect(),
    }
    .encode_to_vec();
    match proxy::forward_buffered(&proxy, request).await {
        Ok(upstream) => merge_response(upstream, local),
        Err(error) => {
            tracing::debug!(%error, "Cursor GetUsableModels upstream unavailable; using local catalog");
            Ok(local_response(local))
        }
    }
}

pub async fn default_model_for_cli(
    State(registry): State<TransportRegistry>,
) -> Result<Response<Body>> {
    let models = registry.store().models().await?;
    let plugin_models = configured_plugin_models(&registry).await;
    Ok(local_response(
        agent::GetDefaultModelForCliResponse {
            model: default_model_details(&models, &plugin_models),
        }
        .encode_to_vec(),
    ))
}

pub async fn default_model(State(registry): State<TransportRegistry>) -> Result<Response<Body>> {
    let models = registry.store().models().await?;
    let plugin_models = configured_plugin_models(&registry).await;
    Ok(local_response(
        default_model_response(&models, &plugin_models).encode_to_vec(),
    ))
}

pub async fn default_model_nudge(
    State(registry): State<TransportRegistry>,
) -> Result<Response<Body>> {
    let models = registry.store().models().await?;
    let plugin_models = configured_plugin_models(&registry).await;
    Ok(local_response(
        default_model_nudge_response(&models, &plugin_models).encode_to_vec(),
    ))
}

async fn configured_plugin_models(registry: &TransportRegistry) -> Vec<PluginModelDescriptor> {
    match registry.plugins() {
        Some(plugins) => plugins.configured_models().await,
        None => Vec::new(),
    }
}

fn default_model_details(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> Option<agent::ModelDetails> {
    models
        .first()
        .map(usable_model)
        .or_else(|| plugin_models.first().map(usable_plugin_model))
}

fn default_model_id<'a>(
    models: &'a [ModelConfig],
    plugin_models: &'a [PluginModelDescriptor],
) -> &'a str {
    models
        .first()
        .map(|model| model.model_hash.as_str())
        .or_else(|| plugin_models.first().map(|model| model.id.as_str()))
        .unwrap_or_default()
}

fn default_model_response(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> DefaultModelResponse {
    let model = default_model_id(models, plugin_models).to_owned();
    DefaultModelResponse {
        thinking_model: model.clone(),
        model,
        max_mode: false,
        next_default_set_date: String::new(),
    }
}

fn default_model_nudge_response(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> DefaultModelNudgeDataResponse {
    DefaultModelNudgeDataResponse {
        nudge_date: "0".into(),
        should_default_switch_on_new_chat: false,
        models_with_no_default_switch: models
            .iter()
            .map(|model| model.model_hash.clone())
            .chain(plugin_models.iter().map(|model| model.id.clone()))
            .collect(),
        conversion_model_override: String::new(),
    }
}

fn merge_available_models_response(
    upstream: proxy::BufferedResponse,
    extra: Vec<u8>,
) -> Result<Response<Body>> {
    if !upstream.status.is_success() {
        tracing::debug!(status = %upstream.status, "Cursor model catalog upstream rejected request; using local catalog");
        return Ok(local_response(extra));
    }
    let (framed, payload) = unary_payload(&upstream.body)?;
    let sanitized = match disable_upstream_default_on(payload) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(%error, "could not strip default_on from upstream AvailableModels; preserving raw payload");
            payload.to_vec()
        }
    };
    let body = combine_payload(framed, &sanitized, &extra);
    Ok(upstream.with_body(body))
}

fn merge_response(upstream: proxy::BufferedResponse, extra: Vec<u8>) -> Result<Response<Body>> {
    if !upstream.status.is_success() {
        tracing::debug!(status = %upstream.status, "Cursor model catalog upstream rejected request; using local catalog");
        return Ok(local_response(extra));
    }
    let (framed, payload) = unary_payload(&upstream.body)?;
    let body = combine_payload(framed, payload, &extra);
    Ok(upstream.with_body(body))
}

fn combine_payload(framed: bool, payload: &[u8], extra: &[u8]) -> Bytes {
    if framed {
        let mut merged = BytesMut::with_capacity(5 + payload.len() + extra.len());
        merged.put_u8(0);
        merged.put_u32((payload.len() + extra.len()) as u32);
        merged.extend_from_slice(payload);
        merged.extend_from_slice(extra);
        merged.freeze()
    } else {
        let mut merged = BytesMut::with_capacity(payload.len() + extra.len());
        merged.extend_from_slice(payload);
        merged.extend_from_slice(extra);
        merged.freeze()
    }
}

fn disable_upstream_default_on(payload: &[u8]) -> Result<Vec<u8>> {
    let mut cursor = payload;
    let mut out = Vec::with_capacity(payload.len());
    while !cursor.is_empty() {
        let field_start = cursor;
        let (tag, wire_type) = decode_key(&mut cursor)?;
        if tag == 2 && wire_type == WireType::LengthDelimited {
            let len = usize::try_from(decode_varint(&mut cursor)?)
                .map_err(|_| Error::Protocol("AvailableModel length overflow".into()))?;
            if len > cursor.len() {
                return Err(Error::Protocol("truncated AvailableModel entry".into()));
            }
            let (entry_bytes, rest) = cursor.split_at(len);
            cursor = rest;
            let rewritten = strip_default_on_field(entry_bytes)?;
            encode_key(2, WireType::LengthDelimited, &mut out);
            encode_varint(rewritten.len() as u64, &mut out);
            out.extend_from_slice(&rewritten);
        } else {
            skip_field(wire_type, tag, &mut cursor, DecodeContext::default())?;
            let consumed = field_start.len() - cursor.len();
            out.extend_from_slice(&field_start[..consumed]);
        }
    }
    Ok(out)
}

fn strip_default_on_field(entry: &[u8]) -> Result<Vec<u8>> {
    let mut cursor = entry;
    let mut out = Vec::with_capacity(entry.len());
    while !cursor.is_empty() {
        let field_start = cursor;
        let (tag, wire_type) = decode_key(&mut cursor)?;
        skip_field(wire_type, tag, &mut cursor, DecodeContext::default())?;
        if tag == 2 && wire_type == WireType::Varint {
            continue;
        }
        let consumed = field_start.len() - cursor.len();
        out.extend_from_slice(&field_start[..consumed]);
    }
    Ok(out)
}

fn local_response(body: Vec<u8>) -> Response<Body> {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    response
}

fn unary_payload(body: &Bytes) -> Result<(bool, &[u8])> {
    if body.len() < 5 {
        return Ok((false, body));
    }
    let flags = body[0];
    let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
    if length != body.len() - 5 {
        return Ok((false, body));
    }
    if flags != 0 {
        return Err(Error::Protocol(format!(
            "cannot merge compressed or terminal model catalog frame: flags={flags}"
        )));
    }
    Ok((true, &body[5..]))
}

fn picker_key(value: &str) -> String {
    value
        .split([' ', '_', '-', '.'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
}

fn native_picker<'a>(
    models: &'a [AvailableModel],
    model_id: &str,
    display_name: &str,
) -> Option<&'a AvailableModel> {
    let model_id = model_id.trim();
    let id = model_id.rsplit('/').next()?;
    let id_key = picker_key(id);
    let label_key = picker_key(display_name);
    let mut best = None;
    let mut best_score = 0;
    for model in models.iter().filter(|model| !model.variants.is_empty()) {
        let mut ids = std::iter::once(model.name.as_str())
            .chain(model.server_model_name.as_deref())
            .chain(model.id_aliases.iter().map(String::as_str));
        let mut labels = ids.clone().chain(model.client_display_name.as_deref());
        let score = if !model_id.is_empty() && model.name.eq_ignore_ascii_case(model_id) {
            5
        } else if !model_id.is_empty()
            && ids.clone().any(|name| name.eq_ignore_ascii_case(model_id))
        {
            4
        } else if !id.is_empty() && ids.any(|name| name.eq_ignore_ascii_case(id)) {
            3
        } else if !id_key.is_empty() && labels.clone().any(|name| picker_key(name) == id_key) {
            2
        } else if !label_key.is_empty() && labels.any(|name| picker_key(name) == label_key) {
            1
        } else {
            continue;
        };
        if score > best_score {
            best = Some(model);
            best_score = score;
        } else if score == best_score {
            best = None;
        }
    }
    best
}

fn picker_selection(parameters: &[ModelParameterValue]) -> Option<(u64, &str, bool)> {
    let mut context = None;
    let mut effort = None;
    let mut fast = None;
    for parameter in parameters {
        let value = parameter.value.trim();
        match parameter.id.as_str() {
            "context" if context.is_none() => context = Some(parse_token_count(value)?),
            "effort" | "reasoning" if effort.is_none() => effort = Some(value),
            "fast" if fast.is_none() => fast = Some(value.parse::<bool>().ok()?),
            _ => return None,
        }
    }
    Some((context?, effort?, fast.unwrap_or(false)))
}

fn native_context_variants(
    local: &AvailableModel,
    native: &AvailableModel,
    label: impl Fn(&str) -> Option<String>,
) -> Option<Vec<ModelVariant>> {
    let contexts = &native
        .parameter_definitions
        .iter()
        .find(|param| param.id == "context")?
        .parameter_type
        .as_ref()?
        .enum_parameter
        .as_ref()?
        .values;
    if contexts.is_empty()
        || contexts
            .iter()
            .any(|option| parse_token_count(&option.value).unwrap_or(0) == 0)
    {
        return None;
    }
    let mut variants = Vec::with_capacity(native.variants.len());
    for source in &native.variants {
        let context = source
            .parameter_values
            .iter()
            .find(|value| value.id == "context")?;
        if !contexts.iter().any(|option| option.value == context.value)
            || source.display_name.trim().is_empty()
        {
            return None;
        }
        let mut fields = Vec::new();
        let mut slug = local.name.clone();
        for param in &source.parameter_values {
            if !native
                .parameter_definitions
                .iter()
                .any(|def| def.id == param.id)
                || param.id.is_empty()
                || param.value.is_empty()
                || param.id.contains([',', '=', '[', ']'])
                || param.value.contains([',', '=', '[', ']'])
            {
                return None;
            }
            fields.push(format!("{}={}", param.id, param.value));
            if param.value != "false" {
                slug.push('-');
                slug.push_str(if param.value == "true" {
                    &param.id
                } else {
                    &param.value
                });
            }
        }
        let mut variant = source.clone();
        variant.display_name = label(&source.display_name)?;
        variant.display_name_outside_picker = source
            .display_name_outside_picker
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .and_then(&label);
        variant.variant_string_representation =
            Some(format!("{}[{}]", local.name, fields.join(",")));
        variant.legacy_slug = Some(slug);
        if let Some(selection) = picker_selection(&source.parameter_values) {
            if let Some(item) = local
                .variants
                .iter()
                .find(|item| picker_selection(&item.parameter_values) == Some(selection))
            {
                variant.tooltip_data.clone_from(&item.tooltip_data);
            }
        }
        variants.push(variant);
    }
    contexts
        .iter()
        .all(|option| {
            variants.iter().any(|variant| {
                variant
                    .parameter_values
                    .iter()
                    .any(|param| param.id == "context" && param.value == option.value)
            })
        })
        .then_some(variants)
}

fn apply_native_picker(local: &mut AvailableModel, model_id: &str, catalog: &[AvailableModel]) {
    let local_name = local.client_display_name.as_deref().unwrap_or_default();
    let Some(native) = native_picker(catalog, model_id, local_name) else {
        return;
    };
    let title = native
        .client_display_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&native.name);
    let short = native
        .inputbox_short_model_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(title);
    let local_key = picker_key(local_name);
    let custom_name = ![title, short, &native.name, model_id]
        .iter()
        .any(|name| picker_key(name) == local_key);
    let label = |text: &str| {
        if !custom_name {
            return Some(text.to_owned());
        }
        [title, short]
            .into_iter()
            .filter(|base| !base.is_empty())
            .find_map(|base| {
                let suffix = text.strip_prefix(base)?;
                (suffix.is_empty() || suffix.starts_with([' ', '<']))
                    .then(|| format!("{local_name}{suffix}"))
            })
    };
    if let Some(variants) = native_context_variants(local, native, label) {
        local.legacy_slugs = variants
            .iter()
            .filter_map(|item| item.legacy_slug.clone())
            .collect();
        local.variants = variants;
        local
            .parameter_definitions
            .clone_from(&native.parameter_definitions);
        if !custom_name {
            local.client_display_name = Some(title.to_owned());
            local.inputbox_short_model_name = Some(short.to_owned());
        }
        return;
    }
    let mut choices = std::collections::HashMap::new();
    for variant in &native.variants {
        let Some(key) = picker_selection(&variant.parameter_values) else {
            continue;
        };
        if !variant.display_name.trim().is_empty() {
            choices
                .entry((key, variant.is_max_mode))
                .and_modify(|item| *item = None)
                .or_insert(Some(variant));
        }
    }
    let mut matched = false;
    for variant in &mut local.variants {
        let Some(key) = picker_selection(&variant.parameter_values) else {
            continue;
        };
        let Some(Some(source)) = choices
            .get(&(key, variant.is_max_mode))
            .or_else(|| choices.get(&(key, !variant.is_max_mode)))
        else {
            continue;
        };
        let Some(menu) = label(&source.display_name) else {
            continue;
        };
        variant.display_name = menu;
        variant.display_name_outside_picker = source
            .display_name_outside_picker
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(label);
        matched = true;
    }
    if !matched {
        return;
    }
    if !custom_name {
        local.client_display_name = Some(title.to_owned());
        local.inputbox_short_model_name = Some(short.to_owned());
    }
    for param in &mut local.parameter_definitions {
        if let Some(source) = native.parameter_definitions.iter().find(|source| {
            (source.id == param.id || (param.id == "reasoning" && source.id == "effort"))
                && !source.name.trim().is_empty()
        }) {
            param.name.clone_from(&source.name);
        }
    }
}

fn available_model(model: &ModelConfig) -> AvailableModel {
    let contexts = context_options(model.context_window_tokens);
    let default_context = model
        .context_window_tokens
        .map(format_token_count)
        .unwrap_or_else(|| "200k".into());
    let default_effort = model
        .reasoning_effort
        .as_deref()
        .or(model.anthropic_thinking_effort.as_deref())
        .filter(|effort| !effort.trim().is_empty());
    let tooltip = format_model_tooltip(
        &model.display_name,
        &model.tooltip_data,
        &model.model_id,
        &default_context,
        default_effort,
        false,
        model.group_name.as_deref(),
    );
    let variants = model_variants(
        &model.model_hash,
        &model.display_name,
        &model.tooltip_data,
        &model.model_id,
        model.group_name.as_deref(),
        &contexts,
        true,
    );
    let legacy_slugs = variants
        .iter()
        .filter_map(|variant| variant.legacy_slug.clone())
        .collect();
    AvailableModel {
        name: model.model_hash.clone(),
        default_on: true,
        supports_agent: Some(true),
        degradation_status: Some(0),
        tooltip_data: Some(tooltip.clone()),
        supports_thinking: Some(true),
        supports_images: Some(true),
        supports_max_mode: Some(true),
        client_display_name: Some(model.display_name.clone()),
        server_model_name: Some(model.model_hash.clone()),
        supports_non_max_mode: Some(true),
        tooltip_data_for_max_mode: Some(tooltip),
        is_recommended_for_background_composer: Some(false),
        supports_plan_mode: Some(true),
        inputbox_short_model_name: Some(model.display_name.clone()),
        supports_sandboxing: Some(true),
        supports_cmd_k: Some(false),
        parameter_definitions: model_parameters(&contexts, true),
        variants,
        legacy_slugs,
        id_aliases: Vec::new(),
        named_model_section_index: Some(1),
        vendor_name: Some("cursor".into()),
        vendor: Some(AvailableModelVendor {
            id: 6,
            display_name: "Grok Build".into(),
        }),
        model_picker_badges: vec![ModelPickerBadge {
            label: model
                .group_name
                .clone()
                .unwrap_or_else(|| provider_host(&model.base_url)),
            variant: 1,
            dismiss_on_selection: false,
        }],
    }
}

/// 徽章回退标签:base_url 的主机名。入库时已校验为带主机的 HTTP(S) URL,
/// 解析失败仅是理论分支,此时原样返回 base_url。
fn provider_host(base_url: &str) -> String {
    reqwest::Url::parse(base_url.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))
        .unwrap_or_else(|| base_url.trim().into())
}

fn model_parameters(
    contexts: &[(String, String)],
    thinking: bool,
) -> Vec<ModelParameterDefinition> {
    let mut parameters = vec![ModelParameterDefinition {
        id: "context".into(),
        name: "Context".into(),
        markdown_tooltip: Some("Context size used to trigger conversation compaction.".into()),
        parameter_type: Some(ModelParameterType {
            boolean_parameter: None,
            enum_parameter: Some(EnumParameter {
                values: contexts
                    .iter()
                    .map(|(value, display_name)| EnumParameterValue {
                        value: value.clone(),
                        display_name: Some(display_name.clone()),
                    })
                    .collect(),
            }),
        }),
        is_cycleable_by_hotkey: Some(false),
    }];
    if thinking {
        parameters.push(ModelParameterDefinition {
            id: "reasoning".into(),
            name: "Effort".into(),
            markdown_tooltip: Some("Effort the model uses to generate its response.".into()),
            parameter_type: Some(ModelParameterType {
                boolean_parameter: None,
                enum_parameter: Some(EnumParameter {
                    values: EFFORTS
                        .into_iter()
                        .map(|(value, display_name)| EnumParameterValue {
                            value: value.into(),
                            display_name: Some(display_name.into()),
                        })
                        .collect(),
                }),
            }),
            is_cycleable_by_hotkey: Some(true),
        });
    }
    parameters.push(ModelParameterDefinition {
        id: "fast".into(),
        name: "Fast".into(),
        markdown_tooltip: Some("Significantly faster but consumes more usage".into()),
        parameter_type: Some(ModelParameterType {
            boolean_parameter: Some(BooleanParameter {
                values: vec![
                    BooleanParameterValue {
                        value: "false".into(),
                        display_name: None,
                        increases_model_cost: None,
                    },
                    BooleanParameterValue {
                        value: "true".into(),
                        display_name: Some("Fast".into()),
                        increases_model_cost: Some(true),
                    },
                ],
            }),
            enum_parameter: None,
        }),
        is_cycleable_by_hotkey: Some(false),
    });
    parameters
}

fn model_variants(
    name: &str,
    display_name: &str,
    user_notes: &str,
    model_id: &str,
    group_name: Option<&str>,
    contexts: &[(String, String)],
    thinking: bool,
) -> Vec<ModelVariant> {
    // 非思考模型没有 Effort 轴,变体网格只剩 Context × Fast。
    let efforts: &[Option<(&str, &str)>] = if thinking {
        &[
            Some(EFFORTS[0]),
            Some(EFFORTS[1]),
            Some(EFFORTS[2]),
            Some(EFFORTS[3]),
            Some(EFFORTS[4]),
        ]
    } else {
        &[None]
    };
    let mut variants = Vec::with_capacity(contexts.len() * efforts.len() * 2);
    for (context, context_name) in contexts {
        for effort in efforts {
            for fast in [false, true] {
                let variant_tooltip = format_model_tooltip(
                    display_name,
                    user_notes,
                    model_id,
                    context_name,
                    effort.map(|(value, _)| value),
                    fast,
                    group_name,
                );
                variants.push(model_variant(
                    name,
                    display_name,
                    &variant_tooltip,
                    context,
                    *effort,
                    fast,
                ));
            }
        }
    }
    variants
}

fn model_variant(
    name: &str,
    display_name: &str,
    tooltip: &TooltipData,
    context: &str,
    effort: Option<(&str, &str)>,
    fast: bool,
) -> ModelVariant {
    let mut suffix = Vec::with_capacity(2);
    if let Some((_, effort_name)) = effort {
        suffix.push(effort_name);
    }
    if fast {
        suffix.push("Fast");
    }
    let suffix = suffix.join(" ");
    let display_name = if suffix.is_empty() {
        display_name.to_owned()
    } else {
        format!(
            "{display_name} <span style=\"color: var(--cursor-text-tertiary);\">{suffix}</span>"
        )
    };
    let is_default =
        context == DEFAULT_CONTEXT && !fast && effort.is_none_or(|(effort, _)| effort == "high");
    let mut parameter_values = vec![ModelParameterValue {
        id: "context".into(),
        value: context.into(),
    }];
    if let Some((effort, _)) = effort {
        parameter_values.push(ModelParameterValue {
            id: "reasoning".into(),
            value: effort.into(),
        });
    }
    parameter_values.push(ModelParameterValue {
        id: "fast".into(),
        value: fast.to_string(),
    });
    ModelVariant {
        parameter_values,
        display_name,
        is_max_mode: false,
        is_default_max_config: is_default.then_some(true),
        is_default_non_max_config: is_default.then_some(true),
        tooltip_data: Some(tooltip.clone()),
        display_name_outside_picker: None,
        variant_string_representation: Some(match effort {
            Some((effort, _)) => {
                format!("{name}[context={context},reasoning={effort},fast={fast}]")
            }
            None => format!("{name}[context={context},fast={fast}]"),
        }),
        legacy_slug: Some(format!(
            "{name}-{context}{}{}",
            effort
                .map(|(effort, _)| format!("-{effort}"))
                .unwrap_or_default(),
            if fast { "-fast" } else { "" }
        )),
    }
}

fn format_model_tooltip(
    display_name: &str,
    user_notes: &str,
    model_id: &str,
    context_label: &str,
    effort: Option<&str>,
    fast: bool,
    group_name: Option<&str>,
) -> TooltipData {
    let notes = user_notes.trim();
    let has_custom_markdown = notes.contains("**")
        || notes.contains('*')
        || notes.contains('\n')
        || notes.contains('<')
        || notes.contains('#')
        || notes.contains('`');

    let context_display = context_label
        .strip_suffix(" (Custom)")
        .unwrap_or(context_label)
        .to_ascii_lowercase();
    let title_line = if fast {
        format!("**{display_name} (fast)**")
    } else {
        format!("**{display_name}**")
    };
    let effort_label = effort
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| format!("{value} effort"));
    let version_line = match (effort_label, model_id.trim()) {
        (Some(effort_text), id) if !id.is_empty() && !id.eq_ignore_ascii_case(display_name) => {
            format!("*Version: {effort_text} · {id}*")
        }
        (Some(effort_text), _) => format!("*Version: {effort_text}*"),
        (None, id) if !id.is_empty() => format!("*Version: {id}*"),
        (None, _) => "*Version: PrismGate*".into(),
    };

    let markdown = if has_custom_markdown {
        let mut blocks = Vec::new();
        if !notes.starts_with("**") && !notes.starts_with('#') {
            blocks.push(title_line);
        }
        blocks.push(notes.to_owned());
        if !notes.to_ascii_lowercase().contains("context window") {
            blocks.push(format!("{context_display} context window"));
        }
        if !notes.to_ascii_lowercase().contains("version:") {
            blocks.push(version_line);
        }
        blocks.join("\n\n")
    } else {
        let summary = if !notes.is_empty() && !notes.eq_ignore_ascii_case(display_name) {
            notes.to_owned()
        } else if let Some(group) = group_name.map(str::trim).filter(|value| !value.is_empty()) {
            format!("Routed via {group} through PrismGate.")
        } else {
            "Custom BYOK model routed through PrismGate.".into()
        };
        format!("{title_line}\n{summary}\n\n{context_display} context window\n\n{version_line}")
    };

    TooltipData {
        markdown_content: Some(markdown),
    }
}

fn available_plugin_model(model: &PluginModelDescriptor) -> AvailableModel {
    let notes = model.description.as_deref().unwrap_or("");
    let tooltip = format_model_tooltip(
        &model.display_name,
        notes,
        &model.model_id,
        "200k",
        Some("high"),
        false,
        Some(&model.plugin_name),
    );
    // Effort 与上下文档位由宿主统一提供,与内置模型一致;插件不再声明这两项。
    let contexts = context_options(None);
    let variants = model_variants(
        &model.id,
        &model.display_name,
        notes,
        &model.model_id,
        Some(&model.plugin_name),
        &contexts,
        true,
    );
    let legacy_slugs = variants
        .iter()
        .filter_map(|variant| variant.legacy_slug.clone())
        .collect();
    AvailableModel {
        name: model.id.clone(),
        default_on: true,
        supports_agent: Some(true),
        degradation_status: Some(0),
        tooltip_data: Some(tooltip.clone()),
        supports_thinking: Some(true),
        supports_images: Some(model.images),
        supports_max_mode: Some(false),
        client_display_name: Some(model.display_name.clone()),
        server_model_name: Some(model.id.clone()),
        supports_non_max_mode: Some(true),
        tooltip_data_for_max_mode: Some(tooltip.clone()),
        is_recommended_for_background_composer: Some(false),
        supports_plan_mode: Some(true),
        inputbox_short_model_name: Some(model.display_name.clone()),
        supports_sandboxing: Some(true),
        supports_cmd_k: Some(false),
        parameter_definitions: model_parameters(&contexts, true),
        variants,
        legacy_slugs,
        id_aliases: Vec::new(),
        named_model_section_index: Some(1),
        vendor_name: Some(model.provider_type.clone()),
        vendor: Some(AvailableModelVendor {
            id: 6,
            display_name: model.provider_type.clone(),
        }),
        model_picker_badges: vec![ModelPickerBadge {
            label: model.plugin_name.clone(),
            variant: 1,
            dismiss_on_selection: false,
        }],
    }
}

fn cli_local_model_credentials() -> agent::model_details::Credentials {
    agent::model_details::Credentials::ApiKeyCredentials(agent::ApiKeyCredentials {
        api_key: CLI_LOCAL_MODEL_API_KEY.into(),
        base_url: None,
    })
}

fn usable_plugin_model(model: &PluginModelDescriptor) -> agent::ModelDetails {
    agent::ModelDetails {
        model_id: model.id.clone(),
        display_model_id: model.id.clone(),
        display_name: model.display_name.clone(),
        display_name_short: model.display_name.clone(),
        thinking_details: Some(agent::ThinkingDetails::default()),
        credentials: Some(cli_local_model_credentials()),
        ..Default::default()
    }
}

fn usable_model(model: &ModelConfig) -> agent::ModelDetails {
    agent::ModelDetails {
        model_id: model.model_hash.clone(),
        display_model_id: model.model_hash.clone(),
        display_name: model.display_name.clone(),
        display_name_short: model.display_name.clone(),
        thinking_details: Some(agent::ThinkingDetails::default()),
        credentials: Some(cli_local_model_credentials()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ModelType, OPENAI_CHAT_ENDPOINT};

    fn model() -> ModelConfig {
        ModelConfig {
            model_hash: "local-model-hash".into(),
            sort_order: 0,
            display_name: "Local Model".into(),
            group_name: None,
            provider_id: None,
            model_type: ModelType::OpenAi,
            base_url: "https://provider.example/v1/chat/completions".into(),
            use_full_url: true,
            api_key: "provider-secret".into(),
            tooltip_data: "Local Model".into(),
            model_id: "upstream-model".into(),
            reasoning_effort: None,
            openai_endpoint: OPENAI_CHAT_ENDPOINT.into(),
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
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    #[test]
    fn cli_model_details_use_local_routing_credentials() {
        let details = usable_model(&model());
        assert_eq!(details.model_id, "local-model-hash");
        assert_eq!(details.display_name, "Local Model");
        let agent::model_details::Credentials::ApiKeyCredentials(credentials) =
            details.credentials.expect("API credentials")
        else {
            panic!("expected API key credentials");
        };
        assert_eq!(credentials.api_key, CLI_LOCAL_MODEL_API_KEY);
        assert_eq!(credentials.base_url, None);
        assert_ne!(credentials.api_key, "provider-secret");
    }

    #[test]
    fn cli_plugin_model_details_use_local_routing_credentials() {
        let details = usable_plugin_model(&PluginModelDescriptor {
            id: "plugin:test/provider/model".into(),
            plugin_id: "plugin:test".into(),
            plugin_name: "Test Plugin".into(),
            provider_id: "provider".into(),
            model_id: "model".into(),
            display_name: "Plugin Model".into(),
            description: None,
            icon: String::new(),
            provider_type: "test".into(),
            max_output_tokens: None,
            images: false,
            enabled: true,
        });
        assert_eq!(details.model_id, "plugin:test/provider/model");
        let agent::model_details::Credentials::ApiKeyCredentials(credentials) =
            details.credentials.expect("API credentials")
        else {
            panic!("expected API key credentials");
        };
        assert_eq!(credentials.api_key, CLI_LOCAL_MODEL_API_KEY);
        assert_eq!(credentials.base_url, None);
    }

    #[test]
    fn cli_default_responses_use_the_local_model_hash() {
        let models = vec![model()];
        let details = default_model_details(&models, &[]).expect("default model");
        assert_eq!(details.model_id, "local-model-hash");

        let response = default_model_response(&models, &[]);
        assert_eq!(response.model, "local-model-hash");
        assert_eq!(response.thinking_model, "local-model-hash");

        let nudge = default_model_nudge_response(&models, &[]);
        assert_eq!(
            nudge.models_with_no_default_switch,
            vec!["local-model-hash"]
        );
    }

    fn native_model(id: &str, name: &str, menu: &str, outside: Option<&str>) -> AvailableModel {
        AvailableModel {
            name: id.into(),
            client_display_name: Some(name.into()),
            parameter_definitions: vec![ModelParameterDefinition {
                id: "effort".into(),
                name: "Reasoning".into(),
                ..Default::default()
            }],
            variants: vec![ModelVariant {
                parameter_values: vec![
                    ModelParameterValue {
                        id: "effort".into(),
                        value: "high".into(),
                    },
                    ModelParameterValue {
                        id: "context".into(),
                        value: "1000000".into(),
                    },
                ],
                display_name: menu.into(),
                display_name_outside_picker: outside.map(str::to_owned),
                legacy_slug: Some("official-slug".into()),
                variant_string_representation: Some("official-route".into()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn picker_follows_each_native_variant_without_changing_local_selection() {
        let native = AvailableModelsAddition {
            models: (1..=4)
                .map(|index| {
                    let name = format!("Example {index}.0");
                    let menu = if index % 2 == 0 {
                        format!("{name} 1M High")
                    } else {
                        format!("{name} High")
                    };
                    let outside = (index > 2).then(|| format!("{name} Compact"));
                    let mut entry =
                        native_model(&picker_key(&name), &name, &menu, outside.as_deref());
                    entry.variants[0].is_max_mode = index % 2 == 0;
                    entry
                })
                .collect(),
            ..Default::default()
        };
        let catalog = AvailableModelsAddition::decode(native.encode_to_vec().as_slice()).unwrap();
        for source in &catalog.models {
            let display = source.client_display_name.as_deref().unwrap();
            let config = ModelConfig {
                model_id: format!("vendor/{}", display.to_lowercase().replace(' ', "-")),
                display_name: display.to_lowercase(),
                ..model()
            };
            let mut local = available_model(&config);
            let original = local.clone();
            apply_native_picker(&mut local, &config.model_id, &catalog.models);
            assert_eq!(local.parameter_definitions[1].name, "Reasoning");
            assert_eq!(local.name, original.name);
            assert_eq!(local.server_model_name, original.server_model_name);
            assert_eq!(local.legacy_slugs, original.legacy_slugs);
            assert_eq!(local.model_picker_badges, original.model_picker_badges);
            assert_eq!(local.variants.len(), original.variants.len());
            let mut changes = 0;
            for (variant, mut expected) in local.variants.iter().zip(original.variants) {
                if picker_selection(&variant.parameter_values) == Some((1_000_000, "high", false)) {
                    expected
                        .display_name
                        .clone_from(&source.variants[0].display_name);
                    expected
                        .display_name_outside_picker
                        .clone_from(&source.variants[0].display_name_outside_picker);
                    changes += 1;
                }
                assert_eq!(variant, &expected);
            }
            assert_eq!(changes, 1);
        }
    }

    #[test]
    fn native_context_menu_follows_server_choices_defaults_and_labels() {
        for show_length in [true, false] {
            let config = model();
            let mut local = available_model(&config);
            let mut native = native_model(&config.model_id, &config.display_name, "", None);
            let choices = [("271k".into(), "271K".into()), ("1m".into(), "1M".into())];
            let mut parameters = model_parameters(&choices, true);
            parameters[1].id = "effort".into();
            native.parameter_definitions = parameters;
            native.variants = choices
                .iter()
                .map(|(value, title)| {
                    let suffix = if show_length {
                        format!(" {title}")
                    } else {
                        String::new()
                    };
                    let mut choice = ModelVariant {
                        display_name: format!("{}{} High", config.display_name, suffix),
                        is_default_non_max_config: Some(value == "271k"),
                        is_max_mode: value == "1m",
                        is_default_max_config: Some(value == "1m"),
                        ..Default::default()
                    };
                    for (id, value) in [
                        ("context", value.as_str()),
                        ("effort", "high"),
                        ("fast", "false"),
                    ] {
                        choice.parameter_values.push(ModelParameterValue {
                            id: id.into(),
                            value: value.into(),
                        });
                    }
                    choice
                })
                .collect();
            apply_native_picker(&mut local, &config.model_id, std::slice::from_ref(&native));
            assert_eq!(local.parameter_definitions, native.parameter_definitions);
            assert_eq!(local.variants.len(), 2);
            for (actual, expected) in local.variants.iter().zip(&native.variants) {
                assert_eq!(actual.display_name, expected.display_name);
                assert_eq!(actual.parameter_values, expected.parameter_values);
                assert_eq!(
                    actual.is_default_non_max_config,
                    expected.is_default_non_max_config
                );
                assert_eq!(actual.is_default_max_config, expected.is_default_max_config);
                assert!(actual
                    .legacy_slug
                    .as_deref()
                    .unwrap()
                    .starts_with(&config.model_hash));
                assert!(actual
                    .variant_string_representation
                    .as_deref()
                    .unwrap()
                    .starts_with(&config.model_hash));
            }
        }
    }

    #[test]
    fn custom_context_keeps_its_value_and_tooltip_without_forcing_a_name_suffix() {
        let config = ModelConfig {
            context_window_tokens: Some(375_000),
            ..model()
        };
        let mut local = available_model(&config);
        apply_native_picker(&mut local, &config.model_id, &[]);
        let variant = local
            .variants
            .iter()
            .find(|variant| {
                picker_selection(&variant.parameter_values) == Some((375_000, "high", true))
            })
            .unwrap();
        assert!(variant.display_name.contains("High Fast"));
        assert!(!variant.display_name.contains("375K"));
        assert!(variant.display_name_outside_picker.is_none());
        assert!(variant
            .tooltip_data
            .as_ref()
            .unwrap()
            .markdown_content
            .as_deref()
            .unwrap()
            .contains("375k context window"));
        assert!(variant
            .variant_string_representation
            .as_deref()
            .unwrap()
            .contains("context=375000"));
    }

    #[test]
    fn picker_preserves_aliases_and_skips_ambiguous_or_unsupported_variants() {
        let mut source = native_model("native-id", "Native", "Native 1M High", Some("Native High"));
        source.id_aliases.push("upstream-model".into());
        let mut local = available_model(&model());
        let original = local.clone();
        apply_native_picker(&mut local, "unrelated", std::slice::from_ref(&source));
        assert_eq!(local, original);
        apply_native_picker(
            &mut local,
            "upstream-model",
            &[source.clone(), source.clone()],
        );
        assert_eq!(local, original);
        let mut unknown = source.clone();
        unknown.variants[0]
            .parameter_values
            .push(ModelParameterValue {
                id: "future".into(),
                value: "on".into(),
            });
        apply_native_picker(&mut local, "upstream-model", &[unknown]);
        assert_eq!(local, original);
        apply_native_picker(&mut local, "upstream-model", &[source]);
        assert!(local
            .variants
            .iter()
            .any(|variant| variant.display_name == "Local Model 1M High"
                && variant.display_name_outside_picker.as_deref() == Some("Local Model High")));
    }

    #[test]
    fn model_tooltip_formats_official_style_markdown_and_preserves_custom_markdown() {
        let plain = format_model_tooltip(
            "Grok 4.7",
            "Built for complex coding work.",
            "grok-4.7",
            "256K",
            Some("high"),
            true,
            Some("Magpie"),
        );
        let text = plain.markdown_content.unwrap();
        assert!(text.starts_with("**Grok 4.7 (fast)**\nBuilt for complex coding work."));
        assert!(text.contains("256k context window"));
        assert!(text.contains("*Version: high effort · grok-4.7*"));

        let custom = format_model_tooltip(
            "Claude Opus",
            "**Claude Opus**\nCustom line\n\n500k context window\n\n*Version: custom*",
            "claude-opus",
            "200K",
            Some("high"),
            false,
            None,
        );
        assert_eq!(
            custom.markdown_content.as_deref(),
            Some("**Claude Opus**\nCustom line\n\n500k context window\n\n*Version: custom*")
        );
    }

    #[tokio::test]
    async fn merge_available_models_disables_upstream_default_on_and_preserves_unknown_fields() {
        #[derive(Clone, PartialEq, Message)]
        struct UpstreamModelWithExtra {
            #[prost(string, tag = "1")]
            name: String,
            #[prost(bool, tag = "2")]
            default_on: bool,
            #[prost(string, tag = "99")]
            unknown_label: String,
        }

        #[derive(Clone, PartialEq, Message)]
        struct UpstreamResponseWithExtra {
            #[prost(string, repeated, tag = "1")]
            model_names: Vec<String>,
            #[prost(message, repeated, tag = "2")]
            models: Vec<UpstreamModelWithExtra>,
            #[prost(string, tag = "98")]
            unknown_root: String,
        }

        let upstream_msg = UpstreamResponseWithExtra {
            model_names: vec!["grok-4.7".into(), "default".into()],
            models: vec![
                UpstreamModelWithExtra {
                    name: "grok-4.7".into(),
                    default_on: true,
                    unknown_label: "keep-grok".into(),
                },
                UpstreamModelWithExtra {
                    name: "default".into(),
                    default_on: true,
                    unknown_label: "keep-default".into(),
                },
            ],
            unknown_root: "keep-root".into(),
        }
        .encode_to_vec();

        let local = AvailableModelsAddition {
            model_names: vec!["local-model-hash".into()],
            models: vec![available_model(&model())],
        }
        .encode_to_vec();

        for framed in [false, true] {
            let raw_body = if framed {
                let mut buf = BytesMut::with_capacity(5 + upstream_msg.len());
                buf.put_u8(0);
                buf.put_u32(upstream_msg.len() as u32);
                buf.extend_from_slice(&upstream_msg);
                buf.freeze()
            } else {
                Bytes::from(upstream_msg.clone())
            };
            let response = merge_available_models_response(
                proxy::BufferedResponse {
                    status: StatusCode::OK,
                    headers: axum::http::HeaderMap::new(),
                    body: raw_body,
                },
                local.clone(),
            )
            .expect("merge");
            let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .expect("body");
            let (actual_framed, payload) = unary_payload(&body).expect("unary");
            assert_eq!(actual_framed, framed);

            let decoded = UpstreamResponseWithExtra::decode(payload).expect("decode extra");
            assert_eq!(decoded.unknown_root, "keep-root");
            assert_eq!(decoded.models.len(), 3);
            assert_eq!(decoded.models[0].name, "grok-4.7");
            assert!(!decoded.models[0].default_on);
            assert_eq!(decoded.models[0].unknown_label, "keep-grok");
            assert_eq!(decoded.models[1].name, "default");
            assert!(!decoded.models[1].default_on);
            assert_eq!(decoded.models[1].unknown_label, "keep-default");
            assert_eq!(decoded.models[2].name, "local-model-hash");
            assert!(decoded.models[2].default_on);
        }
    }
}
