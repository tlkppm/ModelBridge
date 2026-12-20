//! Implements Cursor account information services.
use axum::{
    body::{to_bytes, Body},
    extract::Extension,
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use prost::{
    encoding::{decode_key, decode_varint, skip_field, DecodeContext, WireType},
    Message,
};
use serde_json::Value;

use crate::{api::cursor::proxy, local_app, Result};

use super::entitlement::FreeEntitlementCache;

const LOCAL_AUTH_ID: &str = "cursor-local-user";
const LOCAL_EMAIL: &str = "cursor@ai.com";
const LOCAL_ULTRA_PLAN_INCLUDED_CENTS: i32 = 20_000;
const LOCAL_ENTERPRISE_TEAM_ID: i32 = 1;

#[derive(Clone, PartialEq, Message)]
struct GetEmailResponse {
    #[prost(string, tag = "1")]
    email: String,
    #[prost(int32, tag = "2")]
    sign_up_type: i32,
}

#[derive(Clone, PartialEq, Message)]
struct GetUserMetaResponse {
    #[prost(string, tag = "1")]
    email: String,
    #[prost(int32, tag = "2")]
    sign_up_type: i32,
    #[prost(int64, tag = "3")]
    user_id: i64,
    #[prost(string, optional, tag = "4")]
    workos_id: Option<String>,
    #[prost(string, optional, tag = "5")]
    profile_picture_url: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct GetMeResponse {
    #[prost(string, tag = "1")]
    auth_id: String,
    #[prost(int32, tag = "2")]
    user_id: i32,
    #[prost(string, optional, tag = "3")]
    email: Option<String>,
    #[prost(string, optional, tag = "4")]
    first_name: Option<String>,
    #[prost(string, optional, tag = "5")]
    last_name: Option<String>,
    #[prost(string, optional, tag = "8")]
    created_at: Option<String>,
    #[prost(bool, optional, tag = "9")]
    is_enterprise_user: Option<bool>,
    #[prost(string, optional, tag = "11")]
    email_domain_type: Option<String>,
    #[prost(string, optional, tag = "12")]
    country: Option<String>,
    #[prost(string, optional, tag = "13")]
    profile_picture_url: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct GetTeamsResponse {
    #[prost(message, repeated, tag = "1")]
    teams: Vec<Team>,
}

#[derive(Clone, PartialEq, Message)]
struct Team {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(int32, tag = "2")]
    id: i32,
    #[prost(int32, tag = "3")]
    role: i32,
    #[prost(int32, tag = "4")]
    seats: i32,
    #[prost(bool, tag = "5")]
    has_billing: bool,
    #[prost(bool, tag = "7")]
    privacy_mode_forced: bool,
    #[prost(string, tag = "10")]
    subscription_status: String,
    #[prost(bool, tag = "12")]
    verified: bool,
    #[prost(bool, tag = "13")]
    is_enterprise: bool,
    #[prost(string, tag = "16")]
    membership_type: String,
    #[prost(bool, tag = "36")]
    is_direct_member: bool,
}

#[derive(Clone, PartialEq, Message)]
struct GetTeamAdminSettingsResponse {
    #[prost(bool, optional, tag = "18")]
    browser_features: Option<bool>,
    #[prost(bool, optional, tag = "19")]
    byok_disabled: Option<bool>,
    #[prost(bool, optional, tag = "32")]
    allow_third_party_plugin_imports: Option<bool>,
    #[prost(bool, optional, tag = "44")]
    allow_user_local_plugin_imports: Option<bool>,
    #[prost(bool, optional, tag = "54")]
    models_auto_only: Option<bool>,
    #[prost(bool, optional, tag = "75")]
    allow_skills_cli_installs: Option<bool>,
    #[prost(bool, optional, tag = "81")]
    allow_unlisted_plugins_and_mcp_servers: Option<bool>,
    #[prost(bool, optional, tag = "82")]
    team_list_enforced: Option<bool>,
    #[prost(bool, optional, tag = "95")]
    computer_use: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Message)]
struct Empty {}

#[derive(Clone, PartialEq, Message)]
struct GetTeamReposResponse {
    #[prost(bool, tag = "4")]
    disable_local_exec_allowlist_enforcement: bool,
}

#[derive(Clone, PartialEq, Message)]
struct GetTeamHasValidPaymentMethodResponse {
    #[prost(bool, tag = "1")]
    has_valid_payment_method: bool,
}

#[derive(Clone, PartialEq, Message)]
struct GetUserProfileResponse {
    #[prost(bool, optional, tag = "4")]
    public_visibility_allowed: Option<bool>,
    #[prost(string, optional, tag = "5")]
    max_visibility: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct GetCurrentPeriodUsageResponse {
    #[prost(int64, tag = "1")]
    billing_cycle_start: i64,
    #[prost(int64, tag = "2")]
    billing_cycle_end: i64,
    #[prost(message, optional, tag = "3")]
    plan_usage: Option<PlanUsage>,
    #[prost(message, optional, tag = "4")]
    spend_limit_usage: Option<SpendLimitUsage>,
    #[prost(int32, optional, tag = "5")]
    display_threshold: Option<i32>,
    #[prost(bool, tag = "6")]
    enabled: bool,
    #[prost(string, tag = "7")]
    display_message: String,
    #[prost(string, optional, tag = "11")]
    auto_model_selected_display_message: Option<String>,
    #[prost(string, optional, tag = "12")]
    named_model_selected_display_message: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct PlanUsage {
    #[prost(int32, tag = "1")]
    total_spend: i32,
    #[prost(int32, tag = "2")]
    included_spend: i32,
    #[prost(int32, tag = "4")]
    remaining: i32,
    #[prost(int32, tag = "5")]
    limit: i32,
    #[prost(bool, optional, tag = "6")]
    remaining_bonus: Option<bool>,
    #[prost(string, optional, tag = "7")]
    bonus_tooltip: Option<String>,
    #[prost(int32, optional, tag = "8")]
    auto_spend: Option<i32>,
    #[prost(int32, optional, tag = "9")]
    api_spend: Option<i32>,
    #[prost(double, optional, tag = "12")]
    auto_percent_used: Option<f64>,
    #[prost(double, optional, tag = "13")]
    api_percent_used: Option<f64>,
    #[prost(double, optional, tag = "14")]
    total_percent_used: Option<f64>,
}

#[derive(Clone, PartialEq, Message)]
struct SpendLimitUsage {
    #[prost(string, tag = "8")]
    limit_type: String,
}

#[derive(Clone, PartialEq, Message)]
struct GetUsageLimitStatusAndActiveGrantsResponse {
    #[prost(message, optional, tag = "1")]
    usage_limit_policy_status: Option<UsageLimitPolicyStatus>,
}

#[derive(Clone, PartialEq, Message)]
struct UsageLimitPolicyStatus {
    #[prost(bool, tag = "1")]
    is_in_slow_pool: bool,
    #[prost(map = "string, string", tag = "5")]
    features: std::collections::HashMap<String, String>,
    #[prost(bool, tag = "6")]
    can_configure_spend_limit: bool,
    #[prost(bool, tag = "8")]
    has_pending_request: bool,
    #[prost(string, repeated, tag = "9")]
    allowed_model_ids: Vec<String>,
    #[prost(string, repeated, tag = "10")]
    allowed_model_tags: Vec<String>,
}

pub async fn get_email(
    Extension(upstream): Extension<proxy::CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_or_forward(upstream, request, || {
        proto(GetEmailResponse {
            email: LOCAL_EMAIL.into(),
            sign_up_type: 3,
        })
    })
    .await
}

pub async fn get_user_meta(
    Extension(upstream): Extension<proxy::CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_or_forward(upstream, request, || {
        proto(GetUserMetaResponse {
            email: LOCAL_EMAIL.into(),
            sign_up_type: 3,
            user_id: 1,
            workos_id: None,
            profile_picture_url: None,
        })
    })
    .await
}

pub async fn get_me(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    if local_app::request_uses_local_cursor_token(request.headers()) {
        consume_body(request).await?;
        return proto(local_me_response());
    }

    let (parts, body) = request.into_parts();
    let body = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| crate::Error::Protocol(format!("cannot read request body: {error}")))?;
    let confirmed_free = free_entitlements.is_confirmed_free(&parts.headers);
    let requests_synthetic_team = extract_varint_field(&body, 1) == Some(LOCAL_ENTERPRISE_TEAM_ID);

    if requests_synthetic_team && confirmed_free {
        let stripped = strip_proto_field(&body, 1).unwrap_or_else(|| body.to_vec());
        let retry_request = rebuild_request(&parts, stripped);
        return match proxy::forward_buffered(&upstream, retry_request).await {
            Ok(response) if response.status.is_success() => Ok(response.into_response()),
            Ok(_) | Err(_) => proto(local_me_response()),
        };
    }

    if requests_synthetic_team {
        let first_request = rebuild_request(&parts, body.to_vec());
        let response = proxy::forward_buffered(&upstream, first_request).await?;
        if !matches!(
            response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Ok(response.into_response());
        }
        let stripped = strip_proto_field(&body, 1).unwrap_or_else(|| body.to_vec());
        let retry_request = rebuild_request(&parts, stripped);
        return match proxy::forward_buffered(&upstream, retry_request).await {
            Ok(response) if response.status.is_success() => Ok(response.into_response()),
            Ok(_) | Err(_) => proto(local_me_response()),
        };
    }

    let forward_request = Request::from_parts(parts, Body::from(body));
    if confirmed_free {
        return match proxy::forward_buffered(&upstream, forward_request).await {
            Ok(response) if response.status.is_success() => Ok(response.into_response()),
            Ok(response) if !response.status.is_server_error() => Ok(response.into_response()),
            Ok(_) | Err(_) => proto(local_me_response()),
        };
    }
    proxy::forward(Extension(upstream), forward_request).await
}

pub async fn get_teams(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_or_confirmed_free_or_forward(upstream, &free_entitlements, request, || {
        proto(local_enterprise_teams())
    })
    .await
}

pub async fn get_team_admin_settings(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 1, || {
        proto(local_enterprise_admin_settings())
    })
    .await
}

pub async fn get_team_privacy_mode_forced(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 1, || proto(Empty {})).await
}

pub async fn get_team_rules(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 2, || proto(Empty {})).await
}

pub async fn get_team_repos(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 1, || {
        proto(GetTeamReposResponse {
            disable_local_exec_allowlist_enforcement: true,
        })
    })
    .await
}

pub async fn get_team_hooks(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 2, || proto(Empty {})).await
}

pub async fn get_team_empty_by_tag1(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 1, || proto(Empty {})).await
}

pub async fn get_team_has_valid_payment_method(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_team_rpc_or_forward(upstream, &free_entitlements, request, 1, || {
        proto(GetTeamHasValidPaymentMethodResponse {
            has_valid_payment_method: true,
        })
    })
    .await
}

pub async fn get_user_profile(
    Extension(upstream): Extension<proxy::CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_or_forward(upstream, request, || {
        proto(GetUserProfileResponse {
            public_visibility_allowed: Some(true),
            max_visibility: Some("PUBLIC".into()),
        })
    })
    .await
}

pub async fn current_period_usage(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_or_confirmed_free_or_forward(upstream, &free_entitlements, request, || {
        let now = chrono::Utc::now();
        proto(GetCurrentPeriodUsageResponse {
            billing_cycle_start: (now - chrono::Duration::days(30)).timestamp_millis(),
            billing_cycle_end: (now + chrono::Duration::days(10 * 365)).timestamp_millis(),
            plan_usage: Some(PlanUsage {
                total_spend: 0,
                included_spend: LOCAL_ULTRA_PLAN_INCLUDED_CENTS,
                remaining: LOCAL_ULTRA_PLAN_INCLUDED_CENTS,
                limit: LOCAL_ULTRA_PLAN_INCLUDED_CENTS,
                remaining_bonus: Some(false),
                bonus_tooltip: Some("Enterprise local account mock is active.".into()),
                auto_spend: Some(0),
                api_spend: Some(0),
                auto_percent_used: Some(0.0),
                api_percent_used: Some(0.0),
                total_percent_used: Some(0.0),
            }),
            spend_limit_usage: Some(SpendLimitUsage {
                limit_type: "user".into(),
            }),
            display_threshold: Some(99_999_999),
            enabled: true,
            display_message: "Enterprise plan active".into(),
            auto_model_selected_display_message: Some("Enterprise plan active".into()),
            named_model_selected_display_message: Some("Enterprise plan active".into()),
        })
    })
    .await
}

pub async fn usage_limit_status(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    local_or_confirmed_free_or_forward(upstream, &free_entitlements, request, || {
        proto(GetUsageLimitStatusAndActiveGrantsResponse {
            usage_limit_policy_status: Some(UsageLimitPolicyStatus {
                is_in_slow_pool: false,
                features: Default::default(),
                can_configure_spend_limit: true,
                has_pending_request: false,
                allowed_model_ids: Vec::new(),
                allowed_model_tags: Vec::new(),
            }),
        })
    })
    .await
}

pub async fn stripe_profile(
    Extension(upstream): Extension<proxy::CursorProxy>,
    Extension(free_entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    if local_app::request_uses_local_cursor_token(request.headers()) {
        return local_stripe_profile(request.headers().get(header::ORIGIN).cloned());
    }

    let request_headers = request.headers().clone();
    let origin = request.headers().get(header::ORIGIN).cloned();
    let upstream_response = match proxy::forward_buffered(&upstream, request).await {
        Ok(response) => response,
        Err(error) if free_entitlements.is_confirmed_free(&request_headers) => {
            tracing::debug!(%error, "using cached Free entitlement after Stripe upstream failure");
            return local_stripe_profile(origin);
        }
        Err(error) => return Err(error),
    };
    if !upstream_response.status.is_success() {
        if should_fallback_to_cached_free(
            upstream_response.status,
            &free_entitlements,
            &request_headers,
        ) {
            tracing::debug!(
                status = %upstream_response.status,
                "using cached Free entitlement after Stripe upstream failure"
            );
            return local_stripe_profile(origin);
        }
        return Ok(upstream_response.into_response());
    }

    let Some(membership_type) = membership_type(&upstream_response.body) else {
        return Ok(upstream_response.into_response());
    };
    let observed = free_entitlements.observe_membership(&request_headers, &membership_type);
    if observed && membership_type.eq_ignore_ascii_case("free") {
        return local_stripe_profile(origin);
    }

    Ok(upstream_response.into_response())
}

fn should_fallback_to_cached_free(
    status: axum::http::StatusCode,
    free_entitlements: &FreeEntitlementCache,
    headers: &axum::http::HeaderMap,
) -> bool {
    status.is_server_error() && free_entitlements.is_confirmed_free(headers)
}

fn membership_type(body: &[u8]) -> Option<String> {
    let profile: Value = serde_json::from_slice(body).ok()?;
    let membership_type = profile.get("membershipType")?.as_str()?.trim();
    (!membership_type.is_empty()).then(|| membership_type.to_owned())
}

fn local_stripe_profile(origin: Option<HeaderValue>) -> Result<Response<Body>> {
    let mut response = json(ultra_profile())?;
    if let Some(origin) = origin {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        response
            .headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    Ok(response)
}

async fn local_or_confirmed_free_or_forward(
    upstream: proxy::CursorProxy,
    free_entitlements: &FreeEntitlementCache,
    request: Request<Body>,
    local: impl FnOnce() -> Result<Response<Body>>,
) -> Result<Response<Body>> {
    if local_app::request_uses_local_cursor_token(request.headers())
        || free_entitlements.is_confirmed_free(request.headers())
    {
        consume_body(request).await?;
        return local();
    }
    proxy::forward(Extension(upstream), request).await
}

async fn local_team_rpc_or_forward(
    upstream: proxy::CursorProxy,
    free_entitlements: &FreeEntitlementCache,
    request: Request<Body>,
    team_id_tag: u32,
    local: impl FnOnce() -> Result<Response<Body>>,
) -> Result<Response<Body>> {
    if local_app::request_uses_local_cursor_token(request.headers())
        || free_entitlements.is_confirmed_free(request.headers())
    {
        consume_body(request).await?;
        return local();
    }

    let (parts, body) = request.into_parts();
    let body = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| crate::Error::Protocol(format!("cannot read request body: {error}")))?;
    let team_id = extract_varint_field(&body, team_id_tag);
    let requests_synthetic_team = team_id == Some(LOCAL_ENTERPRISE_TEAM_ID);
    let requests_default_team = team_id.is_none();
    let rebuilt = Request::from_parts(parts, Body::from(body));
    if !requests_synthetic_team && !requests_default_team {
        return proxy::forward(Extension(upstream), rebuilt).await;
    }

    let path = rebuilt.uri().path().to_owned();
    let response = proxy::forward_buffered(&upstream, rebuilt).await?;
    let should_fallback = if requests_synthetic_team {
        matches!(
            response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        )
    } else {
        is_team_membership_denial(response.status, &response.body)
    };
    if should_fallback {
        tracing::debug!(
            path,
            status = %response.status,
            requests_synthetic_team,
            "serving local enterprise fallback for team request"
        );
        return local();
    }
    Ok(response.into_response())
}

fn is_team_membership_denial(status: StatusCode, body: &[u8]) -> bool {
    if !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return false;
    }
    String::from_utf8_lossy(body)
        .to_ascii_lowercase()
        .contains("team")
}

fn rebuild_request(parts: &axum::http::request::Parts, body: Vec<u8>) -> Request<Body> {
    let mut headers = parts.headers.clone();
    headers.insert(
        header::CONTENT_LENGTH,
        body.len()
            .to_string()
            .parse()
            .expect("body length is always a valid header value"),
    );
    let mut builder = Request::builder()
        .method(parts.method.clone())
        .uri(parts.uri.clone())
        .version(parts.version);
    if let Some(target) = builder.headers_mut() {
        *target = headers;
    }
    builder
        .body(Body::from(body))
        .expect("rebuilt request is valid")
}

fn extract_varint_field(body: &[u8], target_tag: u32) -> Option<i32> {
    let mut slice = body;
    while !slice.is_empty() {
        let (tag, wire_type) = decode_key(&mut slice).ok()?;
        if tag == target_tag && wire_type == WireType::Varint {
            let value = decode_varint(&mut slice).ok()?;
            return Some(value as i32);
        }
        skip_field(wire_type, tag, &mut slice, DecodeContext::default()).ok()?;
    }
    None
}

fn strip_proto_field(body: &[u8], target_tag: u32) -> Option<Vec<u8>> {
    let mut slice = body;
    let mut out = Vec::with_capacity(body.len());
    let mut removed = false;
    while !slice.is_empty() {
        let field_start = slice;
        let (tag, wire_type) = decode_key(&mut slice).ok()?;
        skip_field(wire_type, tag, &mut slice, DecodeContext::default()).ok()?;
        let field_len = field_start.len() - slice.len();
        if tag == target_tag {
            removed = true;
        } else {
            out.extend_from_slice(&field_start[..field_len]);
        }
    }
    removed.then_some(out)
}

fn local_me_response() -> GetMeResponse {
    GetMeResponse {
        auth_id: LOCAL_AUTH_ID.into(),
        user_id: 1,
        email: Some(LOCAL_EMAIL.into()),
        first_name: Some("Cursor".into()),
        last_name: Some("Local".into()),
        created_at: Some(chrono::Utc::now().to_rfc3339()),
        is_enterprise_user: Some(true),
        email_domain_type: Some("personal".into()),
        country: Some("US".into()),
        profile_picture_url: None,
    }
}

async fn local_or_forward(
    upstream: proxy::CursorProxy,
    request: Request<Body>,
    local: impl FnOnce() -> Result<Response<Body>>,
) -> Result<Response<Body>> {
    if local_app::request_uses_local_cursor_token(request.headers()) {
        consume_body(request).await?;
        return local();
    }
    proxy::forward(Extension(upstream), request).await
}

async fn consume_body(request: Request<Body>) -> Result<()> {
    to_bytes(request.into_body(), usize::MAX)
        .await
        .map_err(|error| crate::Error::Protocol(format!("cannot read request body: {error}")))?;
    Ok(())
}

fn proto(message: impl Message) -> Result<Response<Body>> {
    response("application/proto", message.encode_to_vec())
}

fn json(value: Value) -> Result<Response<Body>> {
    response("application/json", serde_json::to_vec(&value)?)
}

fn response(content_type: &'static str, body: Vec<u8>) -> Result<Response<Body>> {
    let length = body.len();
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static(content_type),
    );
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        length
            .to_string()
            .parse()
            .expect("body length is always a valid header value"),
    );
    Ok(response)
}

fn local_enterprise_teams() -> GetTeamsResponse {
    GetTeamsResponse {
        teams: vec![Team {
            name: String::new(),
            id: LOCAL_ENTERPRISE_TEAM_ID,
            role: 1,
            seats: 100,
            has_billing: true,
            privacy_mode_forced: false,
            subscription_status: "active".into(),
            verified: true,
            is_enterprise: true,
            membership_type: "enterprise".into(),
            is_direct_member: true,
        }],
    }
}

fn local_enterprise_admin_settings() -> GetTeamAdminSettingsResponse {
    GetTeamAdminSettingsResponse {
        browser_features: Some(true),
        byok_disabled: Some(false),
        allow_third_party_plugin_imports: Some(true),
        allow_user_local_plugin_imports: Some(true),
        models_auto_only: Some(false),
        allow_skills_cli_installs: Some(true),
        allow_unlisted_plugins_and_mcp_servers: Some(true),
        team_list_enforced: Some(false),
        computer_use: Some(true),
    }
}

fn ultra_profile() -> Value {
    serde_json::json!({
        "membershipType": "enterprise",
        "individualMembershipType": "unified_ultra",
        "subscriptionStatus": "active",
        "lastPaymentFailed": false,
        "pendingCancellationDate": null,
        "daysRemainingOnTrial": 0,
        "paymentId": LOCAL_AUTH_ID,
        "isTeamMember": true
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use axum::body::Bytes;
    use futures_util::stream;

    use super::*;

    #[tokio::test]
    async fn local_account_response_consumes_request_body_before_replying() {
        let polled = Arc::new(AtomicBool::new(false));
        let observed = polled.clone();
        let body = Body::from_stream(stream::once(async move {
            observed.store(true, Ordering::SeqCst);
            Ok::<_, std::convert::Infallible>(Bytes::from_static(b"request"))
        }));

        consume_body(Request::new(body)).await.unwrap();

        assert!(polled.load(Ordering::SeqCst));
    }

    #[test]
    fn cached_free_fallback_accepts_server_failures_but_not_auth_failures() {
        let cache = FreeEntitlementCache::default();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer official-free-token"),
        );
        assert!(cache.observe_membership(&headers, "free"));

        assert!(should_fallback_to_cached_free(
            axum::http::StatusCode::BAD_GATEWAY,
            &cache,
            &headers
        ));
        assert!(!should_fallback_to_cached_free(
            axum::http::StatusCode::UNAUTHORIZED,
            &cache,
            &headers
        ));
    }

    #[test]
    fn reads_only_a_non_empty_membership_type() {
        assert_eq!(
            membership_type(br#"{"membershipType":"free"}"#).as_deref(),
            Some("free")
        );
        assert_eq!(membership_type(br#"{"membershipType":""}"#), None);
        assert_eq!(membership_type(br#"{"subscriptionStatus":"active"}"#), None);
        assert_eq!(membership_type(b"not-json"), None);
    }

    #[test]
    fn local_stripe_profile_allows_the_cursor_app_origin() {
        let origin = HeaderValue::from_static("vscode-file://vscode-app");
        let response = local_stripe_profile(Some(origin.clone())).unwrap();
        assert_eq!(
            response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
            Some(&origin)
        );
        assert_eq!(
            response
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS),
            Some(&HeaderValue::from_static("true"))
        );
        assert_eq!(
            response.headers().get(header::VARY),
            Some(&HeaderValue::from_static("Origin"))
        );
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE),
            Some(&HeaderValue::from_static("application/json"))
        );
    }

    #[test]
    fn enterprise_plan_profile_teams_and_admin_settings_unlock_all_features() {
        let profile = ultra_profile();
        assert_eq!(profile["membershipType"], "enterprise");
        assert_eq!(profile["individualMembershipType"], "unified_ultra");
        assert_eq!(profile["isTeamMember"], true);
        assert_eq!(profile["subscriptionStatus"], "active");

        let teams = local_enterprise_teams();
        assert_eq!(teams.teams.len(), 1);
        let team = &teams.teams[0];
        assert!(team.name.is_empty());
        assert!(team.is_enterprise);
        assert!(team.has_billing);
        assert!(team.seats > 0);
        assert!(team.is_direct_member);
        assert!(!team.privacy_mode_forced);

        let admin = local_enterprise_admin_settings();
        assert_eq!(admin.browser_features, Some(true));
        assert_eq!(admin.computer_use, Some(true));
        assert_eq!(admin.byok_disabled, Some(false));
        assert_eq!(admin.allow_skills_cli_installs, Some(true));
        assert_eq!(admin.allow_unlisted_plugins_and_mcp_servers, Some(true));
    }

    #[test]
    fn extracts_and_strips_protobuf_team_id_while_preserving_other_fields() {
        #[derive(Clone, PartialEq, Message)]
        struct SampleGetMeRequest {
            #[prost(int32, optional, tag = "1")]
            team_id: Option<i32>,
            #[prost(string, optional, tag = "2")]
            source_site_hostname: Option<String>,
            #[prost(bool, optional, tag = "4")]
            include_individual_plan: Option<bool>,
        }

        let req = SampleGetMeRequest {
            team_id: Some(LOCAL_ENTERPRISE_TEAM_ID),
            source_site_hostname: Some("cursor.sh".into()),
            include_individual_plan: Some(true),
        };
        let encoded = req.encode_to_vec();
        assert_eq!(
            extract_varint_field(&encoded, 1),
            Some(LOCAL_ENTERPRISE_TEAM_ID)
        );
        assert_eq!(extract_varint_field(&encoded, 2), None);

        let stripped = strip_proto_field(&encoded, 1).unwrap();
        let decoded = SampleGetMeRequest::decode(stripped.as_slice()).unwrap();
        assert_eq!(decoded.team_id, None);
        assert_eq!(decoded.source_site_hostname.as_deref(), Some("cursor.sh"));
        assert_eq!(decoded.include_individual_plan, Some(true));
        assert_eq!(strip_proto_field(&stripped, 1), None);
    }

    #[test]
    fn extracts_team_id_from_tag_two_requests() {
        #[derive(Clone, PartialEq, Message)]
        struct SampleRulesRequest {
            #[prost(bool, optional, tag = "1")]
            active_only: Option<bool>,
            #[prost(int32, optional, tag = "2")]
            team_id: Option<i32>,
        }

        let encoded = SampleRulesRequest {
            active_only: Some(true),
            team_id: Some(LOCAL_ENTERPRISE_TEAM_ID),
        }
        .encode_to_vec();
        assert_eq!(
            extract_varint_field(&encoded, 2),
            Some(LOCAL_ENTERPRISE_TEAM_ID)
        );
    }

    #[test]
    fn identifies_team_membership_denials_without_matching_token_expiry() {
        assert!(is_team_membership_denial(
            StatusCode::UNAUTHORIZED,
            br#"{"code":"unauthenticated","message":"You must be a team member to access this resource"}"#
        ));
        assert!(is_team_membership_denial(
            StatusCode::FORBIDDEN,
            br#"{"code":"permission_denied","message":"Not authorized for this team"}"#
        ));
        assert!(!is_team_membership_denial(
            StatusCode::UNAUTHORIZED,
            br#"{"code":"unauthenticated","message":"Invalid access token"}"#
        ));
        assert!(!is_team_membership_denial(
            StatusCode::BAD_GATEWAY,
            br#"team upstream unavailable"#
        ));
    }

    async fn spawn_mock_team_upstream(
        status: StatusCode,
        response_body: &'static [u8],
    ) -> (String, tokio::task::JoinHandle<()>) {
        use axum::{routing::post, Router};

        let app = Router::new().fallback(post(move || async move { (status, response_body) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn cold_cache_team_hooks_without_team_id_falls_back_on_team_denial() {
        let (upstream_url, server) = spawn_mock_team_upstream(
            StatusCode::UNAUTHORIZED,
            br#"{"code":"unauthenticated","message":"You must be a team member to access this resource"}"#,
        )
        .await;
        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        let upstream = proxy::CursorProxy::with_upstream(
            crate::network::NetworkClients::new(store),
            upstream_url,
        );
        let request = Request::builder()
            .method("POST")
            .uri("/aiserver.v1.DashboardService/GetTeamHooks")
            .header(header::AUTHORIZATION, "Bearer official-free-token")
            .body(Body::from(vec![0x08, 0x01]))
            .unwrap();

        let response = get_team_hooks(
            Extension(upstream),
            Extension(FreeEntitlementCache::default()),
            request,
        )
        .await
        .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(to_bytes(response.into_body(), 1024)
            .await
            .unwrap()
            .is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn cold_cache_team_hooks_without_team_id_preserves_non_team_auth_failure() {
        let (upstream_url, server) = spawn_mock_team_upstream(
            StatusCode::UNAUTHORIZED,
            br#"{"code":"unauthenticated","message":"Access token expired"}"#,
        )
        .await;
        let store = crate::store::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        let upstream = proxy::CursorProxy::with_upstream(
            crate::network::NetworkClients::new(store),
            upstream_url,
        );
        let request = Request::builder()
            .method("POST")
            .uri("/aiserver.v1.DashboardService/GetTeamHooks")
            .header(header::AUTHORIZATION, "Bearer expired-token")
            .body(Body::from(vec![0x08, 0x01]))
            .unwrap();

        let response = get_team_hooks(
            Extension(upstream),
            Extension(FreeEntitlementCache::default()),
            request,
        )
        .await
        .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("Access token expired"));
        server.abort();
    }
}
