use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{Extension, State},
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use bytes::{BufMut, BytesMut};
use chrono::{Datelike, TimeZone, Utc};
use prost::{
    encoding::{
        decode_key, decode_varint, encode_key, encode_varint, skip_field, DecodeContext, WireType,
    },
    Message,
};
use serde::Serialize;

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    cursor::{
        services::{
            entitlement::FreeEntitlementCache,
            provider_quotas::{ProviderQuotaService, QuotaReport},
        },
        transport::TransportRegistry,
    },
    local_app,
    model::{OfficialModelPrice, OfficialPricingCatalog},
    store::{Store, TokenPricingSettings},
    Error, Result,
};

pub const GET_PLAN_INFO_PATH: &str = "/aiserver.v1.DashboardService/GetPlanInfo";
pub const GET_CURRENT_PERIOD_USAGE_PATH: &str =
    "/aiserver.v1.DashboardService/GetCurrentPeriodUsage";
pub const GET_MONTHLY_BILLING_CYCLE_PATH: &str =
    "/aiserver.v1.DashboardService/GetMonthlyBillingCycle";
pub const GET_AGGREGATED_USAGE_EVENTS_PATH: &str =
    "/aiserver.v1.DashboardService/GetAggregatedUsageEvents";
pub const GET_DAILY_SPEND_BY_CATEGORY_PATH: &str =
    "/aiserver.v1.DashboardService/GetDailySpendByCategory";

const PERIOD_MONTHLY: i32 = 1;

#[derive(Clone, Debug, Serialize)]
pub struct ModelUsageBreakdownItem {
    pub model: String,
    pub model_id: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub total_tokens: i64,
    pub share_percent: f64,
    pub cost_usd: f64,
    pub unit_price: OfficialModelPrice,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelUsageBreakdownReport {
    pub period_start_ms: i64,
    pub period_end_ms: i64,
    pub total_calls: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub models: Vec<ModelUsageBreakdownItem>,
}

#[derive(Clone, PartialEq, Message)]
struct GetPlanInfoResponse {
    #[prost(message, optional, tag = "1")]
    plan_info: Option<PlanInfo>,
    #[prost(bool, tag = "3")]
    is_merged: bool,
}

#[derive(Clone, PartialEq, Message)]
struct PlanInfo {
    #[prost(string, tag = "1")]
    plan_name: String,
    #[prost(int32, tag = "2")]
    included_amount_cents: i32,
    #[prost(string, optional, tag = "3")]
    price: Option<String>,
    #[prost(int64, optional, tag = "4")]
    billing_cycle_end: Option<i64>,
    #[prost(int32, tag = "5")]
    plan_owner: i32,
    #[prost(int32, tag = "6")]
    included_usage_period: i32,
    #[prost(int64, optional, tag = "7")]
    included_usage_resets_at: Option<i64>,
    #[prost(int64, optional, tag = "8")]
    cancels_at: Option<i64>,
    #[prost(int64, optional, tag = "9")]
    trial_ends_at: Option<i64>,
    #[prost(int64, optional, tag = "10")]
    grok_bot_trial_ends_at: Option<i64>,
    #[prost(int32, tag = "11")]
    standing: i32,
    #[prost(int64, optional, tag = "12")]
    renews_at: Option<i64>,
    #[prost(int64, optional, tag = "13")]
    restore_by: Option<i64>,
    #[prost(int64, optional, tag = "14")]
    payment_due_by: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct GetCurrentPeriodUsageResponse {
    #[prost(int64, tag = "1")]
    billing_cycle_start: i64,
    #[prost(int64, tag = "2")]
    billing_cycle_end: i64,
    #[prost(message, optional, tag = "3")]
    plan_usage: Option<PlanUsage>,
    #[prost(bool, tag = "6")]
    enabled: bool,
    #[prost(string, tag = "7")]
    display_message: String,
}

#[derive(Clone, PartialEq, Message)]
struct PlanUsage {
    #[prost(int32, tag = "1")]
    total_spend: i32,
    #[prost(int32, tag = "2")]
    included_spend: i32,
    #[prost(int32, tag = "3")]
    bonus_spend: i32,
    #[prost(int32, tag = "4")]
    remaining: i32,
    #[prost(int32, tag = "5")]
    limit: i32,
    #[prost(string, optional, tag = "7")]
    bonus_tooltip: Option<String>,
    #[prost(double, optional, tag = "12")]
    auto_percent_used: Option<f64>,
    #[prost(double, optional, tag = "13")]
    api_percent_used: Option<f64>,
    #[prost(double, optional, tag = "14")]
    total_percent_used: Option<f64>,
}

#[derive(Clone, PartialEq, Message)]
struct GetMonthlyBillingCycleResponse {
    #[prost(int64, tag = "1")]
    start_date_epoch_millis: i64,
    #[prost(int64, tag = "2")]
    end_date_epoch_millis: i64,
}

#[derive(Clone, PartialEq, Message)]
struct GetAggregatedUsageEventsRequest {
    #[prost(int32, optional, tag = "1")]
    team_id: Option<i32>,
    #[prost(int64, optional, tag = "2")]
    start_date: Option<i64>,
    #[prost(int64, optional, tag = "3")]
    end_date: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct GetAggregatedUsageEventsResponse {
    #[prost(message, repeated, tag = "1")]
    aggregations: Vec<ModelUsageAggregation>,
    #[prost(int64, tag = "2")]
    total_input_tokens: i64,
    #[prost(int64, tag = "3")]
    total_output_tokens: i64,
    #[prost(int64, tag = "4")]
    total_cache_write_tokens: i64,
    #[prost(int64, tag = "5")]
    total_cache_read_tokens: i64,
    #[prost(double, tag = "6")]
    total_cost_cents: f64,
    #[prost(double, tag = "7")]
    percent_of_burst_used: f64,
    #[prost(int64, optional, tag = "9")]
    start_date: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelUsageAggregation {
    #[prost(string, tag = "1")]
    model_intent: String,
    #[prost(int64, tag = "2")]
    input_tokens: i64,
    #[prost(int64, tag = "3")]
    output_tokens: i64,
    #[prost(int64, tag = "4")]
    cache_write_tokens: i64,
    #[prost(int64, tag = "5")]
    cache_read_tokens: i64,
    #[prost(double, tag = "6")]
    total_cents: f64,
}

#[derive(Clone, PartialEq, Message)]
struct GetDailySpendByCategoryRequest {
    #[prost(int32, optional, tag = "1")]
    team_id: Option<i32>,
    #[prost(int64, optional, tag = "3")]
    period_start_ms: Option<i64>,
    #[prost(int64, optional, tag = "4")]
    period_end_ms: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct DailySpendByCategory {
    #[prost(int64, tag = "1")]
    day: i64,
    #[prost(string, tag = "2")]
    category: String,
    #[prost(int32, tag = "3")]
    spend_cents: i32,
    #[prost(int64, tag = "4")]
    total_tokens: i64,
}

#[derive(Clone, PartialEq, Message)]
struct GetDailySpendByCategoryResponse {
    #[prost(message, repeated, tag = "1")]
    daily_spend: Vec<DailySpendByCategory>,
    #[prost(string, repeated, tag = "2")]
    categories: Vec<String>,
    #[prost(int32, optional, tag = "3")]
    effective_limit_cents: Option<i32>,
}

pub async fn get_plan_info(
    Extension(proxy): Extension<CursorProxy>,
    Extension(entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let framed = is_connect_proto(request.headers());
    let local = local_app::request_uses_local_cursor_token(request.headers());
    let confirmed_free = entitlements.is_confirmed_free(request.headers());

    if local {
        let _ = to_bytes(request.into_body(), usize::MAX).await;
        let payload = build_local_plan_info().encode_to_vec();
        return Ok(proto_response(payload, framed));
    }

    match proxy::forward_buffered(&proxy, request).await {
        Ok(upstream) if upstream.status.is_success() => {
            match patch_plan_info_response(upstream, confirmed_free) {
                Ok(response) => Ok(response),
                Err(error) => {
                    tracing::warn!(%error, "could not patch upstream GetPlanInfo; serving local Enterprise plan info");
                    Ok(proto_response(
                        build_local_plan_info().encode_to_vec(),
                        framed,
                    ))
                }
            }
        }
        Ok(upstream) if confirmed_free => {
            let _ = upstream;
            Ok(proto_response(
                build_local_plan_info().encode_to_vec(),
                framed,
            ))
        }
        Ok(upstream) => Ok(upstream.into_response()),
        Err(error) => {
            tracing::debug!(%error, "Cursor GetPlanInfo upstream unavailable; serving local Enterprise plan info");
            Ok(proto_response(
                build_local_plan_info().encode_to_vec(),
                framed,
            ))
        }
    }
}

pub async fn current_period_usage(
    Extension(proxy): Extension<CursorProxy>,
    Extension(entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let framed = is_connect_proto(request.headers());
    let local = local_app::request_uses_local_cursor_token(request.headers());
    let confirmed_free = entitlements.is_confirmed_free(request.headers());

    if local {
        let _ = to_bytes(request.into_body(), usize::MAX).await;
        return Ok(proto_response(
            build_local_current_period_usage().encode_to_vec(),
            framed,
        ));
    }

    match proxy::forward_buffered(&proxy, request).await {
        Ok(upstream) if upstream.status.is_success() => Ok(upstream.into_response()),
        Ok(upstream) if confirmed_free => {
            let _ = upstream;
            Ok(proto_response(
                build_local_current_period_usage().encode_to_vec(),
                framed,
            ))
        }
        Ok(upstream) => Ok(upstream.into_response()),
        Err(error) => {
            tracing::debug!(%error, "Cursor GetCurrentPeriodUsage upstream unavailable; serving local usage");
            Ok(proto_response(
                build_local_current_period_usage().encode_to_vec(),
                framed,
            ))
        }
    }
}

pub async fn get_monthly_billing_cycle(
    Extension(proxy): Extension<CursorProxy>,
    Extension(entitlements): Extension<FreeEntitlementCache>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let framed = is_connect_proto(request.headers());
    if local_app::request_uses_local_cursor_token(request.headers())
        || entitlements.is_confirmed_free(request.headers())
    {
        let _ = to_bytes(request.into_body(), usize::MAX).await;
        let (start_ms, end_ms) = current_month_bounds_ms();
        let message = GetMonthlyBillingCycleResponse {
            start_date_epoch_millis: start_ms,
            end_date_epoch_millis: end_ms,
        };
        return Ok(proto_response(message.encode_to_vec(), framed));
    }
    match proxy::forward_buffered(&proxy, request).await {
        Ok(upstream) if upstream.status.is_success() => Ok(upstream.into_response()),
        _ => {
            let (start_ms, end_ms) = current_month_bounds_ms();
            let message = GetMonthlyBillingCycleResponse {
                start_date_epoch_millis: start_ms,
                end_date_epoch_millis: end_ms,
            };
            Ok(proto_response(message.encode_to_vec(), framed))
        }
    }
}

pub async fn get_aggregated_usage_events(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    Extension(entitlements): Extension<FreeEntitlementCache>,
    Extension(quotas): Extension<ProviderQuotaService>,
    Extension(pricing_catalog): Extension<OfficialPricingCatalog>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let framed = is_connect_proto(request.headers());
    let use_local = local_app::request_uses_local_cursor_token(request.headers())
        || entitlements.is_confirmed_free(request.headers());

    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, 2 * 1024 * 1024)
        .await
        .map_err(|error| Error::Protocol(error.to_string()))?;
    let parsed_req = decode_unary::<GetAggregatedUsageEventsRequest>(&bytes).unwrap_or_default();

    if use_local || parsed_req.team_id == Some(1) {
        let quota_report = quotas.report().await;
        let response = build_local_aggregated_usage(
            registry.store(),
            &pricing_catalog,
            parsed_req.start_date,
            parsed_req.end_date,
            &quota_report,
        )
        .await?;
        return Ok(proto_response(response.encode_to_vec(), framed));
    }

    let rebuilt = Request::from_parts(parts, Body::from(bytes));
    match proxy::forward_buffered(&proxy, rebuilt).await {
        Ok(upstream) if upstream.status.is_success() => Ok(upstream.into_response()),
        _ => {
            let quota_report = quotas.report().await;
            let response = build_local_aggregated_usage(
                registry.store(),
                &pricing_catalog,
                parsed_req.start_date,
                parsed_req.end_date,
                &quota_report,
            )
            .await?;
            Ok(proto_response(response.encode_to_vec(), framed))
        }
    }
}

pub async fn get_daily_spend_by_category(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    Extension(entitlements): Extension<FreeEntitlementCache>,
    Extension(quotas): Extension<ProviderQuotaService>,
    Extension(pricing_catalog): Extension<OfficialPricingCatalog>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let framed = is_connect_proto(request.headers());
    let use_local = local_app::request_uses_local_cursor_token(request.headers())
        || entitlements.is_confirmed_free(request.headers());

    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, 2 * 1024 * 1024)
        .await
        .map_err(|error| Error::Protocol(error.to_string()))?;
    let parsed_req = decode_unary::<GetDailySpendByCategoryRequest>(&bytes).unwrap_or_default();

    if use_local || parsed_req.team_id == Some(1) {
        let quota_report = quotas.report().await;
        let response = build_local_daily_spend(
            registry.store(),
            &pricing_catalog,
            parsed_req.period_start_ms,
            parsed_req.period_end_ms,
            &quota_report,
        )
        .await?;
        return Ok(proto_response(response.encode_to_vec(), framed));
    }

    let rebuilt = Request::from_parts(parts, Body::from(bytes));
    match proxy::forward_buffered(&proxy, rebuilt).await {
        Ok(upstream) if upstream.status.is_success() => Ok(upstream.into_response()),
        _ => {
            let quota_report = quotas.report().await;
            let response = build_local_daily_spend(
                registry.store(),
                &pricing_catalog,
                parsed_req.period_start_ms,
                parsed_req.period_end_ms,
                &quota_report,
            )
            .await?;
            Ok(proto_response(response.encode_to_vec(), framed))
        }
    }
}

pub async fn collect_model_usage_breakdown(
    store: &Store,
    pricing_catalog: &OfficialPricingCatalog,
) -> Result<ModelUsageBreakdownReport> {
    let (start_ms, end_ms) = current_month_bounds_ms();
    let fallback = store.pricing_settings().await.unwrap_or_default();
    let rows = store.model_usage_summary_between(start_ms, end_ms).await?;

    let mut total_calls = 0_i64;
    let mut total_tokens = 0_i64;
    let mut total_cost_usd = 0.0_f64;
    let mut raw_items = Vec::with_capacity(rows.len());

    for row in rows {
        let price = resolve_row_price(pricing_catalog, &row.model_id, &row.model_label, &fallback);
        let fresh_input =
            (row.input_tokens - row.cache_read_tokens - row.cache_write_tokens).max(0);
        let cost_usd = price.estimate_cost_usd(
            fresh_input,
            row.output_tokens,
            row.cache_read_tokens,
            row.cache_write_tokens,
        );
        let row_tokens = row.input_tokens.max(0) + row.output_tokens.max(0);
        total_calls += row.call_count;
        total_tokens += row_tokens;
        total_cost_usd += cost_usd;
        raw_items.push((row, row_tokens, cost_usd, price));
    }

    raw_items.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
    });

    let models = raw_items
        .into_iter()
        .map(|(row, row_tokens, cost_usd, unit_price)| {
            let share_percent = if total_cost_usd > 0.0 {
                (cost_usd / total_cost_usd * 100.0).clamp(0.0, 100.0)
            } else if total_tokens > 0 {
                (row_tokens as f64 / total_tokens as f64 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            ModelUsageBreakdownItem {
                model: row.model_label,
                model_id: row.model_id,
                calls: row.call_count,
                input_tokens: row.input_tokens,
                output_tokens: row.output_tokens,
                cache_read_tokens: row.cache_read_tokens,
                cache_write_tokens: row.cache_write_tokens,
                total_tokens: row_tokens,
                share_percent: (share_percent * 10.0).round() / 10.0,
                cost_usd: (cost_usd * 10000.0).round() / 10000.0,
                unit_price,
            }
        })
        .collect();

    Ok(ModelUsageBreakdownReport {
        period_start_ms: start_ms,
        period_end_ms: end_ms,
        total_calls,
        total_tokens,
        total_cost_usd: (total_cost_usd * 100.0).round() / 100.0,
        models,
    })
}

fn resolve_row_price(
    catalog: &OfficialPricingCatalog,
    model_id: &str,
    model_label: &str,
    fallback: &TokenPricingSettings,
) -> OfficialModelPrice {
    if !model_id.trim().is_empty() {
        let by_id = catalog.resolve(model_id, fallback);
        if by_id != OfficialModelPrice::from_fallback(fallback) {
            return by_id;
        }
    }
    catalog.resolve(model_label, fallback)
}

fn build_local_plan_info() -> GetPlanInfoResponse {
    let (_, end_ms) = current_month_bounds_ms();
    GetPlanInfoResponse {
        plan_info: Some(PlanInfo {
            plan_name: "Enterprise".into(),
            included_amount_cents: 0,
            price: None,
            billing_cycle_end: Some(end_ms),
            plan_owner: 1,
            included_usage_period: PERIOD_MONTHLY,
            included_usage_resets_at: Some(end_ms),
            cancels_at: None,
            trial_ends_at: None,
            grok_bot_trial_ends_at: None,
            standing: 0,
            renews_at: Some(end_ms),
            restore_by: None,
            payment_due_by: None,
        }),
        is_merged: false,
    }
}

fn patch_plan_info_response(
    upstream: proxy::BufferedResponse,
    promote_enterprise: bool,
) -> Result<Response<Body>> {
    let (framed, payload) = unary_payload(&upstream.body)?;
    let patched = rewrite_plan_info_payload(payload, promote_enterprise)?;
    Ok(upstream.with_body(encode_framed(framed, &patched)))
}

fn rewrite_plan_info_payload(payload: &[u8], promote_enterprise: bool) -> Result<Vec<u8>> {
    let mut cursor = payload;
    let mut out = Vec::with_capacity(payload.len() + 64);
    let mut saw_plan_info = false;

    while !cursor.is_empty() {
        let field_start = cursor;
        let (tag, wire_type) = decode_key(&mut cursor)?;
        if tag == 1 && wire_type == WireType::LengthDelimited {
            saw_plan_info = true;
            let len = usize::try_from(decode_varint(&mut cursor)?)
                .map_err(|_| Error::Protocol("PlanInfo length overflow".into()))?;
            if len > cursor.len() {
                return Err(Error::Protocol("truncated PlanInfo message".into()));
            }
            let (entry, rest) = cursor.split_at(len);
            cursor = rest;
            let mut info = PlanInfo::decode(entry)?;
            if promote_enterprise || info.plan_name.trim().is_empty() {
                info.plan_name = "Enterprise".into();
                info.price = None;
            }
            let encoded = info.encode_to_vec();
            encode_key(1, WireType::LengthDelimited, &mut out);
            encode_varint(encoded.len() as u64, &mut out);
            out.extend_from_slice(&encoded);
        } else if tag == 2 {
            skip_field(wire_type, tag, &mut cursor, DecodeContext::default())?;
        } else if tag == 3 && wire_type == WireType::Varint && promote_enterprise {
            skip_field(wire_type, tag, &mut cursor, DecodeContext::default())?;
            encode_key(3, WireType::Varint, &mut out);
            encode_varint(0, &mut out);
        } else {
            skip_field(wire_type, tag, &mut cursor, DecodeContext::default())?;
            let consumed = field_start.len() - cursor.len();
            out.extend_from_slice(&field_start[..consumed]);
        }
    }

    if !saw_plan_info {
        let fallback = build_local_plan_info();
        if let Some(info) = fallback.plan_info {
            let encoded = info.encode_to_vec();
            encode_key(1, WireType::LengthDelimited, &mut out);
            encode_varint(encoded.len() as u64, &mut out);
            out.extend_from_slice(&encoded);
        }
    }

    Ok(out)
}

fn build_local_current_period_usage() -> GetCurrentPeriodUsageResponse {
    let (start_ms, end_ms) = current_month_bounds_ms();
    GetCurrentPeriodUsageResponse {
        billing_cycle_start: start_ms,
        billing_cycle_end: end_ms,
        plan_usage: Some(PlanUsage {
            total_spend: 0,
            included_spend: 0,
            bonus_spend: 0,
            remaining: 0,
            limit: 0,
            bonus_tooltip: None,
            auto_percent_used: Some(0.0),
            api_percent_used: Some(0.0),
            total_percent_used: Some(0.0),
        }),
        enabled: true,
        display_message: String::new(),
    }
}

async fn build_local_aggregated_usage(
    store: &Store,
    pricing_catalog: &OfficialPricingCatalog,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    quota_report: &QuotaReport,
) -> Result<GetAggregatedUsageEventsResponse> {
    let (default_start, default_end) = current_month_bounds_ms();
    let start = start_ms.unwrap_or(default_start);
    let end = end_ms.unwrap_or(default_end);
    let fallback = store.pricing_settings().await.unwrap_or_default();
    let rows = store.model_usage_summary_between(start, end).await?;

    let mut total_input = 0_i64;
    let mut total_output = 0_i64;
    let mut total_cache_read = 0_i64;
    let mut total_cache_write = 0_i64;
    let mut total_cost_cents = 0.0_f64;
    let mut aggregations = Vec::with_capacity(rows.len());

    for row in rows {
        let price = resolve_row_price(pricing_catalog, &row.model_id, &row.model_label, &fallback);
        let fresh_input =
            (row.input_tokens - row.cache_read_tokens - row.cache_write_tokens).max(0);
        let cents = price.estimate_cost_cents(
            fresh_input,
            row.output_tokens,
            row.cache_read_tokens,
            row.cache_write_tokens,
        );
        total_input += row.input_tokens;
        total_output += row.output_tokens;
        total_cache_read += row.cache_read_tokens;
        total_cache_write += row.cache_write_tokens;
        total_cost_cents += cents;
        aggregations.push(ModelUsageAggregation {
            model_intent: row.model_label,
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_write_tokens: row.cache_write_tokens,
            cache_read_tokens: row.cache_read_tokens,
            total_cents: cents,
        });
    }

    if total_cost_cents <= 0.0 && quota_report.total_gateway_spend_cents > 0 {
        total_cost_cents = quota_report.total_gateway_spend_cents as f64;
    }

    Ok(GetAggregatedUsageEventsResponse {
        aggregations,
        total_input_tokens: total_input,
        total_output_tokens: total_output,
        total_cache_write_tokens: total_cache_write,
        total_cache_read_tokens: total_cache_read,
        total_cost_cents,
        percent_of_burst_used: 0.0,
        start_date: Some(start),
    })
}

async fn build_local_daily_spend(
    store: &Store,
    pricing_catalog: &OfficialPricingCatalog,
    period_start_ms: Option<i64>,
    period_end_ms: Option<i64>,
    quota_report: &QuotaReport,
) -> Result<GetDailySpendByCategoryResponse> {
    let (default_start, default_end) = current_month_bounds_ms();
    let start = period_start_ms.unwrap_or(default_start);
    let end = period_end_ms.unwrap_or(default_end);
    let fallback = store.pricing_settings().await.unwrap_or_default();
    let rows = store.daily_model_usage_between(start, end).await?;

    let mut categories = Vec::new();
    let mut daily_spend = Vec::with_capacity(rows.len());
    for row in rows {
        if !categories.contains(&row.category) {
            categories.push(row.category.clone());
        }
        let price = resolve_row_price(pricing_catalog, &row.model_id, &row.category, &fallback);
        let fresh_input =
            (row.input_tokens - row.cache_read_tokens - row.cache_write_tokens).max(0);
        let cents = price
            .estimate_cost_cents(
                fresh_input,
                row.output_tokens,
                row.cache_read_tokens,
                row.cache_write_tokens,
            )
            .round() as i32;
        daily_spend.push(DailySpendByCategory {
            day: row.day_start_ms,
            category: row.category,
            spend_cents: cents,
            total_tokens: row.input_tokens + row.output_tokens,
        });
    }

    let now_ms = Utc::now().timestamp_millis();
    if daily_spend.is_empty()
        && quota_report.total_gateway_spend_cents > 0
        && now_ms >= start
        && now_ms <= end
    {
        let today = Utc::now().date_naive();
        let today_ms = Utc
            .with_ymd_and_hms(today.year(), today.month(), today.day(), 0, 0, 0)
            .single()
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(start);
        let label = "PrismGate".to_owned();
        categories.push(label.clone());
        daily_spend.push(DailySpendByCategory {
            day: today_ms,
            category: label,
            spend_cents: quota_report.total_gateway_spend_cents.min(i32::MAX as i64) as i32,
            total_tokens: 0,
        });
    }

    Ok(GetDailySpendByCategoryResponse {
        daily_spend,
        categories,
        effective_limit_cents: None,
    })
}

fn current_month_bounds_ms() -> (i64, i64) {
    let now = Utc::now();
    let start = Utc
        .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| now.timestamp_millis());
    let (next_year, next_month) = if now.month() == 12 {
        (now.year() + 1, 1)
    } else {
        (now.year(), now.month() + 1)
    };
    let end = Utc
        .with_ymd_and_hms(next_year, next_month, 1, 0, 0, 0)
        .single()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(start + 30 * 24 * 3600 * 1000);
    (start, end)
}

fn is_connect_proto(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/connect+proto"))
}

fn proto_response(payload: Vec<u8>, framed: bool) -> Response<Body> {
    let body = encode_framed(framed, &payload);
    let content_type = if framed {
        "application/connect+proto"
    } else {
        "application/proto"
    };
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

fn encode_framed(framed: bool, payload: &[u8]) -> Bytes {
    if !framed {
        return Bytes::copy_from_slice(payload);
    }
    let mut out = BytesMut::with_capacity(5 + payload.len());
    out.put_u8(0);
    out.put_u32(payload.len() as u32);
    out.extend_from_slice(payload);
    out.freeze()
}

fn unary_payload(body: &[u8]) -> Result<(bool, &[u8])> {
    if body.len() >= 5 && body[0] == 0 {
        let len = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
        if body.len() == 5 + len {
            return Ok((true, &body[5..]));
        }
    }
    Ok((false, body))
}

fn decode_unary<M: Message + Default>(body: &[u8]) -> Result<M> {
    let (_, payload) = unary_payload(body)?;
    Ok(M::decode(payload)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_plan_info_removing_next_upgrade_and_keeping_enterprise_clean() {
        let mut raw = Vec::new();
        let original = PlanInfo {
            plan_name: "Free".into(),
            included_amount_cents: 0,
            price: Some("$0/mo".into()),
            billing_cycle_end: Some(1_800_000_000_000),
            plan_owner: 1,
            included_usage_period: 2,
            included_usage_resets_at: Some(1_800_000_000_000),
            cancels_at: None,
            trial_ends_at: None,
            grok_bot_trial_ends_at: None,
            standing: 0,
            renews_at: None,
            restore_by: None,
            payment_due_by: None,
        };
        let encoded_info = original.encode_to_vec();
        encode_key(1, WireType::LengthDelimited, &mut raw);
        encode_varint(encoded_info.len() as u64, &mut raw);
        raw.extend_from_slice(&encoded_info);

        let fake_upgrade = b"\x0a\x07premium";
        encode_key(2, WireType::LengthDelimited, &mut raw);
        encode_varint(fake_upgrade.len() as u64, &mut raw);
        raw.extend_from_slice(fake_upgrade);

        encode_key(3, WireType::Varint, &mut raw);
        encode_varint(1, &mut raw);

        let patched = rewrite_plan_info_payload(&raw, true).unwrap();
        let mut cursor = patched.as_slice();
        let mut saw_tag_2 = false;
        while !cursor.is_empty() {
            let (tag, wire_type) = decode_key(&mut cursor).unwrap();
            if tag == 2 {
                saw_tag_2 = true;
            }
            skip_field(wire_type, tag, &mut cursor, DecodeContext::default()).unwrap();
        }
        assert!(!saw_tag_2);

        let decoded = GetPlanInfoResponse::decode(patched.as_slice()).unwrap();
        let info = decoded.plan_info.unwrap();
        assert_eq!(info.plan_name, "Enterprise");
        assert_eq!(info.price, None);
        assert_eq!(info.billing_cycle_end, Some(1_800_000_000_000));
        assert!(!decoded.is_merged);
    }
}
