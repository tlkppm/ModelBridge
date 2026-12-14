use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{Extension, State},
    http::{header, HeaderMap, HeaderValue, Request, Response, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::{BufMut, BytesMut};
use prost::{Message, Oneof};
use serde_json::{json, Value};

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    cursor::{
        protocol::connect,
        services::app_update::{AppUpdateService, AvailableAppUpdate},
        transport::TransportRegistry,
    },
    local_app, Error, Result,
};

pub const GET_NOTICES_PATH: &str = "/aiserver.v1.InAppAdService/GetNotices";
pub const MARK_AD_AS_SEEN_PATH: &str = "/aiserver.v1.InAppAdService/MarkAdAsSeen";

const PRISMGATE_AD_PREFIX: &str = "prismgate-";
const LEGACY_AD_PREFIX: &str = "modelbridge-";
const DISPLAY_MODE_TOAST: i32 = 1;
const CLIENT_SURFACE_EDITOR: i32 = 1;
const CLIENT_SURFACE_GLASS: i32 = 2;
const BUTTON_TYPE_PRIMARY: i32 = 2;
const BUTTON_TYPE_SECONDARY: i32 = 3;
const PRISMGATE_SECTION_ICON_PATH: &str = "M9.5 6.5a5.5 5.5 0 1 0 0 11h1.2a1 1 0 1 0 0-2H9.5a3.5 3.5 0 1 1 0-7h1.2a1 1 0 1 0 0-2H9.5zm5 0h-1.2a1 1 0 1 0 0 2h1.2a3.5 3.5 0 1 1 0 7h-1.2a1 1 0 1 0 0 2h1.2a5.5 5.5 0 1 0 0-11z";

#[derive(Clone, Debug)]
pub struct NoticesConfig {
    pub app_version: String,
}

impl NoticesConfig {
    pub fn new(app_version: impl Into<String>) -> Self {
        Self {
            app_version: app_version.into(),
        }
    }
}

#[derive(Clone, PartialEq, Message)]
struct GetNoticesResponse {
    #[prost(message, repeated, tag = "1")]
    notices: Vec<InAppNotice>,
    #[prost(message, optional, tag = "2")]
    current_in_app_ad: Option<InAppAd>,
    #[prost(bool, tag = "3")]
    is_dev_override: bool,
    #[prost(message, repeated, tag = "4")]
    extension_checks: Vec<ExtensionRuleCheck>,
    #[prost(bool, tag = "5")]
    preserve_extension_checks: bool,
    #[prost(string, optional, tag = "6")]
    plugin_rules_signature: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct InAppNotice {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(int32, tag = "2")]
    severity: i32,
    #[prost(int32, tag = "3")]
    delivery: i32,
    #[prost(string, tag = "4")]
    title: String,
    #[prost(string, tag = "5")]
    body: String,
    #[prost(string, optional, tag = "6")]
    link_label: Option<String>,
    #[prost(string, optional, tag = "7")]
    link_url: Option<String>,
    #[prost(string, optional, tag = "8")]
    blocked_plugin_id: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ExtensionRuleCheck {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    extension_id: String,
    #[prost(string, optional, tag = "3")]
    version_range: Option<String>,
    #[prost(int32, tag = "4")]
    severity: i32,
    #[prost(string, tag = "5")]
    title: String,
    #[prost(string, tag = "6")]
    body: String,
    #[prost(string, optional, tag = "7")]
    link_label: Option<String>,
    #[prost(string, optional, tag = "8")]
    link_url: Option<String>,
    #[prost(int32, tag = "9")]
    mode: i32,
}

#[derive(Clone, PartialEq, Message)]
struct InAppAd {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(message, optional, tag = "2")]
    header: Option<AdHeader>,
    #[prost(message, optional, tag = "3")]
    content: Option<AdContent>,
    #[prost(message, repeated, tag = "4")]
    buttons: Vec<AdButton>,
    #[prost(bool, optional, tag = "5")]
    force_dark_close_button: Option<bool>,
    #[prost(int32, tag = "6")]
    display_mode: i32,
    #[prost(string, optional, tag = "7")]
    analytics_variant: Option<String>,
    #[prost(message, optional, tag = "8")]
    modal_display_config: Option<ModalDisplayConfig>,
    #[prost(int32, repeated, tag = "9")]
    target_surfaces: Vec<i32>,
    #[prost(bool, optional, tag = "10")]
    ignore_seen: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct AdHeader {
    #[prost(string, optional, tag = "1")]
    banner_url: Option<String>,
    #[prost(string, optional, tag = "2")]
    banner_url_light: Option<String>,
    #[prost(string, optional, tag = "3")]
    banner_url_dark: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct AdContent {
    #[prost(string, optional, tag = "1")]
    tag: Option<String>,
    #[prost(string, tag = "2")]
    title: String,
    #[prost(message, repeated, tag = "3")]
    sections: Vec<AdSection>,
    #[prost(bool, optional, tag = "4")]
    center_title: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct AdSection {
    #[prost(string, tag = "1")]
    icon_svg: String,
    #[prost(string, tag = "2")]
    title: String,
    #[prost(string, tag = "3")]
    description: String,
    #[prost(bool, optional, tag = "4")]
    is_beta: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct AdButton {
    #[prost(string, tag = "1")]
    text: String,
    #[prost(int32, tag = "2")]
    button_type: i32,
    #[prost(oneof = "ad_button::Action", tags = "3, 4")]
    action: Option<ad_button::Action>,
}

mod ad_button {
    use super::*;

    #[derive(Clone, PartialEq, Oneof)]
    pub enum Action {
        #[prost(string, tag = "3")]
        ExternalUrl(String),
        #[prost(string, tag = "4")]
        CommandId(String),
    }
}

#[derive(Clone, PartialEq, Message)]
struct ModalDisplayConfig {
    #[prost(string, optional, tag = "1")]
    background_gradient: Option<String>,
    #[prost(string, optional, tag = "2")]
    description: Option<String>,
    #[prost(string, optional, tag = "3")]
    background_gradient_light: Option<String>,
    #[prost(string, optional, tag = "4")]
    background_gradient_dark: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct MarkAdAsSeenRequest {
    #[prost(string, tag = "1")]
    ad_id: String,
    #[prost(string, optional, tag = "2")]
    analytics_variant: Option<String>,
    #[prost(string, optional, tag = "3")]
    for_auth_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Message)]
struct MarkAdAsSeenResponse {}

pub async fn get_notices(
    State(registry): State<TransportRegistry>,
    Extension(upstream): Extension<CursorProxy>,
    Extension(config): Extension<NoticesConfig>,
    updater: Option<Extension<AppUpdateService>>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let request_is_json = is_json_content_type(request.headers());
    let request_is_framed = is_connect_proto(request.headers());
    let uses_local_token = local_app::request_uses_local_cursor_token(request.headers());
    let console_url = console_url(&registry).await;
    let version = normalized_version(&config.app_version);
    let update = match updater {
        Some(Extension(service)) => service.cached_or_check().await,
        None => None,
    };

    if uses_local_token {
        let _ = to_bytes(request.into_body(), usize::MAX).await;
        return local_notices_response(
            &version,
            console_url.as_deref(),
            update.as_ref(),
            request_is_json,
            request_is_framed,
        );
    }

    match proxy::forward_buffered(&upstream, request).await {
        Ok(response) if response.status.is_success() => {
            if is_json_content_type(&response.headers) || request_is_json {
                match patch_json_notices(
                    response,
                    &version,
                    console_url.as_deref(),
                    update.as_ref(),
                ) {
                    Ok(patched) => Ok(patched),
                    Err(error) => {
                        tracing::warn!(%error, "could not patch upstream JSON GetNotices; serving local notice");
                        local_notices_response(
                            &version,
                            console_url.as_deref(),
                            update.as_ref(),
                            true,
                            false,
                        )
                    }
                }
            } else {
                match patch_proto_notices(
                    response,
                    &version,
                    console_url.as_deref(),
                    update.as_ref(),
                ) {
                    Ok(patched) => Ok(patched),
                    Err(error) => {
                        tracing::warn!(%error, "could not patch upstream proto GetNotices; serving local notice");
                        local_notices_response(
                            &version,
                            console_url.as_deref(),
                            update.as_ref(),
                            false,
                            request_is_framed,
                        )
                    }
                }
            }
        }
        Ok(response) => {
            tracing::debug!(status = %response.status, "upstream GetNotices rejected request; serving local notice");
            local_notices_response(
                &version,
                console_url.as_deref(),
                update.as_ref(),
                request_is_json,
                request_is_framed,
            )
        }
        Err(error) => {
            tracing::debug!(%error, "upstream GetNotices unavailable; serving local notice");
            local_notices_response(
                &version,
                console_url.as_deref(),
                update.as_ref(),
                request_is_json,
                request_is_framed,
            )
        }
    }
}

pub async fn mark_ad_as_seen(
    Extension(upstream): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| Error::Protocol(format!("cannot read request body: {error}")))?;
    let is_local_ad = decode_mark_ad_id(&parts.headers, &bytes).is_some_and(|ad_id| {
        ad_id.starts_with(PRISMGATE_AD_PREFIX) || ad_id.starts_with(LEGACY_AD_PREFIX)
    });
    if is_local_ad || local_app::request_uses_local_cursor_token(&parts.headers) {
        return empty_ack_response(&parts.headers);
    }
    proxy::forward(
        Extension(upstream),
        Request::from_parts(parts, Body::from(bytes)),
    )
    .await
}

async fn console_url(registry: &TransportRegistry) -> Option<String> {
    let port = registry.store().port_settings().await.ok()?.service_port;
    (port > 0).then(|| format!("http://127.0.0.1:{port}"))
}

fn normalized_version(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        env!("CARGO_PKG_VERSION").to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn patch_proto_notices(
    upstream: proxy::BufferedResponse,
    version: &str,
    console_url: Option<&str>,
    update: Option<&AvailableAppUpdate>,
) -> Result<Response<Body>> {
    let (framed, payload) = unary_payload(&upstream.body)?;
    let mut message = GetNoticesResponse::decode(payload)?;
    merge_prismgate_ad(&mut message, version, console_url, update);
    Ok(upstream.with_body(encode_unary(&message, framed)))
}

fn patch_json_notices(
    upstream: proxy::BufferedResponse,
    version: &str,
    console_url: Option<&str>,
    update: Option<&AvailableAppUpdate>,
) -> Result<Response<Body>> {
    let mut root: Value = if upstream.body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&upstream.body)?
    };
    let object = root
        .as_object_mut()
        .ok_or_else(|| Error::Protocol("GetNotices JSON must be an object".into()))?;
    let ad = build_prismgate_ad(version, console_url, update);
    match object
        .get_mut("currentInAppAd")
        .and_then(Value::as_object_mut)
    {
        Some(existing) => merge_prismgate_into_json_ad(existing, &ad),
        None => {
            object.insert("currentInAppAd".into(), ad_to_json(&ad));
        }
    }
    let body = Bytes::from(serde_json::to_vec(&root)?);
    Ok(upstream.with_body(body))
}

fn local_notices_response(
    version: &str,
    console_url: Option<&str>,
    update: Option<&AvailableAppUpdate>,
    as_json: bool,
    framed: bool,
) -> Result<Response<Body>> {
    let message = GetNoticesResponse {
        notices: Vec::new(),
        current_in_app_ad: Some(build_prismgate_ad(version, console_url, update)),
        is_dev_override: false,
        extension_checks: Vec::new(),
        preserve_extension_checks: true,
        plugin_rules_signature: None,
    };
    if as_json {
        let body = serde_json::to_vec(&json!({
            "notices": [],
            "currentInAppAd": ad_to_json(message.current_in_app_ad.as_ref().expect("ad present")),
            "preserveExtensionChecks": true,
        }))?;
        return build_response("application/json", Bytes::from(body), false);
    }
    let body = encode_unary(&message, framed);
    let content_type = if framed {
        "application/connect+proto"
    } else {
        "application/proto"
    };
    build_response(content_type, body, framed)
}

fn merge_prismgate_ad(
    response: &mut GetNoticesResponse,
    version: &str,
    console_url: Option<&str>,
    update: Option<&AvailableAppUpdate>,
) {
    let prism_ad = build_prismgate_ad(version, console_url, update);
    match response.current_in_app_ad.as_mut() {
        None => {
            response.current_in_app_ad = Some(prism_ad);
        }
        Some(existing) => {
            let section = prismgate_section(version, update);
            let content = existing.content.get_or_insert_with(|| AdContent {
                tag: Some(if update.is_some() {
                    "PRISMGATE UPDATE".into()
                } else {
                    "PRISMGATE".into()
                }),
                title: section.title.clone(),
                sections: Vec::new(),
                center_title: Some(false),
            });
            if !content
                .sections
                .iter()
                .any(|item| item.title == section.title)
            {
                content.sections.insert(0, section);
            }
            if existing.header.is_none() {
                existing.header = prism_ad.header;
            }
            if !existing.target_surfaces.contains(&CLIENT_SURFACE_EDITOR) {
                existing.target_surfaces.push(CLIENT_SURFACE_EDITOR);
            }
            if !existing.target_surfaces.contains(&CLIENT_SURFACE_GLASS) {
                existing.target_surfaces.push(CLIENT_SURFACE_GLASS);
            }
        }
    }
}

fn merge_prismgate_into_json_ad(existing: &mut serde_json::Map<String, Value>, ad: &InAppAd) {
    if !existing.contains_key("header") {
        if let Some(header) = &ad.header {
            existing.insert(
                "header".into(),
                json!({
                    "bannerUrl": header.banner_url,
                    "bannerUrlLight": header.banner_url_light,
                    "bannerUrlDark": header.banner_url_dark,
                }),
            );
        }
    }
    let content = existing
        .entry("content".to_owned())
        .or_insert_with(|| json!({ "sections": [] }));
    if let Some(content_obj) = content.as_object_mut() {
        let sections = content_obj
            .entry("sections".to_owned())
            .or_insert_with(|| json!([]));
        if let Some(list) = sections.as_array_mut() {
            if let Some(first_section) = ad.content.as_ref().and_then(|c| c.sections.first()) {
                let already = list.iter().any(|item| {
                    item.get("title").and_then(Value::as_str) == Some(&first_section.title)
                });
                if !already {
                    list.insert(
                        0,
                        json!({
                            "iconSvg": first_section.icon_svg,
                            "title": first_section.title,
                            "description": first_section.description,
                        }),
                    );
                }
            }
        }
    }
}

fn build_prismgate_ad(
    version: &str,
    console_url: Option<&str>,
    update: Option<&AvailableAppUpdate>,
) -> InAppAd {
    let banner_version = update
        .map(|item| item.latest_version.as_str())
        .unwrap_or(version);
    let banner_subtitle = if update.is_some() {
        "Update Available"
    } else {
        "Grok Build Gateway"
    };
    let dark_banner = banner_data_uri(banner_version, banner_subtitle, true);
    let light_banner = banner_data_uri(banner_version, banner_subtitle, false);
    let mut buttons = vec![AdButton {
        text: "知道了".into(),
        button_type: BUTTON_TYPE_SECONDARY,
        action: None,
    }];
    if let Some(item) = update {
        buttons.push(AdButton {
            text: "查看更新".into(),
            button_type: BUTTON_TYPE_PRIMARY,
            action: Some(ad_button::Action::ExternalUrl(item.release_url.clone())),
        });
    } else if let Some(url) = console_url {
        buttons.push(AdButton {
            text: "打开控制台".into(),
            button_type: BUTTON_TYPE_PRIMARY,
            action: Some(ad_button::Action::ExternalUrl(url.to_owned())),
        });
    }
    let (id, tag, title, variant) = match update {
        Some(item) => (
            format!("{PRISMGATE_AD_PREFIX}update-v{}", item.latest_version),
            "PRISMGATE UPDATE".into(),
            format!("PrismGate v{} 新版本可用", item.latest_version),
            format!("prismgate_update_v{}", item.latest_version),
        ),
        None => (
            format!("{PRISMGATE_AD_PREFIX}welcome-v{version}"),
            "PRISMGATE".into(),
            format!("PrismGate v{version}"),
            format!("prismgate_v{version}"),
        ),
    };
    InAppAd {
        id,
        header: Some(AdHeader {
            banner_url: Some(dark_banner.clone()),
            banner_url_light: Some(light_banner),
            banner_url_dark: Some(dark_banner),
        }),
        content: Some(AdContent {
            tag: Some(tag),
            title,
            sections: vec![prismgate_section(version, update)],
            center_title: Some(false),
        }),
        buttons,
        force_dark_close_button: Some(false),
        display_mode: DISPLAY_MODE_TOAST,
        analytics_variant: Some(variant),
        modal_display_config: None,
        target_surfaces: vec![CLIENT_SURFACE_EDITOR, CLIENT_SURFACE_GLASS],
        ignore_seen: Some(true),
    }
}

fn prismgate_section(version: &str, update: Option<&AvailableAppUpdate>) -> AdSection {
    match update {
        Some(item) => {
            let note_suffix = item
                .notes
                .as_deref()
                .map(|notes| format!(" {notes}"))
                .unwrap_or_default();
            AdSection {
                icon_svg: PRISMGATE_SECTION_ICON_PATH.into(),
                title: format!("PrismGate v{} 新版本可用", item.latest_version),
                description: format!(
                    "当前版本 v{}，已检测到新版本 v{}。前往发布页或在 PrismGate 控制台一键升级。{note_suffix}",
                    item.current_version, item.latest_version
                ),
                is_beta: None,
            }
        }
        None => AdSection {
            icon_svg: PRISMGATE_SECTION_ICON_PATH.into(),
            title: format!("PrismGate v{version}"),
            description: "已接管 Grok Build，原生代理循环、自定义模型路由与额度聚合已就绪。".into(),
            is_beta: None,
        },
    }
}

fn banner_data_uri(version: &str, subtitle: &str, dark: bool) -> String {
    let escaped_version = escape_xml(version);
    let escaped_subtitle = escape_xml(subtitle);
    let (
        bg_start,
        bg_end,
        glow,
        title_fill,
        subtitle_fill,
        pill_fill,
        pill_stroke,
        pill_text,
        tile_bg,
        tile_stroke,
    ) = if dark {
        (
            "#0F1418", "#121C18", "#00E57A", "#F8FAFC", "#94A3B8", "#0F291E", "#1C4D38", "#4ADE80",
            "#18181B", "#2E343B",
        )
    } else {
        (
            "#F4FBF7", "#EAF6F0", "#10B981", "#0F172A", "#475569", "#DCFCE7", "#86EFAC", "#15803D",
            "#18181B", "#D4D4D8",
        )
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="684" height="272" viewBox="0 0 684 272" fill="none"><defs><linearGradient id="bg" x1="0" y1="0" x2="684" y2="272" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="{bg_start}"/><stop offset="100%" stop-color="{bg_end}"/></linearGradient><radialGradient id="glow" cx="0" cy="0" r="1" gradientUnits="userSpaceOnUse" gradientTransform="translate(148 136) rotate(12) scale(250 150)"><stop offset="0%" stop-color="{glow}" stop-opacity="0.24"/><stop offset="100%" stop-color="{glow}" stop-opacity="0"/></radialGradient></defs><rect width="684" height="272" fill="url(#bg)"/><rect width="684" height="272" fill="url(#glow)"/><g transform="translate(56 76)"><rect width="120" height="120" rx="28" fill="{tile_bg}" stroke="{tile_stroke}" stroke-width="2"/><path d="M51 36C36.64 36 25 47.64 25 62C25 76.36 36.64 88 51 88C61.2 88 70.03 82.13 74.3 73.58" stroke="#00E57A" stroke-width="11" stroke-linecap="round"/><path d="M69 84C83.36 84 95 72.36 95 58C95 43.64 83.36 32 69 32C58.8 32 49.97 37.87 45.7 46.42" stroke="#FFFFFF" stroke-width="11" stroke-linecap="round"/></g><text x="208" y="128" fill="{title_fill}" font-family="-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif" font-size="38" font-weight="700" letter-spacing="-0.5">PrismGate</text><rect x="208" y="148" width="128" height="34" rx="17" fill="{pill_fill}" stroke="{pill_stroke}" stroke-width="1.5"/><text x="272" y="170" text-anchor="middle" fill="{pill_text}" font-family="ui-monospace,SFMono-Regular,Consolas,monospace" font-size="18" font-weight="600">v{escaped_version}</text><text x="352" y="171" fill="{subtitle_fill}" font-family="-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif" font-size="19" font-weight="500">{escaped_subtitle}</text></svg>"##
    );
    format!(
        "data:image/svg+xml;base64,{}",
        STANDARD.encode(svg.as_bytes())
    )
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn ad_to_json(ad: &InAppAd) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("id".into(), Value::String(ad.id.clone()));
    if let Some(header) = &ad.header {
        map.insert(
            "header".into(),
            json!({
                "bannerUrl": header.banner_url,
                "bannerUrlLight": header.banner_url_light,
                "bannerUrlDark": header.banner_url_dark,
            }),
        );
    }
    if let Some(content) = &ad.content {
        map.insert(
            "content".into(),
            json!({
                "tag": content.tag,
                "title": content.title,
                "sections": content.sections.iter().map(|s| json!({
                    "iconSvg": s.icon_svg,
                    "title": s.title,
                    "description": s.description,
                })).collect::<Vec<_>>(),
                "centerTitle": content.center_title,
            }),
        );
    }
    map.insert(
        "buttons".into(),
        Value::Array(
            ad.buttons
                .iter()
                .map(|button| {
                    let mut item = serde_json::Map::new();
                    item.insert("text".into(), Value::String(button.text.clone()));
                    item.insert(
                        "buttonType".into(),
                        Value::String(
                            match button.button_type {
                                BUTTON_TYPE_PRIMARY => "BUTTON_TYPE_PRIMARY",
                                _ => "BUTTON_TYPE_SECONDARY",
                            }
                            .into(),
                        ),
                    );
                    if let Some(ad_button::Action::ExternalUrl(url)) = &button.action {
                        item.insert("externalUrl".into(), Value::String(url.clone()));
                    }
                    Value::Object(item)
                })
                .collect(),
        ),
    );
    map.insert(
        "displayMode".into(),
        Value::String("DISPLAY_MODE_TOAST".into()),
    );
    if let Some(variant) = &ad.analytics_variant {
        map.insert("analyticsVariant".into(), Value::String(variant.clone()));
    }
    map.insert(
        "targetSurfaces".into(),
        json!(["CLIENT_SURFACE_EDITOR", "CLIENT_SURFACE_GLASS"]),
    );
    if let Some(ignore_seen) = ad.ignore_seen {
        map.insert("ignoreSeen".into(), Value::Bool(ignore_seen));
    }
    Value::Object(map)
}

fn decode_mark_ad_id(headers: &HeaderMap, body: &Bytes) -> Option<String> {
    if is_json_content_type(headers) {
        let value: Value = serde_json::from_slice(body).ok()?;
        return value
            .get("adId")
            .or_else(|| value.get("ad_id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    let decoded: MarkAdAsSeenRequest = connect::decode_unary(body).ok()?;
    (!decoded.ad_id.is_empty()).then_some(decoded.ad_id)
}

fn empty_ack_response(headers: &HeaderMap) -> Result<Response<Body>> {
    if is_json_content_type(headers) {
        return build_response("application/json", Bytes::from_static(b"{}"), false);
    }
    let framed = is_connect_proto(headers);
    let body = if framed {
        let frame = connect::encode_message(&MarkAdAsSeenResponse {})?;
        let end = connect::encode_end_stream();
        let mut combined = Vec::with_capacity(frame.len() + end.len());
        combined.extend_from_slice(&frame);
        combined.extend_from_slice(&end);
        Bytes::from(combined)
    } else {
        Bytes::new()
    };
    let content_type = if framed {
        "application/connect+proto"
    } else {
        "application/proto"
    };
    build_response(content_type, body, framed)
}

fn build_response(content_type: &'static str, body: Bytes, framed: bool) -> Result<Response<Body>> {
    let length = body.len();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&length.to_string()).expect("valid content length"),
    );
    if framed {
        response
            .headers_mut()
            .insert("connect-protocol-version", HeaderValue::from_static("1"));
    }
    Ok(response)
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("json"))
}

fn is_connect_proto(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| {
            ct.to_ascii_lowercase()
                .starts_with("application/connect+proto")
        })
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
            "cannot decode compressed GetNotices frame: flags={flags}"
        )));
    }
    Ok((true, &body[5..]))
}

fn encode_unary<M: Message>(message: &M, framed: bool) -> Bytes {
    let payload = message.encode_to_vec();
    if !framed {
        return Bytes::from(payload);
    }
    let mut framed_bytes = BytesMut::with_capacity(5 + payload.len());
    framed_bytes.put_u8(0);
    framed_bytes.put_u32(payload.len() as u32);
    framed_bytes.extend_from_slice(&payload);
    framed_bytes.freeze()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn proto_notices_preserves_official_notices_and_injects_modelbridge_toast() {
        let official = GetNoticesResponse {
            notices: vec![InAppNotice {
                id: "official-notice-1".into(),
                severity: 1,
                delivery: 1,
                title: "Official Service Notice".into(),
                body: "Everything is operational.".into(),
                link_label: None,
                link_url: None,
                blocked_plugin_id: None,
            }],
            current_in_app_ad: None,
            is_dev_override: false,
            extension_checks: Vec::new(),
            preserve_extension_checks: true,
            plugin_rules_signature: Some("sig-1".into()),
        };

        for framed in [false, true] {
            let upstream = proxy::BufferedResponse {
                status: StatusCode::OK,
                headers: HeaderMap::new(),
                body: encode_unary(&official, framed),
            };
            let patched =
                patch_proto_notices(upstream, "1.0.22", Some("http://127.0.0.1:61017"), None)
                    .expect("patch proto notices");
            let body = to_bytes(patched.into_body(), 1024 * 1024).await.unwrap();
            let (actual_framed, payload) = unary_payload(&body).unwrap();
            assert_eq!(actual_framed, framed);
            let decoded = GetNoticesResponse::decode(payload).unwrap();
            assert_eq!(decoded.notices.len(), 1);
            assert_eq!(decoded.notices[0].id, "official-notice-1");
            assert_eq!(decoded.plugin_rules_signature.as_deref(), Some("sig-1"));
            let ad = decoded.current_in_app_ad.expect("injected ad");
            assert_eq!(ad.id, "prismgate-welcome-v1.0.22");
            assert_eq!(ad.display_mode, DISPLAY_MODE_TOAST);
            assert_eq!(
                ad.target_surfaces,
                vec![CLIENT_SURFACE_EDITOR, CLIENT_SURFACE_GLASS]
            );
            assert_eq!(ad.content.as_ref().unwrap().title, "PrismGate v1.0.22");
            assert!(ad
                .header
                .as_ref()
                .unwrap()
                .banner_url_dark
                .as_deref()
                .unwrap()
                .starts_with("data:image/svg+xml;base64,"));
        }
    }

    #[tokio::test]
    async fn proto_notices_shows_update_notification_when_newer_version_available() {
        let update = AvailableAppUpdate {
            current_version: "1.0.22".into(),
            latest_version: "1.0.23".into(),
            notes: Some("New features".into()),
            release_url: "https://github.com/tlkppm/ModelBridge/releases/latest".into(),
        };
        let response = local_notices_response("1.0.22", None, Some(&update), true, false).unwrap();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["currentInAppAd"]["id"], "prismgate-update-v1.0.23");
        assert_eq!(
            value["currentInAppAd"]["content"]["title"],
            "PrismGate v1.0.23 新版本可用"
        );
        assert_eq!(
            value["currentInAppAd"]["buttons"][1]["externalUrl"],
            "https://github.com/tlkppm/ModelBridge/releases/latest"
        );
    }

    #[tokio::test]
    async fn proto_notices_preserves_existing_official_in_app_ad_while_prepending_prismgate() {
        let official = GetNoticesResponse {
            notices: Vec::new(),
            current_in_app_ad: Some(InAppAd {
                id: "official-ad-1".into(),
                header: None,
                content: Some(AdContent {
                    tag: Some("NEW".into()),
                    title: "Official Announcement".into(),
                    sections: vec![AdSection {
                        icon_svg: "sparkle".into(),
                        title: "Official Feature".into(),
                        description: "Details from upstream".into(),
                        is_beta: None,
                    }],
                    center_title: None,
                }),
                buttons: Vec::new(),
                force_dark_close_button: None,
                display_mode: DISPLAY_MODE_TOAST,
                analytics_variant: None,
                modal_display_config: None,
                target_surfaces: vec![CLIENT_SURFACE_EDITOR],
                ignore_seen: None,
            }),
            is_dev_override: false,
            extension_checks: Vec::new(),
            preserve_extension_checks: false,
            plugin_rules_signature: None,
        };
        let upstream = proxy::BufferedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: encode_unary(&official, false),
        };
        let patched = patch_proto_notices(upstream, "1.0.22", None, None).expect("merge");
        let body = to_bytes(patched.into_body(), 1024 * 1024).await.unwrap();
        let decoded = GetNoticesResponse::decode(body.as_ref()).unwrap();
        let ad = decoded.current_in_app_ad.unwrap();
        assert_eq!(ad.id, "official-ad-1");
        assert!(ad.header.is_some());
        let sections = &ad.content.unwrap().sections;
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].title, "PrismGate v1.0.22");
        assert_eq!(sections[1].title, "Official Feature");
    }

    #[tokio::test]
    async fn json_notices_preserves_official_entries_and_adds_prismgate_ad() {
        let upstream = proxy::BufferedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: Bytes::from_static(br#"{"notices":[{"id":"n1","title":"Official"}]}"#),
        };
        let patched = patch_json_notices(upstream, "1.0.22", None, None).expect("patch json");
        let body = to_bytes(patched.into_body(), 1024 * 1024).await.unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["notices"][0]["id"], "n1");
        assert_eq!(value["currentInAppAd"]["id"], "prismgate-welcome-v1.0.22");
        assert_eq!(value["currentInAppAd"]["displayMode"], "DISPLAY_MODE_TOAST");
    }

    #[test]
    fn decode_mark_ad_id_identifies_local_and_official_ids() {
        let local_bytes = Bytes::from(
            MarkAdAsSeenRequest {
                ad_id: "prismgate-welcome-v1.0.22".into(),
                analytics_variant: None,
                for_auth_id: None,
            }
            .encode_to_vec(),
        );
        assert_eq!(
            decode_mark_ad_id(&HeaderMap::new(), &local_bytes).as_deref(),
            Some("prismgate-welcome-v1.0.22")
        );
        let mut json_headers = HeaderMap::new();
        json_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        assert_eq!(
            decode_mark_ad_id(
                &json_headers,
                &Bytes::from_static(br#"{"adId":"official-1"}"#)
            )
            .as_deref(),
            Some("official-1")
        );
    }
}
