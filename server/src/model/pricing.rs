use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    network::NetworkClients,
    store::{Store, TokenPricingSettings},
    Error, Result,
};

const MODELS_DEV_API_URL: &str = "https://models.dev/api.json";
const LITELLM_PRICING_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
const SYNC_TIMEOUT: Duration = Duration::from_secs(12);
const STALE_AFTER_MS: i64 = 12 * 60 * 60 * 1000;
const RETRY_EMPTY_INTERVAL: Duration = Duration::from_secs(5 * 60);
const BACKGROUND_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

const PRIORITY_PROVIDERS: [&str; 12] = [
    "anthropic",
    "openai",
    "google",
    "xai",
    "deepseek",
    "moonshotai",
    "alibaba",
    "zhipuai",
    "minimax",
    "mistral",
    "meta",
    "cohere",
];

const AGGREGATOR_PROVIDERS: [&str; 7] = [
    "openrouter",
    "vercel",
    "google-vertex",
    "amazon-bedrock",
    "azure",
    "github-models",
    "cloudflare-ai-gateway",
];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct OfficialModelPrice {
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub cache_read_per_million: f64,
    pub cache_write_per_million: f64,
}

impl OfficialModelPrice {
    pub const fn new(input: f64, output: f64, cache_read: f64, cache_write: f64) -> Self {
        Self {
            input_per_million: input,
            output_per_million: output,
            cache_read_per_million: cache_read,
            cache_write_per_million: cache_write,
        }
    }

    pub fn from_fallback(settings: &TokenPricingSettings) -> Self {
        Self {
            input_per_million: settings.input_per_million,
            output_per_million: settings.output_per_million,
            cache_read_per_million: settings.cache_read_per_million,
            cache_write_per_million: settings.cache_write_per_million,
        }
    }

    pub fn estimate_cost_usd(
        self,
        input_tokens: i64,
        output_tokens: i64,
        cache_read_tokens: i64,
        cache_write_tokens: i64,
    ) -> f64 {
        let input = input_tokens.max(0) as f64 / 1_000_000.0 * self.input_per_million;
        let output = output_tokens.max(0) as f64 / 1_000_000.0 * self.output_per_million;
        let cache_read =
            cache_read_tokens.max(0) as f64 / 1_000_000.0 * self.cache_read_per_million;
        let cache_write =
            cache_write_tokens.max(0) as f64 / 1_000_000.0 * self.cache_write_per_million;
        let total = input + output + cache_read + cache_write;
        if total.is_finite() && total > 0.0 {
            total
        } else {
            0.0
        }
    }

    pub fn estimate_cost_cents(
        self,
        input_tokens: i64,
        output_tokens: i64,
        cache_read_tokens: i64,
        cache_write_tokens: i64,
    ) -> f64 {
        self.estimate_cost_usd(
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
        ) * 100.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResolvedModelPrice {
    pub unit_price: OfficialModelPrice,
    pub pricing_source: String,
    pub matched_official: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OfficialPricingSnapshot {
    pub synced_at_ms: i64,
    pub source: String,
    pub models: BTreeMap<String, OfficialModelPrice>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OfficialPricingStatus {
    pub synced_at_ms: Option<i64>,
    pub source: String,
    pub model_count: usize,
}

#[derive(Clone)]
pub struct OfficialPricingCatalog {
    store: Store,
    clients: NetworkClients,
    snapshot: Arc<RwLock<OfficialPricingSnapshot>>,
}

impl OfficialPricingCatalog {
    pub fn empty(store: Store, clients: NetworkClients) -> Self {
        Self {
            store,
            clients,
            snapshot: Arc::new(RwLock::new(OfficialPricingSnapshot::default())),
        }
    }

    pub async fn load(store: Store, clients: NetworkClients) -> Self {
        let loaded = store
            .official_pricing_snapshot()
            .await
            .ok()
            .flatten()
            .map(normalize_snapshot)
            .unwrap_or_default();
        Self {
            store,
            clients,
            snapshot: Arc::new(RwLock::new(loaded)),
        }
    }

    pub fn spawn_background_sync(&self) {
        let catalog = self.clone();
        tokio::spawn(async move {
            loop {
                let (empty, stale) = {
                    let guard = catalog.snapshot.read();
                    let empty = guard.models.is_empty();
                    let stale = empty || now_ms() - guard.synced_at_ms >= STALE_AFTER_MS;
                    (empty, stale)
                };
                if stale {
                    match catalog.sync_now().await {
                        Ok(status) => {
                            tracing::info!(
                                source = %status.source,
                                model_count = status.model_count,
                                "synced upstream official model pricing catalog"
                            );
                        }
                        Err(error) => {
                            tracing::warn!(%error, "background official pricing sync failed");
                            tokio::time::sleep(if empty {
                                RETRY_EMPTY_INTERVAL
                            } else {
                                BACKGROUND_CHECK_INTERVAL
                            })
                            .await;
                            continue;
                        }
                    }
                }
                tokio::time::sleep(BACKGROUND_CHECK_INTERVAL).await;
            }
        });
    }

    pub fn status(&self) -> OfficialPricingStatus {
        let guard = self.snapshot.read();
        if guard.models.is_empty() {
            OfficialPricingStatus {
                synced_at_ms: None,
                source: String::new(),
                model_count: 0,
            }
        } else {
            OfficialPricingStatus {
                synced_at_ms: Some(guard.synced_at_ms),
                source: guard.source.clone(),
                model_count: guard.models.len(),
            }
        }
    }

    pub fn resolve(&self, model_name: &str, fallback: &TokenPricingSettings) -> OfficialModelPrice {
        let guard = self.snapshot.read();
        resolve_model_price(model_name, &guard.models, fallback)
    }

    pub fn resolve_call(
        &self,
        model_id: &str,
        display_name: &str,
        fast: bool,
        fallback: &TokenPricingSettings,
    ) -> ResolvedModelPrice {
        let guard = self.snapshot.read();
        resolve_call_price(
            model_id,
            display_name,
            fast,
            &guard.models,
            &guard.source,
            fallback,
        )
    }

    pub async fn sync_now(&self) -> Result<OfficialPricingStatus> {
        let client = self.clients.default_client().await?;
        let (source, models) = match fetch_models_dev(&client).await {
            Ok(models) if !models.is_empty() => ("models.dev".to_owned(), models),
            first_err => {
                if let Err(error) = &first_err {
                    tracing::warn!(%error, "models.dev official pricing sync failed; trying litellm fallback");
                }
                let fallback_models = fetch_litellm_pricing(&client).await?;
                if fallback_models.is_empty() {
                    return Err(Error::provider(
                        "official pricing sync returned no model prices".into(),
                    ));
                }
                ("litellm".to_owned(), fallback_models)
            }
        };

        let snapshot = OfficialPricingSnapshot {
            synced_at_ms: now_ms(),
            source,
            models,
        };
        self.store.set_official_pricing_snapshot(&snapshot).await?;
        *self.snapshot.write() = snapshot;
        Ok(self.status())
    }
}

fn normalize_snapshot(mut snapshot: OfficialPricingSnapshot) -> OfficialPricingSnapshot {
    let mut normalized = BTreeMap::new();
    for (key, price) in &snapshot.models {
        let slug = canonical_catalog_slug(key);
        if !slug.is_empty() && key != &slug {
            normalized.entry(slug).or_insert(*price);
        }
    }
    for (key, price) in snapshot.models {
        let slug = canonical_catalog_slug(&key);
        if !slug.is_empty() && key == slug {
            normalized.insert(slug, price);
        }
    }
    snapshot.models = normalized;
    snapshot
}

fn canonical_catalog_slug(model_id: &str) -> String {
    normalize_slug(
        model_id
            .rsplit_once('/')
            .map(|(_, t)| t)
            .unwrap_or(model_id),
    )
    .replace('.', "-")
}

pub fn resolve_model_price(
    model_name: &str,
    synced: &BTreeMap<String, OfficialModelPrice>,
    fallback: &TokenPricingSettings,
) -> OfficialModelPrice {
    resolve_from_table(model_name, synced)
        .unwrap_or_else(|| OfficialModelPrice::from_fallback(fallback))
}

pub fn resolve_call_price(
    model_id: &str,
    display_name: &str,
    fast: bool,
    synced: &BTreeMap<String, OfficialModelPrice>,
    source: &str,
    fallback: &TokenPricingSettings,
) -> ResolvedModelPrice {
    let official_source = if source.trim().is_empty() {
        "models.dev".to_owned()
    } else {
        source.to_owned()
    };

    if !synced.is_empty() {
        if fast {
            for raw in [model_id, display_name] {
                if raw.trim().is_empty() {
                    continue;
                }
                if let Some(price) = resolve_fast_exact(raw, synced) {
                    return ResolvedModelPrice {
                        unit_price: price,
                        pricing_source: official_source,
                        matched_official: true,
                    };
                }
            }
        }
        for raw in [model_id, display_name] {
            if raw.trim().is_empty() {
                continue;
            }
            if let Some(price) = resolve_from_table(raw, synced) {
                return ResolvedModelPrice {
                    unit_price: price,
                    pricing_source: official_source,
                    matched_official: true,
                };
            }
        }
    }

    ResolvedModelPrice {
        unit_price: OfficialModelPrice::from_fallback(fallback),
        pricing_source: "fallback".to_owned(),
        matched_official: false,
    }
}

fn resolve_fast_exact(
    model_name: &str,
    synced: &BTreeMap<String, OfficialModelPrice>,
) -> Option<OfficialModelPrice> {
    for key in candidate_keys(model_name) {
        let fast_key = if key.ends_with("-fast") {
            key
        } else {
            format!("{key}-fast")
        };
        if let Some(price) = synced.get(&fast_key) {
            return Some(*price);
        }
    }
    None
}

fn resolve_from_table(
    model_name: &str,
    synced: &BTreeMap<String, OfficialModelPrice>,
) -> Option<OfficialModelPrice> {
    if synced.is_empty() {
        return None;
    }
    let candidates = candidate_keys(model_name);
    for key in &candidates {
        if let Some(price) = synced.get(key) {
            return Some(*price);
        }
    }
    fuzzy_lookup(&candidates, synced)
}

fn fuzzy_lookup(
    candidates: &[String],
    table: &BTreeMap<String, OfficialModelPrice>,
) -> Option<OfficialModelPrice> {
    let mut best: Option<(usize, usize, OfficialModelPrice)> = None;
    for candidate in candidates {
        if candidate.len() < 4 {
            continue;
        }
        let candidate_fast = candidate.ends_with("-fast");
        for (key, price) in table {
            if key.len() < 4 {
                continue;
            }
            if key.ends_with("-fast") && !candidate_fast {
                continue;
            }
            let score = if key.len() > candidate.len()
                && key.ends_with(candidate.as_str())
                && key.as_bytes()[key.len() - candidate.len() - 1] == b'-'
            {
                candidate.len() + 20
            } else if candidate.len() > key.len()
                && candidate.starts_with(key.as_str())
                && candidate.as_bytes()[key.len()] == b'-'
            {
                key.len()
            } else if key.len() > candidate.len()
                && key.starts_with(candidate.as_str())
                && key.as_bytes()[candidate.len()] == b'-'
            {
                candidate.len()
            } else {
                0
            };
            if score > 0 {
                let len_diff = key.len().abs_diff(candidate.len());
                let better = match best {
                    None => true,
                    Some((best_score, best_diff, _)) => {
                        score > best_score || (score == best_score && len_diff < best_diff)
                    }
                };
                if better {
                    best = Some((score, len_diff, *price));
                }
            }
        }
    }
    best.map(|(_, _, price)| price)
}

fn candidate_keys(raw: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return keys;
    }
    let stripped = trimmed
        .rsplit_once('/')
        .map(|(_, tail)| tail)
        .unwrap_or(&trimmed);

    let normalized = normalize_slug(stripped);
    push_unique(&mut keys, normalized.clone());

    let dash_only = normalized.replace('.', "-");
    push_unique(&mut keys, dash_only.clone());

    let base = strip_variant_suffix(&normalized);
    push_unique(&mut keys, base.clone());
    let base_dash = base.replace('.', "-");
    push_unique(&mut keys, base_dash.clone());

    if let Some(compact_version) = collapse_minor_version(&base) {
        push_unique(&mut keys, compact_version.clone());
        push_unique(&mut keys, compact_version.replace('.', "-"));
    }
    if let Some(compact_dash) = collapse_minor_version(&base_dash) {
        push_unique(&mut keys, compact_dash);
    }

    keys
}

fn normalize_slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn strip_date_suffix(slug: &str) -> Option<&str> {
    let bytes = slug.as_bytes();
    if bytes.len() > 9 {
        let split = bytes.len() - 9;
        if bytes[split] == b'-'
            && bytes[split + 1] == b'2'
            && bytes[split + 2] == b'0'
            && bytes[split + 1..].iter().all(u8::is_ascii_digit)
        {
            return Some(&slug[..split]);
        }
    }
    if bytes.len() > 11 {
        let split = bytes.len() - 11;
        let tail = &bytes[split..];
        if tail[0] == b'-'
            && tail[1] == b'2'
            && tail[2] == b'0'
            && tail[3].is_ascii_digit()
            && tail[4].is_ascii_digit()
            && tail[5] == b'-'
            && tail[6].is_ascii_digit()
            && tail[7].is_ascii_digit()
            && tail[8] == b'-'
            && tail[9].is_ascii_digit()
            && tail[10].is_ascii_digit()
        {
            return Some(&slug[..split]);
        }
    }
    None
}

fn strip_variant_suffix(slug: &str) -> String {
    let mut current = slug.to_owned();
    loop {
        let stripped = current
            .strip_suffix("-xhigh")
            .or_else(|| current.strip_suffix("-high"))
            .or_else(|| current.strip_suffix("-medium"))
            .or_else(|| current.strip_suffix("-low"))
            .or_else(|| current.strip_suffix("-max"))
            .or_else(|| current.strip_suffix("-fast"))
            .or_else(|| current.strip_suffix("-thinking"))
            .or_else(|| current.strip_suffix("-reasoning"))
            .or_else(|| current.strip_suffix("-preview"))
            .or_else(|| current.strip_suffix("-latest"))
            .or_else(|| strip_date_suffix(&current));
        match stripped {
            Some(next) if !next.is_empty() => current = next.to_owned(),
            _ => break,
        }
    }
    current
}

fn collapse_minor_version(slug: &str) -> Option<String> {
    let bytes = slug.as_bytes();
    for i in 1..bytes.len().saturating_sub(1) {
        if (bytes[i] == b'.' || bytes[i] == b'-')
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
        {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let minor_len = end - (i + 1);
            let boundary_ok = end == bytes.len() || bytes[end] == b'-' || bytes[end] == b'.';
            if minor_len <= 2 && boundary_ok {
                let mut collapsed = String::with_capacity(slug.len());
                collapsed.push_str(&slug[..i]);
                collapsed.push_str(&slug[end..]);
                return Some(collapsed);
            }
        }
    }
    None
}

fn push_unique(target: &mut Vec<String>, value: String) {
    if !value.is_empty() && !target.iter().any(|existing| existing == &value) {
        target.push(value);
    }
}

async fn fetch_models_dev(
    client: &reqwest::Client,
) -> Result<BTreeMap<String, OfficialModelPrice>> {
    let response = client
        .get(MODELS_DEV_API_URL)
        .timeout(SYNC_TIMEOUT)
        .header(
            "User-Agent",
            format!("PrismGate/{}", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await
        .map_err(|error| Error::provider(format!("models.dev request failed: {error}")))?;
    if !response.status().is_success() {
        return Err(Error::provider(format!(
            "models.dev returned HTTP {}",
            response.status().as_u16()
        )));
    }
    let root: Value = response
        .json()
        .await
        .map_err(|error| Error::provider(format!("models.dev invalid JSON: {error}")))?;
    Ok(parse_models_dev_catalog(&root))
}

fn parse_models_dev_catalog(root: &Value) -> BTreeMap<String, OfficialModelPrice> {
    let mut prices = BTreeMap::new();
    let Some(providers) = root.as_object() else {
        return prices;
    };

    for (provider_id, provider) in providers {
        if PRIORITY_PROVIDERS.contains(&provider_id.as_str())
            || AGGREGATOR_PROVIDERS.contains(&provider_id.as_str())
        {
            continue;
        }
        collect_models_dev_provider(provider, &mut prices, false);
    }
    for provider_id in AGGREGATOR_PROVIDERS {
        if let Some(provider) = providers.get(provider_id) {
            collect_models_dev_provider(provider, &mut prices, true);
        }
    }
    for provider_id in PRIORITY_PROVIDERS {
        if let Some(provider) = providers.get(provider_id) {
            collect_models_dev_provider(provider, &mut prices, true);
        }
    }
    prices
}

fn collect_models_dev_provider(
    provider: &Value,
    out: &mut BTreeMap<String, OfficialModelPrice>,
    overwrite: bool,
) {
    let Some(models) = provider.get("models").and_then(Value::as_object) else {
        return;
    };
    for (model_id, entry) in models {
        if model_id.to_ascii_lowercase().contains(":free") {
            continue;
        }
        let Some(cost) = entry.get("cost").and_then(Value::as_object) else {
            continue;
        };
        let input = cost.get("input").and_then(Value::as_f64).unwrap_or(0.0);
        let output = cost.get("output").and_then(Value::as_f64).unwrap_or(0.0);
        if input < 0.0 || output < 0.0 || (input <= 0.0 && output <= 0.0) {
            continue;
        }
        let cache_read = cost
            .get("cache_read")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let cache_write = cost
            .get("cache_write")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let price = OfficialModelPrice::new(input, output, cache_read, cache_write);
        let slug = canonical_catalog_slug(model_id);
        if slug.is_empty() {
            continue;
        }
        if overwrite || !out.contains_key(&slug) {
            out.insert(slug, price);
        }
    }
}

async fn fetch_litellm_pricing(
    client: &reqwest::Client,
) -> Result<BTreeMap<String, OfficialModelPrice>> {
    let response = client
        .get(LITELLM_PRICING_URL)
        .timeout(SYNC_TIMEOUT)
        .header(
            "User-Agent",
            format!("PrismGate/{}", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await
        .map_err(|error| Error::provider(format!("litellm pricing request failed: {error}")))?;
    if !response.status().is_success() {
        return Err(Error::provider(format!(
            "litellm pricing returned HTTP {}",
            response.status().as_u16()
        )));
    }
    let root: Value = response
        .json()
        .await
        .map_err(|error| Error::provider(format!("litellm pricing invalid JSON: {error}")))?;
    let mut out = BTreeMap::new();
    let Some(map) = root.as_object() else {
        return Ok(out);
    };
    for (model_id, entry) in map {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let input = obj
            .get("input_cost_per_token")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            * 1_000_000.0;
        let output = obj
            .get("output_cost_per_token")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            * 1_000_000.0;
        if input < 0.0 || output < 0.0 || (input <= 0.0 && output <= 0.0) {
            continue;
        }
        let cache_read = (obj
            .get("cache_read_input_token_cost")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            * 1_000_000.0)
            .max(0.0);
        let cache_write = (obj
            .get("cache_creation_input_token_cost")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            * 1_000_000.0)
            .max(0.0);
        let slug = canonical_catalog_slug(model_id);
        if slug.is_empty() {
            continue;
        }
        let direct = !model_id.contains('/');
        let price = OfficialModelPrice::new(input, output, cache_read, cache_write);
        if direct || !out.contains_key(&slug) {
            out.insert(slug, price);
        }
    }
    Ok(out)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_synced_upstream_prices_without_hardcoded_models() {
        let fallback = TokenPricingSettings::default();
        let synced = parse_models_dev_catalog(&json!({
            "anthropic": {
                "models": {
                    "claude-opus-5-5": {
                        "cost": { "input": 4.0, "output": 20.0, "cache_read": 0.2, "cache_write": 5.0 }
                    },
                    "claude-fable-5-2": {
                        "cost": { "input": 8.0, "output": 40.0, "cache_read": 0.2, "cache_write": 10.0 }
                    }
                }
            },
            "openai": {
                "models": {
                    "gpt-6.3-astra": {
                        "cost": { "input": 8.0, "output": 40.0, "cache_read": 0.4, "cache_write": 10.0 }
                    },
                    "gpt-6-3-astra-fast": {
                        "cost": { "input": 16.0, "output": 80.0, "cache_read": 0.8, "cache_write": 20.0 }
                    }
                }
            },
            "google": {
                "models": {
                    "gemini-4-neon": {
                        "cost": { "input": 3.0, "output": 15.0, "cache_read": 0.15 }
                    }
                }
            },
            "deepseek": {
                "models": {
                    "DeepSeek-V4-Flash": {
                        "cost": { "input": 0.15, "output": 0.6, "cache_read": 0.003 }
                    }
                }
            }
        }));

        assert_eq!(
            resolve_model_price("GPT 6.3 astra", &synced, &fallback).input_per_million,
            8.0
        );
        assert_eq!(
            resolve_model_price("opus 5.5", &synced, &fallback).input_per_million,
            4.0
        );
        assert_eq!(
            resolve_model_price("claude-fable-5.2", &synced, &fallback).output_per_million,
            40.0
        );
        assert_eq!(
            resolve_model_price("group/deepseek-v4.1-flash", &synced, &fallback).input_per_million,
            0.15
        );
        assert_eq!(
            resolve_model_price("group/deepseek-v4-1-flash", &synced, &fallback).input_per_million,
            0.15
        );
        assert_eq!(
            resolve_model_price("agy-cli/gemini-4-neon", &synced, &fallback).input_per_million,
            3.0
        );
        let fast_resolved = resolve_call_price(
            "codex/gpt-6.3-astra",
            "GPT 6.3 astra",
            true,
            &synced,
            "models.dev",
            &fallback,
        );
        assert!(fast_resolved.matched_official);
        assert_eq!(fast_resolved.unit_price.input_per_million, 16.0);
        let standard_resolved = resolve_call_price(
            "codex/gpt-6.3-astra",
            "GPT 6.3 astra",
            false,
            &synced,
            "models.dev",
            &fallback,
        );
        assert_eq!(standard_resolved.unit_price.input_per_million, 8.0);
        assert_eq!(
            resolve_model_price("unknown-model", &BTreeMap::new(), &fallback),
            OfficialModelPrice::from_fallback(&fallback)
        );
    }

    #[test]
    fn normalizes_mixed_case_persisted_snapshots() {
        let mut models = BTreeMap::new();
        models.insert(
            "DeepSeek-V4-1-Flash".to_owned(),
            OfficialModelPrice::new(0.15, 0.6, 0.003, 0.0),
        );
        let snapshot = normalize_snapshot(OfficialPricingSnapshot {
            synced_at_ms: 1,
            source: "models.dev".to_owned(),
            models,
        });
        assert!(snapshot.models.contains_key("deepseek-v4-1-flash"));
        assert_eq!(
            resolve_model_price(
                "group/deepseek-v4-1-flash",
                &snapshot.models,
                &TokenPricingSettings::default()
            )
            .input_per_million,
            0.15
        );
    }

    #[test]
    fn prefers_direct_official_providers_over_aggregators_and_resellers() {
        let payload = json!({
            "random-reseller": {
                "models": {
                    "example-model": {
                        "cost": { "input": 99.0, "output": 199.0 }
                    },
                    "agg-model": {
                        "cost": { "input": 50.0, "output": 100.0 }
                    }
                }
            },
            "openrouter": {
                "models": {
                    "agg-model": {
                        "cost": { "input": 2.0, "output": 8.0 }
                    }
                }
            },
            "anthropic": {
                "models": {
                    "example-model": {
                        "cost": { "input": 4.0, "output": 20.0, "cache_read": 0.2, "cache_write": 5.0 }
                    }
                }
            }
        });
        let parsed = parse_models_dev_catalog(&payload);
        let item = parsed.get("example-model").unwrap();
        assert_eq!(item.input_per_million, 4.0);
        assert_eq!(item.output_per_million, 20.0);
        assert_eq!(item.cache_read_per_million, 0.2);
        assert_eq!(item.cache_write_per_million, 5.0);
        assert_eq!(parsed.get("agg-model").unwrap().input_per_million, 2.0);
    }
}
