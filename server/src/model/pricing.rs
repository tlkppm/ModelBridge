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
            .unwrap_or_default();
        Self {
            store,
            clients,
            snapshot: Arc::new(RwLock::new(loaded)),
        }
    }

    pub fn spawn_background_sync(&self) {
        let stale = {
            let guard = self.snapshot.read();
            guard.models.is_empty() || now_ms() - guard.synced_at_ms >= STALE_AFTER_MS
        };
        if !stale {
            return;
        }
        let catalog = self.clone();
        tokio::spawn(async move {
            if let Err(error) = catalog.sync_now().await {
                tracing::debug!(%error, "background official model pricing sync skipped");
            }
        });
    }

    pub fn status(&self) -> OfficialPricingStatus {
        let guard = self.snapshot.read();
        if guard.models.is_empty() {
            OfficialPricingStatus {
                synced_at_ms: None,
                source: "unsynced".into(),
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

pub fn resolve_model_price(
    model_name: &str,
    synced: &BTreeMap<String, OfficialModelPrice>,
    fallback: &TokenPricingSettings,
) -> OfficialModelPrice {
    if synced.is_empty() {
        return OfficialModelPrice::from_fallback(fallback);
    }
    let candidates = candidate_keys(model_name);
    for key in &candidates {
        if let Some(price) = synced.get(key) {
            return *price;
        }
    }
    if let Some(price) = fuzzy_lookup(&candidates, synced) {
        return price;
    }
    OfficialModelPrice::from_fallback(fallback)
}

fn fuzzy_lookup(
    candidates: &[String],
    table: &BTreeMap<String, OfficialModelPrice>,
) -> Option<OfficialModelPrice> {
    let mut best: Option<(usize, OfficialModelPrice)> = None;
    for candidate in candidates {
        if candidate.len() < 4 {
            continue;
        }
        for (key, price) in table {
            if key.len() < 4 {
                continue;
            }
            let score = if key.ends_with(candidate.as_str())
                && key.as_bytes()[key.len() - candidate.len() - 1] == b'-'
            {
                candidate.len() + 20
            } else if candidate.starts_with(key.as_str()) || key.starts_with(candidate.as_str()) {
                key.len().min(candidate.len())
            } else {
                0
            };
            if score > 0 && best.is_none_or(|(best_score, _)| score > best_score) {
                best = Some((score, *price));
            }
        }
    }
    best.map(|(_, price)| price)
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
    push_unique(&mut keys, dash_only);

    let base = strip_variant_suffix(&normalized);
    push_unique(&mut keys, base.clone());
    push_unique(&mut keys, base.replace('.', "-"));

    if let Some(compact_version) = collapse_minor_version(&base) {
        push_unique(&mut keys, compact_version.clone());
        push_unique(&mut keys, compact_version.replace('.', "-"));
    }

    keys
}

fn normalize_slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            out.push(ch);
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
            .or_else(|| current.strip_suffix("-latest"));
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
        if bytes[i] == b'.' && bytes[i - 1].is_ascii_digit() && bytes[i + 1].is_ascii_digit() {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let mut collapsed = String::with_capacity(slug.len());
            collapsed.push_str(&slug[..i]);
            collapsed.push_str(&slug[end..]);
            return Some(collapsed);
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
        if PRIORITY_PROVIDERS.contains(&provider_id.as_str()) {
            continue;
        }
        collect_models_dev_provider(provider, &mut prices, false);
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
        let Some(cost) = entry.get("cost").and_then(Value::as_object) else {
            continue;
        };
        let input = cost.get("input").and_then(Value::as_f64).unwrap_or(0.0);
        let output = cost.get("output").and_then(Value::as_f64).unwrap_or(0.0);
        if input <= 0.0 && output <= 0.0 {
            continue;
        }
        let cache_read = cost
            .get("cache_read")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let cache_write = cost
            .get("cache_write")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let price = OfficialModelPrice::new(input, output, cache_read, cache_write);
        let slug = normalize_slug(
            model_id
                .rsplit_once('/')
                .map(|(_, t)| t)
                .unwrap_or(model_id),
        )
        .replace('.', "-");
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
        if input <= 0.0 && output <= 0.0 {
            continue;
        }
        let cache_read = obj
            .get("cache_read_input_token_cost")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            * 1_000_000.0;
        let cache_write = obj
            .get("cache_creation_input_token_cost")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            * 1_000_000.0;
        let slug = normalize_slug(
            model_id
                .rsplit_once('/')
                .map(|(_, t)| t)
                .unwrap_or(model_id),
        )
        .replace('.', "-");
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
                    }
                }
            },
            "deepseek": {
                "models": {
                    "deepseek-v4-flash": {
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
            resolve_model_price("unknown-model", &BTreeMap::new(), &fallback),
            OfficialModelPrice::from_fallback(&fallback)
        );
    }

    #[test]
    fn prefers_direct_official_providers_over_resellers() {
        let payload = json!({
            "reseller": {
                "models": {
                    "example-model": {
                        "cost": { "input": 99.0, "output": 199.0 }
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
    }
}
