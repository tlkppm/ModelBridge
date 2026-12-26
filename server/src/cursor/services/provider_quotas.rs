use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{Datelike, Utc};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::{
    local_app::{cpamc, magpie},
    network::NetworkClients,
    store::{ProviderConnection, Store},
};

const CACHE_TTL: Duration = Duration::from_secs(30);
const PER_PROVIDER_TIMEOUT: Duration = Duration::from_millis(4500);
const MAX_CPAMC_ACCOUNTS_TO_PROBE: usize = 12;

const ANTIGRAVITY_QUOTA_URL: &str =
    "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary";
const CODEX_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct QuotaWindowBar {
    pub label: String,
    pub used_percent: f64,
    pub remaining_percent: f64,
    pub resets_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ProviderQuotaBar {
    pub id: String,
    pub provider: String,
    pub window_label: Option<String>,
    pub resets_at: Option<String>,
    pub plan: String,
    pub account_count: usize,
    pub gateway_sources: Vec<String>,
    pub used_percent: f64,
    pub remaining_percent: f64,
    pub windows: Vec<QuotaWindowBar>,
    pub spend_usd: Option<f64>,
    pub limit_usd: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuotaReport {
    pub bars: Vec<ProviderQuotaBar>,
    pub total_gateway_spend_cents: i64,
}

#[derive(Clone, Debug)]
struct RawWindowQuota {
    label: String,
    used_percent: f64,
    remaining_percent: f64,
    resets_at: Option<String>,
}

#[derive(Clone, Debug)]
struct RawAccountQuota {
    gateway: String,
    provider_key: String,
    provider_label: String,
    account_id: Option<String>,
    plan: String,
    windows: Vec<RawWindowQuota>,
    spend_usd: Option<f64>,
    limit_usd: Option<f64>,
}

struct CachedReport {
    fetched_at: Instant,
    report: QuotaReport,
}

#[derive(Clone)]
pub struct ProviderQuotaService {
    store: Store,
    clients: NetworkClients,
    cache: Arc<Mutex<Option<CachedReport>>>,
}

impl ProviderQuotaService {
    pub fn new(store: Store, clients: NetworkClients) -> Self {
        Self {
            store,
            clients,
            cache: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn report(&self) -> QuotaReport {
        {
            let guard = self.cache.lock().await;
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed() < CACHE_TTL {
                    return cached.report.clone();
                }
            }
        }

        let report = self.collect().await;
        let mut guard = self.cache.lock().await;
        *guard = Some(CachedReport {
            fetched_at: Instant::now(),
            report: report.clone(),
        });
        report
    }

    async fn collect(&self) -> QuotaReport {
        let mut providers = self.store.provider_connections().await.unwrap_or_default();

        if let Some(detected) = magpie::detect_running_magpie().await {
            let exists = providers.iter().any(|provider| {
                same_origin(&provider.base_url, &detected.base_url)
                    || provider
                        .name
                        .eq_ignore_ascii_case(magpie::MAGPIE_PROVIDER_NAME)
            });
            if !exists {
                providers.push(synthetic_connection(
                    "detected-magpie",
                    magpie::MAGPIE_PROVIDER_NAME,
                    detected.base_url,
                    detected.api_key,
                ));
            }
        }

        let detected_cpamc = cpamc::detect_running().await;
        if let Some(ref detected) = detected_cpamc {
            let exists = providers.iter().any(|provider| {
                same_origin(&provider.base_url, &detected.base_url)
                    || cpamc::is_cpamc_connection(&provider.name, &provider.base_url)
            });
            if !exists {
                providers.push(synthetic_connection(
                    "detected-cpamc",
                    cpamc::DEFAULT_CPAMC_NAME,
                    detected.base_url.clone(),
                    detected.api_key.clone(),
                ));
            }
        }

        let mut seen_origins = HashSet::new();
        let mut unique_providers = Vec::new();
        for provider in providers {
            let Some(origin) = origin_of(&provider.base_url) else {
                continue;
            };
            if seen_origins.insert(origin.clone()) {
                unique_providers.push((provider, origin));
            }
        }

        let local_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(PER_PROVIDER_TIMEOUT)
            .build()
            .ok();
        let remote_client = self.clients.default_client().await.ok();

        let results = join_all(unique_providers.into_iter().map(|(provider, origin)| {
            let local_ref = local_client.as_ref();
            let remote_ref = remote_client.as_ref();
            let detected_cpamc_ref = detected_cpamc.as_ref();
            async move {
                let loopback = is_loopback_origin(&origin);
                let client = if loopback { local_ref } else { remote_ref };
                let Some(client) = client else {
                    return (Vec::new(), 0_i64);
                };

                if magpie::is_magpie_url(&provider.base_url, &provider.name) {
                    let gateway_label =
                        clean_gateway_label(&provider.name, magpie::MAGPIE_PROVIDER_NAME);
                    if let Some((magpie_accounts, spend_cents)) =
                        fetch_magpie_quotas(client, &origin, gateway_label).await
                    {
                        return (magpie_accounts, spend_cents);
                    }
                }

                let is_cpamc = cpamc::is_cpamc_connection(&provider.name, &provider.base_url)
                    || (loopback && cpamc::probe_cpamc_origin(&origin).await);
                if is_cpamc {
                    let gateway_label =
                        clean_gateway_label(&provider.name, cpamc::DEFAULT_CPAMC_NAME);
                    let detected = detected_cpamc_ref
                        .filter(|item| local_cpamc_matches(&item.origin, &origin));
                    let mgmt_key = extract_management_key(&provider)
                        .or_else(|| detected.and_then(|item| item.management_key.clone()));
                    let cpamc_accounts = fetch_cpamc_quotas(
                        client,
                        remote_ref,
                        &origin,
                        gateway_label,
                        mgmt_key.as_deref(),
                        detected,
                    )
                    .await;
                    if !cpamc_accounts.is_empty() {
                        return (cpamc_accounts, 0_i64);
                    }
                }

                if let Some(account) = fetch_openai_billing_quota(client, &origin, &provider).await
                {
                    let spend_cents = account
                        .spend_usd
                        .map(|spend| (spend * 100.0).round() as i64)
                        .unwrap_or(0);
                    return (vec![account], spend_cents);
                }

                (Vec::new(), 0_i64)
            }
        }))
        .await;

        let mut accounts = Vec::new();
        let mut total_gateway_spend_cents = 0_i64;
        for (provider_accounts, spend_cents) in results {
            accounts.extend(provider_accounts);
            total_gateway_spend_cents += spend_cents;
        }

        let bars = merge_accounts_by_provider(accounts);
        QuotaReport {
            bars,
            total_gateway_spend_cents,
        }
    }
}

fn synthetic_connection(
    id: &str,
    name: &str,
    base_url: String,
    api_key: String,
) -> ProviderConnection {
    ProviderConnection {
        provider_id: id.into(),
        name: name.into(),
        model_type: crate::model::ModelType::OpenAi,
        base_url,
        use_full_url: false,
        api_key,
        custom_headers_enabled: false,
        custom_headers: json!({}),
        model_count: 0,
        created_at_ms: 0,
        updated_at_ms: 0,
    }
}

fn clean_gateway_label<'a>(name: &'a str, fallback: &'a str) -> &'a str {
    let trimmed = name.trim();
    if trimmed.len() <= 2
        || trimmed.chars().all(|ch| ch.is_ascii_digit())
        || trimmed.eq_ignore_ascii_case(fallback)
    {
        fallback
    } else {
        trimmed
    }
}

fn extract_management_key(provider: &ProviderConnection) -> Option<String> {
    if !provider.custom_headers_enabled {
        return None;
    }
    let headers = provider.custom_headers.as_object()?;
    for (key, value) in headers {
        if key.eq_ignore_ascii_case("x-management-key") || key.eq_ignore_ascii_case("x-cpamc-key") {
            if let Some(text) = value.as_str() {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
    }
    None
}

#[derive(Deserialize)]
struct MagpieQuotasResponse {
    #[serde(default)]
    data: Vec<MagpieQuotaItem>,
}

#[derive(Deserialize)]
struct MagpieQuotaItem {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    plan: String,
    #[serde(default)]
    user: String,
    #[serde(default)]
    pin: String,
    #[serde(default)]
    windows: Vec<MagpieQuotaWindow>,
}

#[derive(Deserialize)]
struct MagpieQuotaWindow {
    #[serde(default)]
    name: String,
    used: Option<f64>,
    remaining: Option<f64>,
    limit: Option<f64>,
    amount: Option<f64>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<String>,
    #[serde(default)]
    aside: bool,
}

#[derive(Deserialize)]
struct MagpieUsageResponse {
    cost: Option<f64>,
}

async fn fetch_magpie_quotas(
    client: &reqwest::Client,
    origin: &str,
    gateway_name: &str,
) -> Option<(Vec<RawAccountQuota>, i64)> {
    let quotas_url = format!("{origin}/v1/magpie/quotas");
    let response = client.get(&quotas_url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let payload = response.json::<MagpieQuotasResponse>().await.ok()?;
    let accounts = parse_magpie_quotas(&payload, gateway_name);

    let spend_cents = match client.get(format!("{origin}/v1/magpie/usage")).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .json::<MagpieUsageResponse>()
            .await
            .ok()
            .and_then(|usage| usage.cost)
            .filter(|cost| cost.is_finite() && *cost >= 0.0)
            .map(|cost| (cost * 100.0).round() as i64)
            .unwrap_or(0),
        _ => 0,
    };

    Some((accounts, spend_cents))
}

fn parse_magpie_quotas(payload: &MagpieQuotasResponse, gateway_name: &str) -> Vec<RawAccountQuota> {
    let mut out = Vec::new();
    for item in &payload.data {
        let (provider_key, provider_label) = canonical_provider(&item.provider, &item.name);
        let plan = format_plan_label(&item.plan);
        let account_id = extract_account_email(&item.user).or_else(|| {
            let pin = item.pin.trim();
            if pin.is_empty() {
                None
            } else {
                Some(pin.to_ascii_lowercase())
            }
        });
        let mut windows = Vec::new();
        for window in &item.windows {
            if window.aside {
                continue;
            }
            let Some((used, remaining)) = compute_window_percentages(window) else {
                continue;
            };
            windows.push(RawWindowQuota {
                label: compact_window_label(&window.name),
                used_percent: used,
                remaining_percent: remaining,
                resets_at: window.resets_at.clone(),
            });
        }
        out.push(RawAccountQuota {
            gateway: gateway_name.to_owned(),
            provider_key,
            provider_label,
            account_id,
            plan,
            windows,
            spend_usd: None,
            limit_usd: None,
        });
    }
    out
}

fn compute_window_percentages(window: &MagpieQuotaWindow) -> Option<(f64, f64)> {
    if let Some(remaining) = window.remaining.filter(|v| v.is_finite()) {
        let rem = remaining.clamp(0.0, 100.0);
        let used = window
            .used
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 100.0))
            .unwrap_or_else(|| (100.0 - rem).clamp(0.0, 100.0));
        return Some((used, rem));
    }
    if let Some(used) = window.used.filter(|v| v.is_finite()) {
        let clamped = used.clamp(0.0, 100.0);
        return Some((clamped, (100.0 - clamped).clamp(0.0, 100.0)));
    }
    if let (Some(amount), Some(limit)) = (window.amount, window.limit) {
        if amount.is_finite() && limit.is_finite() && limit > 0.0 {
            let used = ((amount / limit) * 100.0).clamp(0.0, 100.0);
            return Some((used, (100.0 - used).clamp(0.0, 100.0)));
        }
    }
    None
}

async fn fetch_cpamc_quotas(
    local_client: &reqwest::Client,
    remote_client: Option<&reqwest::Client>,
    origin: &str,
    gateway_name: &str,
    management_key: Option<&str>,
    detected: Option<&cpamc::DetectedCpamc>,
) -> Vec<RawAccountQuota> {
    if let Some(key) = management_key {
        let via_mgmt = fetch_cpamc_via_management(local_client, origin, gateway_name, key).await;
        if !via_mgmt.is_empty() {
            return via_mgmt;
        }
    }

    if !is_loopback_origin(origin) {
        return Vec::new();
    }
    let local_cfg = if detected.is_some() {
        None
    } else {
        cpamc::load_local_config().await.filter(|cfg| {
            reqwest::Url::parse(origin)
                .ok()
                .and_then(|url| url.port_or_known_default())
                == Some(cfg.port)
        })
    };
    let auth_dir = detected
        .and_then(|item| item.auth_dir.clone())
        .or_else(|| local_cfg.as_ref().and_then(|cfg| cfg.auth_dir.clone()));
    let proxy_url = detected
        .and_then(|item| item.proxy_url.clone())
        .or_else(|| local_cfg.as_ref().and_then(|cfg| cfg.proxy_url.clone()));

    let Some(dir) = auth_dir else {
        return Vec::new();
    };
    if !dir.is_dir() {
        return Vec::new();
    }

    let upstream_client = build_cpamc_upstream_client(proxy_url.as_deref(), remote_client);
    fetch_cpamc_from_auth_dir(&dir, upstream_client.as_ref(), gateway_name).await
}

fn build_cpamc_upstream_client(
    proxy_url: Option<&str>,
    fallback: Option<&reqwest::Client>,
) -> Option<reqwest::Client> {
    if let Some(raw_proxy) = proxy_url {
        if let Ok(proxy) = reqwest::Proxy::all(raw_proxy) {
            if let Ok(client) = reqwest::Client::builder()
                .proxy(proxy)
                .timeout(PER_PROVIDER_TIMEOUT)
                .build()
            {
                return Some(client);
            }
        }
    }
    fallback.cloned().or_else(|| {
        reqwest::Client::builder()
            .timeout(PER_PROVIDER_TIMEOUT)
            .build()
            .ok()
    })
}

async fn fetch_cpamc_via_management(
    client: &reqwest::Client,
    origin: &str,
    gateway_name: &str,
    management_key: &str,
) -> Vec<RawAccountQuota> {
    let mut files_json: Option<Value> = None;
    let mut api_call_base = format!("{origin}/v8/management/requests/api-call");
    for (files_path, call_path) in [
        (
            "/v8/management/auth-files",
            "/v8/management/requests/api-call",
        ),
        ("/v0/management/auth-files", "/v0/management/api-call"),
    ] {
        let url = format!("{origin}{files_path}");
        if let Ok(resp) = client.get(&url).bearer_auth(management_key).send().await {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<Value>().await {
                    files_json = Some(val);
                    api_call_base = format!("{origin}{call_path}");
                    break;
                }
            }
        }
    }

    let Some(root) = files_json else {
        return Vec::new();
    };
    let list = root
        .get("files")
        .or_else(|| root.get("data"))
        .and_then(Value::as_array)
        .or_else(|| root.as_array());
    let Some(entries) = list else {
        return Vec::new();
    };

    let mut tasks = Vec::new();
    for entry in entries.iter().take(MAX_CPAMC_ACCOUNTS_TO_PROBE) {
        if entry
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let provider_raw = entry
            .get("provider")
            .or_else(|| entry.get("type"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if provider_raw.is_empty() {
            continue;
        }
        let email = entry
            .get("email")
            .and_then(Value::as_str)
            .and_then(extract_account_email);
        let plan = format_plan_label(
            entry
                .get("plan_type")
                .or_else(|| entry.get("plan"))
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        let auth_index = entry
            .get("auth_index")
            .or_else(|| entry.get("authIndex"))
            .or_else(|| entry.get("name"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let account_id_hdr = entry
            .get("account_id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let call_url = api_call_base.clone();
        let key = management_key.to_owned();
        let gw = gateway_name.to_owned();
        let http = client.clone();

        tasks.push(async move {
            let (provider_key, provider_label) = canonical_provider(&provider_raw, &provider_raw);
            let mut resolved_plan = plan;
            let mut windows = Vec::new();
            if let Some(auth_idx) = auth_index {
                let (fetched_plan, fetched_windows) = probe_cpamc_mgmt_account(
                    &http,
                    &call_url,
                    &key,
                    &auth_idx,
                    &provider_key,
                    account_id_hdr.as_deref(),
                )
                .await;
                if let Some(p) = fetched_plan {
                    resolved_plan = p;
                }
                windows = fetched_windows;
            }
            RawAccountQuota {
                gateway: gw,
                provider_key,
                provider_label,
                account_id: email,
                plan: resolved_plan,
                windows,
                spend_usd: None,
                limit_usd: None,
            }
        });
    }

    join_all(tasks).await
}

async fn probe_cpamc_mgmt_account(
    client: &reqwest::Client,
    api_call_url: &str,
    management_key: &str,
    auth_index: &str,
    provider_key: &str,
    account_id_hdr: Option<&str>,
) -> (Option<String>, Vec<RawWindowQuota>) {
    let payload = match provider_key {
        "chatgpt" => {
            let mut headers = serde_json::Map::new();
            headers.insert("Authorization".into(), json!("Bearer $TOKEN$"));
            headers.insert("Content-Type".into(), json!("application/json"));
            headers.insert(
                "User-Agent".into(),
                json!("codex-tui/0.149.1 (Mac OS 26.5.2; arm64)"),
            );
            if let Some(acc) = account_id_hdr {
                headers.insert("Chatgpt-Account-Id".into(), json!(acc));
            }
            json!({
                "authIndex": auth_index,
                "method": "GET",
                "url": CODEX_USAGE_URL,
                "header": headers
            })
        }
        "antigravity" => json!({
            "authIndex": auth_index,
            "method": "POST",
            "url": ANTIGRAVITY_QUOTA_URL,
            "header": {
                "Authorization": "Bearer $TOKEN$",
                "Content-Type": "application/json",
                "User-Agent": "antigravity/hub/2.23.0 darwin/arm64"
            },
            "data": "{}"
        }),
        "claude" => json!({
            "authIndex": auth_index,
            "method": "GET",
            "url": CLAUDE_USAGE_URL,
            "header": {
                "Authorization": "Bearer $TOKEN$",
                "Content-Type": "application/json",
                "anthropic-beta": "oauth-2025-04-20",
                "User-Agent": "claude-cli/2.1.280 (external, cli)"
            }
        }),
        _ => return (None, Vec::new()),
    };

    let response = match client
        .post(api_call_url)
        .bearer_auth(management_key)
        .json(&payload)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp,
        _ => return (None, Vec::new()),
    };
    let wrapper: Value = match response.json().await {
        Ok(val) => val,
        Err(_) => return (None, Vec::new()),
    };
    let status = wrapper
        .get("status_code")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if !(200..300).contains(&status) {
        return (None, Vec::new());
    }
    let body_val = match wrapper.get("body") {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).ok(),
        Some(other) => Some(other.clone()),
        None => None,
    };
    let Some(body) = body_val else {
        return (None, Vec::new());
    };
    parse_upstream_quota_body(provider_key, &body)
}

async fn fetch_cpamc_from_auth_dir(
    dir: &Path,
    upstream_client: Option<&reqwest::Client>,
    gateway_name: &str,
) -> Vec<RawAccountQuota> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            files.push(path);
        }
    }
    files.sort();

    let mut tasks = Vec::new();
    for path in files.into_iter().take(MAX_CPAMC_ACCOUNTS_TO_PROBE) {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if doc
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let provider_raw = doc
            .get("type")
            .or_else(|| doc.get("provider"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if provider_raw.is_empty() {
            continue;
        }
        let email = doc
            .get("email")
            .and_then(Value::as_str)
            .and_then(extract_account_email);
        let plan = format_plan_label(
            doc.get("plan_type")
                .or_else(|| doc.get("plan"))
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        let token = doc
            .get("access_token")
            .and_then(Value::as_str)
            .or_else(|| {
                doc.get("token")
                    .and_then(|t| t.get("access_token"))
                    .and_then(Value::as_str)
            })
            .map(ToOwned::to_owned);
        let account_id_hdr = doc
            .get("account_id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let client = upstream_client.cloned();
        let gw = gateway_name.to_owned();

        tasks.push(async move {
            let (provider_key, provider_label) = canonical_provider(&provider_raw, &provider_raw);
            let mut resolved_plan = plan;
            let mut windows = Vec::new();
            if let (Some(http), Some(access_token)) = (client, token) {
                let (fetched_plan, fetched_windows) = probe_direct_upstream_quota(
                    &http,
                    &provider_key,
                    &access_token,
                    account_id_hdr.as_deref(),
                )
                .await;
                if let Some(p) = fetched_plan {
                    resolved_plan = p;
                }
                windows = fetched_windows;
            }
            RawAccountQuota {
                gateway: gw,
                provider_key,
                provider_label,
                account_id: email,
                plan: resolved_plan,
                windows,
                spend_usd: None,
                limit_usd: None,
            }
        });
    }

    join_all(tasks).await
}

async fn probe_direct_upstream_quota(
    client: &reqwest::Client,
    provider_key: &str,
    access_token: &str,
    account_id_hdr: Option<&str>,
) -> (Option<String>, Vec<RawWindowQuota>) {
    let request = match provider_key {
        "chatgpt" => {
            let mut req = client
                .get(CODEX_USAGE_URL)
                .bearer_auth(access_token)
                .header("User-Agent", "codex-tui/0.149.1 (Mac OS 26.5.2; arm64)");
            if let Some(acc) = account_id_hdr {
                req = req.header("Chatgpt-Account-Id", acc);
            }
            req
        }
        "antigravity" => client
            .post(ANTIGRAVITY_QUOTA_URL)
            .bearer_auth(access_token)
            .header("User-Agent", "antigravity/hub/2.23.0 darwin/arm64")
            .json(&json!({})),
        "claude" => client
            .get(CLAUDE_USAGE_URL)
            .bearer_auth(access_token)
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", "claude-cli/2.1.280 (external, cli)"),
        _ => return (None, Vec::new()),
    };

    let response = match request.send().await {
        Ok(resp) if resp.status().is_success() => resp,
        _ => return (None, Vec::new()),
    };
    let body: Value = match response.json().await {
        Ok(val) => val,
        Err(_) => return (None, Vec::new()),
    };
    parse_upstream_quota_body(provider_key, &body)
}

fn parse_upstream_quota_body(
    provider_key: &str,
    body: &Value,
) -> (Option<String>, Vec<RawWindowQuota>) {
    match provider_key {
        "chatgpt" => {
            let plan = body
                .get("plan_type")
                .or_else(|| body.get("planType"))
                .and_then(Value::as_str)
                .map(format_plan_label)
                .filter(|value| !value.is_empty());
            let mut windows = Vec::new();
            if let Some(rl) = body.get("rate_limit") {
                for (field, label) in [("primary_window", "5h"), ("secondary_window", "7d")] {
                    if let Some(win) = rl.get(field) {
                        if let Some(used) = win.get("used_percent").and_then(Value::as_f64) {
                            let used_clamped = used.clamp(0.0, 100.0);
                            let resets_at = win
                                .get("reset_at")
                                .and_then(Value::as_i64)
                                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                                .map(|dt| dt.to_rfc3339());
                            windows.push(RawWindowQuota {
                                label: label.into(),
                                used_percent: used_clamped,
                                remaining_percent: (100.0 - used_clamped).clamp(0.0, 100.0),
                                resets_at,
                            });
                        }
                    }
                }
            }
            (plan, windows)
        }
        "antigravity" => {
            let mut windows = Vec::new();
            let groups = body
                .get("quotaGroups")
                .or_else(|| body.get("quota_groups"))
                .or_else(|| body.get("groups"))
                .and_then(Value::as_array);
            if let Some(groups) = groups {
                for group in groups {
                    let group_name = group
                        .get("displayName")
                        .or_else(|| group.get("display_name"))
                        .or_else(|| group.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
                        continue;
                    };
                    for bucket in buckets {
                        let Some(rem_frac) = bucket
                            .get("remainingFraction")
                            .or_else(|| bucket.get("remaining_fraction"))
                            .and_then(Value::as_f64)
                        else {
                            continue;
                        };
                        let rem = if rem_frac <= 1.0 {
                            (rem_frac * 100.0).clamp(0.0, 100.0)
                        } else {
                            rem_frac.clamp(0.0, 100.0)
                        };
                        let window_raw = bucket
                            .get("window")
                            .or_else(|| bucket.get("displayName"))
                            .or_else(|| bucket.get("display_name"))
                            .and_then(Value::as_str)
                            .unwrap_or(group_name);
                        let label = compact_window_label(window_raw);
                        let resets_at = bucket
                            .get("resetTime")
                            .or_else(|| bucket.get("reset_time"))
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned);
                        windows.push(RawWindowQuota {
                            label,
                            used_percent: (100.0 - rem).clamp(0.0, 100.0),
                            remaining_percent: rem,
                            resets_at,
                        });
                    }
                }
            }
            (None, windows)
        }
        "claude" => {
            let mut windows = Vec::new();
            for (field, label) in [("five_hour", "5h"), ("seven_day", "7d")] {
                if let Some(win) = body.get(field) {
                    if let Some(util) = win.get("utilization").and_then(Value::as_f64) {
                        let used = util.clamp(0.0, 100.0);
                        let resets_at = win
                            .get("resets_at")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned);
                        windows.push(RawWindowQuota {
                            label: label.into(),
                            used_percent: used,
                            remaining_percent: (100.0 - used).clamp(0.0, 100.0),
                            resets_at,
                        });
                    }
                }
            }
            (None, windows)
        }
        _ => (None, Vec::new()),
    }
}

#[derive(Deserialize)]
struct OpenAiSubscriptionResponse {
    hard_limit_usd: Option<f64>,
    system_hard_limit_usd: Option<f64>,
    plan: Option<OpenAiPlanField>,
}

#[derive(Deserialize)]
struct OpenAiPlanField {
    title: Option<String>,
    id: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiBillingUsageResponse {
    total_usage: Option<f64>,
}

async fn fetch_openai_billing_quota(
    client: &reqwest::Client,
    origin: &str,
    provider: &ProviderConnection,
) -> Option<RawAccountQuota> {
    if provider.api_key.trim().is_empty() {
        return None;
    }
    let sub_url = format!("{origin}/v1/dashboard/billing/subscription");
    let sub_resp = client
        .get(&sub_url)
        .bearer_auth(provider.api_key.trim())
        .send()
        .await
        .ok()?;
    if !sub_resp.status().is_success() {
        return None;
    }
    let sub = sub_resp.json::<OpenAiSubscriptionResponse>().await.ok()?;
    let limit_usd = sub
        .hard_limit_usd
        .or(sub.system_hard_limit_usd)
        .filter(|value| value.is_finite() && *value > 0.0)?;

    let now = Utc::now();
    let start = format!("{:04}-{:02}-01", now.year(), now.month());
    let end = (now + chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let usage_url =
        format!("{origin}/v1/dashboard/billing/usage?start_date={start}&end_date={end}");
    let used_usd = match client
        .get(&usage_url)
        .bearer_auth(provider.api_key.trim())
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp
            .json::<OpenAiBillingUsageResponse>()
            .await
            .ok()
            .and_then(|usage| usage.total_usage)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|cents| cents / 100.0)
            .unwrap_or(0.0),
        _ => 0.0,
    };

    let used_percent = ((used_usd / limit_usd) * 100.0).clamp(0.0, 100.0);
    let remaining_percent = (100.0 - used_percent).clamp(0.0, 100.0);
    let plan = sub
        .plan
        .and_then(|plan| plan.title.or(plan.id))
        .map(|raw| format_plan_label(&raw))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "API".into());

    let provider_label = provider.name.trim().to_owned();
    let provider_key = provider_label.to_ascii_lowercase();

    Some(RawAccountQuota {
        gateway: provider_label.clone(),
        provider_key,
        provider_label,
        account_id: Some(origin.to_owned()),
        plan,
        windows: vec![RawWindowQuota {
            label: format!("${used_usd:.2} / ${limit_usd:.2}"),
            used_percent,
            remaining_percent,
            resets_at: None,
        }],
        spend_usd: Some(used_usd),
        limit_usd: Some(limit_usd),
    })
}

fn merge_accounts_by_provider(accounts: Vec<RawAccountQuota>) -> Vec<ProviderQuotaBar> {
    struct DedupAccount {
        provider_key: String,
        provider_label: String,
        plan: String,
        gateways: Vec<String>,
        windows: Vec<RawWindowQuota>,
        spend_usd: Option<f64>,
        limit_usd: Option<f64>,
    }

    let mut deduped: Vec<DedupAccount> = Vec::new();
    let mut index_by_identity: BTreeMap<(String, String), usize> = BTreeMap::new();

    for acc in accounts {
        if let Some(ref account_id) = acc.account_id {
            let key = (acc.provider_key.clone(), account_id.clone());
            if let Some(&idx) = index_by_identity.get(&key) {
                let existing = &mut deduped[idx];
                if !existing
                    .gateways
                    .iter()
                    .any(|g| g.eq_ignore_ascii_case(&acc.gateway))
                {
                    existing.gateways.push(acc.gateway);
                }
                if existing.windows.is_empty() && !acc.windows.is_empty() {
                    existing.windows = acc.windows;
                }
                if existing.plan.is_empty() && !acc.plan.is_empty() {
                    existing.plan = acc.plan;
                }
                continue;
            }
            let idx = deduped.len();
            index_by_identity.insert(key, idx);
        }
        deduped.push(DedupAccount {
            provider_key: acc.provider_key,
            provider_label: acc.provider_label,
            plan: acc.plan,
            gateways: vec![acc.gateway],
            windows: acc.windows,
            spend_usd: acc.spend_usd,
            limit_usd: acc.limit_usd,
        });
    }

    struct ProviderAccumulator {
        provider_label: String,
        plans: Vec<String>,
        account_count: usize,
        gateways: Vec<String>,
        windows: BTreeMap<String, Vec<(f64, f64, Option<String>)>>,
        spend_usd: f64,
        has_spend: bool,
        limit_usd: f64,
        has_limit: bool,
    }

    let mut grouped: BTreeMap<String, ProviderAccumulator> = BTreeMap::new();
    for acc in deduped {
        let entry =
            grouped
                .entry(acc.provider_key.clone())
                .or_insert_with(|| ProviderAccumulator {
                    provider_label: acc.provider_label.clone(),
                    plans: Vec::new(),
                    account_count: 0,
                    gateways: Vec::new(),
                    windows: BTreeMap::new(),
                    spend_usd: 0.0,
                    has_spend: false,
                    limit_usd: 0.0,
                    has_limit: false,
                });
        entry.account_count += 1;
        if !acc.plan.is_empty()
            && !entry
                .plans
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&acc.plan))
        {
            entry.plans.push(acc.plan);
        }
        for gw in acc.gateways {
            if !entry.gateways.iter().any(|g| g.eq_ignore_ascii_case(&gw)) {
                entry.gateways.push(gw);
            }
        }
        for win in acc.windows {
            entry.windows.entry(win.label).or_default().push((
                win.used_percent,
                win.remaining_percent,
                win.resets_at,
            ));
        }
        if let Some(spend) = acc.spend_usd {
            entry.spend_usd += spend;
            entry.has_spend = true;
        }
        if let Some(limit) = acc.limit_usd {
            entry.limit_usd += limit;
            entry.has_limit = true;
        }
    }

    let mut bars = Vec::new();
    for (provider_key, acc) in grouped {
        let mut window_entries = Vec::new();
        for (label, samples) in acc.windows {
            let count = samples.len() as f64;
            let avg_used = samples.iter().map(|(u, _, _)| *u).sum::<f64>() / count;
            let avg_rem = samples.iter().map(|(_, r, _)| *r).sum::<f64>() / count;
            let earliest_reset = samples.into_iter().filter_map(|(_, _, reset)| reset).min();
            window_entries.push(QuotaWindowBar {
                label,
                used_percent: round1(avg_used.clamp(0.0, 100.0)),
                remaining_percent: round1(avg_rem.clamp(0.0, 100.0)),
                resets_at: earliest_reset,
            });
        }
        window_entries.sort_by_key(|w| window_sort_rank(&w.label));
        window_entries.truncate(4);

        let plan = acc.plans.join(" / ");
        let spend_usd = acc.has_spend.then_some(acc.spend_usd);
        let limit_usd = acc.has_limit.then_some(acc.limit_usd);

        if window_entries.is_empty() {
            let used_percent = match (spend_usd, limit_usd) {
                (Some(spend), Some(limit)) if limit > 0.0 => {
                    round1((spend / limit * 100.0).clamp(0.0, 100.0))
                }
                _ => 0.0,
            };
            let remaining_percent = round1((100.0 - used_percent).clamp(0.0, 100.0));
            bars.push(ProviderQuotaBar {
                id: provider_key,
                provider: acc.provider_label,
                window_label: None,
                resets_at: None,
                plan,
                account_count: acc.account_count,
                gateway_sources: acc.gateways,
                used_percent,
                remaining_percent,
                windows: Vec::new(),
                spend_usd,
                limit_usd,
            });
            continue;
        }

        for win in window_entries {
            let suffix = window_id_slug(&win.label);
            let bar_id = format!("{provider_key}:{suffix}");
            bars.push(ProviderQuotaBar {
                id: bar_id,
                provider: acc.provider_label.clone(),
                window_label: Some(win.label.clone()),
                resets_at: win.resets_at.clone(),
                plan: plan.clone(),
                account_count: acc.account_count,
                gateway_sources: acc.gateways.clone(),
                used_percent: win.used_percent,
                remaining_percent: win.remaining_percent,
                windows: vec![win],
                spend_usd,
                limit_usd,
            });
        }
    }

    bars
}

fn window_id_slug(label: &str) -> String {
    let mut slug = String::new();
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "quota".into()
    } else {
        trimmed.to_owned()
    }
}

fn canonical_provider(provider: &str, name: &str) -> (String, String) {
    let raw = if !provider.trim().is_empty() {
        provider.trim()
    } else {
        name.trim()
    };
    let lower = raw.to_ascii_lowercase();
    let combined = format!("{lower} {}", name.trim().to_ascii_lowercase());
    if combined.contains("codex") || combined.contains("chatgpt") || lower == "openai" {
        return ("chatgpt".into(), "ChatGPT".into());
    }
    if combined.contains("antigravity") || lower == "agy" || lower.starts_with("agy-") {
        return ("antigravity".into(), "Antigravity".into());
    }
    if combined.contains("workbuddy") {
        return ("workbuddy".into(), "WorkBuddy".into());
    }
    if combined.contains("claude") || combined.contains("anthropic") {
        return ("claude".into(), "Claude".into());
    }
    if combined.contains("gemini") {
        return ("gemini".into(), "Gemini".into());
    }
    if combined.contains("grok") || lower == "xai" {
        return ("grok".into(), "Grok".into());
    }
    if combined.contains("kimi") {
        return ("kimi".into(), "Kimi".into());
    }
    let label = if !name.trim().is_empty() {
        name.trim().to_owned()
    } else {
        raw.to_owned()
    };
    (lower, label)
}

fn extract_account_email(raw: &str) -> Option<String> {
    let token = raw
        .split([' ', '·', '|', ','])
        .map(str::trim)
        .find(|part| part.contains('@') && part.len() >= 5)?;
    Some(token.to_ascii_lowercase())
}

fn compact_window_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Quota".into();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("5 hour") || lower == "5h" || lower == "five_hour" || lower == "five-hour" {
        return "5h".into();
    }
    if lower.contains("7 day")
        || lower == "7d"
        || lower == "weekly"
        || lower == "seven_day"
        || lower == "seven-day"
    {
        return "7d".into();
    }
    if lower.contains("total credit") || lower == "credits" {
        return "Credits".into();
    }
    trimmed
        .replace("5 hours", "5h")
        .replace("7 days", "7d")
        .replace("Total credits", "Credits")
}

fn window_sort_rank(label: &str) -> (u8, String) {
    let lower = label.to_ascii_lowercase();
    if lower == "5h" || lower.ends_with("5h") {
        (0, lower)
    } else if lower == "7d" || lower.ends_with("7d") {
        (1, lower)
    } else if lower.contains("credit") {
        (2, lower)
    } else {
        (3, lower)
    }
}

fn format_plan_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "team" => "Team".into(),
        "pro" => "Pro".into(),
        "plus" => "Plus".into(),
        "free" => "Free".into(),
        "ultra" => "Ultra".into(),
        "max" => "Max".into(),
        "enterprise" => "Enterprise".into(),
        _ => trimmed.to_owned(),
    }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn origin_of(base_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    let host = url.host_str()?;
    let scheme = url.scheme();
    match url.port() {
        Some(port) => Some(format!("{scheme}://{host}:{port}")),
        None => Some(format!("{scheme}://{host}")),
    }
}

fn same_origin(left: &str, right: &str) -> bool {
    match (origin_of(left), origin_of(right)) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(&b),
        _ => false,
    }
}

fn local_cpamc_matches(detected_origin: &str, provider_origin: &str) -> bool {
    is_loopback_origin(provider_origin) && same_origin(detected_origin, provider_origin)
}

fn is_loopback_origin(origin: &str) -> bool {
    reqwest::Url::parse(origin)
        .ok()
        .and_then(|url| url.host_str().map(ToOwned::to_owned))
        .is_some_and(|host| matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_gateways_never_inherit_local_cpamc_settings() {
        let detected = "http://127.0.0.1:8317";
        assert!(local_cpamc_matches(detected, detected));
        assert!(!local_cpamc_matches(
            detected,
            "https://gateway.example:8317"
        ));
        assert!(!local_cpamc_matches(detected, "http://127.0.0.1:8318"));
        assert!(!local_cpamc_matches(
            detected,
            "http://127.0.0.1.example:8317"
        ));
    }

    #[test]
    fn merges_same_provider_accounts_and_deduplicates_across_magpie_and_cpamc() {
        let accounts = vec![
            RawAccountQuota {
                gateway: "Magpie".into(),
                provider_key: "chatgpt".into(),
                provider_label: "ChatGPT".into(),
                account_id: Some("a@example.com".into()),
                plan: "Team".into(),
                windows: vec![
                    RawWindowQuota {
                        label: "5h".into(),
                        used_percent: 10.0,
                        remaining_percent: 90.0,
                        resets_at: None,
                    },
                    RawWindowQuota {
                        label: "7d".into(),
                        used_percent: 20.0,
                        remaining_percent: 80.0,
                        resets_at: None,
                    },
                ],
                spend_usd: None,
                limit_usd: None,
            },
            RawAccountQuota {
                gateway: "CPAMC".into(),
                provider_key: "chatgpt".into(),
                provider_label: "ChatGPT".into(),
                account_id: Some("a@example.com".into()),
                plan: "Team".into(),
                windows: vec![],
                spend_usd: None,
                limit_usd: None,
            },
            RawAccountQuota {
                gateway: "Magpie".into(),
                provider_key: "chatgpt".into(),
                provider_label: "ChatGPT".into(),
                account_id: Some("b@example.com".into()),
                plan: "Team".into(),
                windows: vec![
                    RawWindowQuota {
                        label: "5h".into(),
                        used_percent: 30.0,
                        remaining_percent: 70.0,
                        resets_at: None,
                    },
                    RawWindowQuota {
                        label: "7d".into(),
                        used_percent: 40.0,
                        remaining_percent: 60.0,
                        resets_at: None,
                    },
                ],
                spend_usd: None,
                limit_usd: None,
            },
            RawAccountQuota {
                gateway: "CPAMC".into(),
                provider_key: "antigravity".into(),
                provider_label: "Antigravity".into(),
                account_id: Some("g@example.com".into()),
                plan: "Google AI Pro".into(),
                windows: vec![RawWindowQuota {
                    label: "5h".into(),
                    used_percent: 5.0,
                    remaining_percent: 95.0,
                    resets_at: None,
                }],
                spend_usd: None,
                limit_usd: None,
            },
        ];

        let bars = merge_accounts_by_provider(accounts);
        assert_eq!(bars.len(), 3);

        let agy = bars.iter().find(|b| b.id == "antigravity:5h").unwrap();
        assert_eq!(agy.account_count, 1);
        assert_eq!(agy.window_label.as_deref(), Some("5h"));
        assert_eq!(agy.used_percent, 5.0);

        let chatgpt_5h = bars.iter().find(|b| b.id == "chatgpt:5h").unwrap();
        assert_eq!(chatgpt_5h.account_count, 2);
        assert_eq!(chatgpt_5h.gateway_sources, vec!["Magpie", "CPAMC"]);
        assert_eq!(chatgpt_5h.window_label.as_deref(), Some("5h"));
        assert_eq!(chatgpt_5h.used_percent, 20.0);
        assert_eq!(chatgpt_5h.windows.len(), 1);

        let chatgpt_7d = bars.iter().find(|b| b.id == "chatgpt:7d").unwrap();
        assert_eq!(chatgpt_7d.account_count, 2);
        assert_eq!(chatgpt_7d.gateway_sources, vec!["Magpie", "CPAMC"]);
        assert_eq!(chatgpt_7d.window_label.as_deref(), Some("7d"));
        assert_eq!(chatgpt_7d.used_percent, 30.0);
        assert_eq!(chatgpt_7d.windows.len(), 1);
    }

    #[test]
    fn parses_codex_and_antigravity_upstream_quota_responses() {
        let (plan, codex_windows) = parse_upstream_quota_body(
            "chatgpt",
            &json!({
                "plan_type": "team",
                "rate_limit": {
                    "primary_window": { "used_percent": 12.0, "reset_at": 1797160000 },
                    "secondary_window": { "used_percent": 25.0 }
                }
            }),
        );
        assert_eq!(plan.as_deref(), Some("Team"));
        assert_eq!(codex_windows.len(), 2);
        assert_eq!(codex_windows[0].label, "5h");
        assert_eq!(codex_windows[0].used_percent, 12.0);
        assert_eq!(codex_windows[1].label, "7d");
        assert_eq!(codex_windows[1].remaining_percent, 75.0);

        let (_, agy_windows) = parse_upstream_quota_body(
            "antigravity",
            &json!({
                "quotaGroups": [{
                    "displayName": "Claude & GPT",
                    "buckets": [{
                        "window": "5 hours",
                        "remainingFraction": 0.85,
                        "resetTime": "2026-12-14T00:00:00Z"
                    }]
                }]
            }),
        );
        assert_eq!(agy_windows.len(), 1);
        assert_eq!(agy_windows[0].label, "5h");
        assert_eq!(agy_windows[0].used_percent, 15.0);
    }
}
