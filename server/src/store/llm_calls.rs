//! Persists provider call payloads, timing, and usage.
use std::borrow::Cow;

use serde_json::Value;
use sqlx::Row;

use crate::{
    model::{LlmCallRequest, LlmCallResponseChunk, LlmCallSummary, NewLlmCall, Usage},
    Result,
};

use super::{compression, now_ms, Store};

const MIN_OMITTED_BASE64_BYTES: usize = 256;
const EMBEDDED_DATA_URL_SCAN_MIN_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelUsageRow {
    pub model_label: String,
    pub model_id: String,
    pub call_count: i64,
    pub fresh_input_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyModelUsageRow {
    pub day_start_ms: i64,
    pub category: String,
    pub model_id: String,
    pub fresh_input_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContextUsageAnchor {
    pub(crate) context_input_tokens: u64,
    pub(crate) message_count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct BufferedLlmChunk {
    pub(crate) seq: i64,
    pub(crate) elapsed_ms: i64,
    pub(crate) data: Option<Vec<u8>>,
    pub(crate) byte_count: usize,
}

impl BufferedLlmChunk {
    pub(crate) fn new(seq: i64, elapsed_ms: i64, data: &[u8]) -> Self {
        Self {
            seq,
            elapsed_ms,
            data: Some(data.to_vec()),
            byte_count: data.len(),
        }
    }

    pub(crate) fn metrics(seq: i64, elapsed_ms: i64, byte_count: usize) -> Self {
        Self {
            seq,
            elapsed_ms,
            data: None,
            byte_count,
        }
    }
}

impl Store {
    pub async fn detailed_logging(&self) -> Result<bool> {
        let value: String = sqlx::query_scalar(
            "SELECT value_json FROM service_settings WHERE setting_key = 'llm_detailed_logging'",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(serde_json::from_str(&value)?)
    }

    pub async fn set_detailed_logging(&self, enabled: bool) -> Result<()> {
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES ('llm_detailed_logging', ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(serde_json::to_string(&enabled)?)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn start_llm_call(&self, call: &NewLlmCall) -> Result<()> {
        let _write = self.writes.lock().await;
        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO llm_calls(
                call_id, run_id, conversation_id, provider_call_index, model_hash,
                provider_type, provider_url, request_type, request_url, model_id, display_name,
                reasoning_effort, fast, status,
                created_at_ms, request_started_at_ms, queue_ms, message_count, tool_count, detailed
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'running', ?, ?, 0, ?, ?, ?)"#,
        )
        .bind(&call.call_id)
        .bind(&call.run_id)
        .bind(&call.conversation_id)
        .bind(call.provider_call_index)
        .bind(&call.model_hash)
        .bind(call.provider_type.as_str())
        .bind(&call.provider_url)
        .bind(call.request_type.as_str())
        .bind(&call.request_url)
        .bind(&call.model_id)
        .bind(&call.display_name)
        .bind(&call.reasoning_effort)
        .bind(call.fast)
        .bind(now)
        .bind(now)
        .bind(call.message_count as i64)
        .bind(call.tool_count as i64)
        .bind(call.detailed)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn record_llm_request(
        &self,
        call_id: &str,
        headers: &serde_json::Value,
        body: &serde_json::Value,
        detailed: bool,
    ) -> Result<()> {
        let body_json = serde_json::to_vec(body)?;
        let raw_byte_count = body_json.len() as i64;
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if detailed {
            let headers = compression::encode(&serde_json::to_vec(headers)?)?;
            let stored_body = match sanitize_recorded_request_body(body) {
                Cow::Borrowed(_) => body_json,
                Cow::Owned(sanitized) => serde_json::to_vec(&sanitized)?,
            };
            let body = compression::encode(&stored_body)?;
            sqlx::query("INSERT INTO llm_call_requests(call_id, headers_data, body_data, headers_encoding, body_encoding, byte_count) SELECT ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM llm_calls WHERE call_id = ?)")
                .bind(call_id)
                .bind(&headers.data)
                .bind(&body.data)
                .bind(headers.encoding)
                .bind(body.encoding)
                .bind(raw_byte_count)
                .bind(call_id)
                .execute(&mut *transaction)
                .await?;
        }
        sqlx::query("UPDATE llm_calls SET request_bytes = ? WHERE call_id = ?")
            .bind(raw_byte_count)
            .bind(call_id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn record_llm_response_headers(
        &self,
        call_id: &str,
        elapsed_ms: i64,
        http_status: u16,
    ) -> Result<()> {
        let _write = self.writes.lock().await;
        sqlx::query("UPDATE llm_calls SET response_headers_at_ms = ?, ttfb_ms = ?, http_status = ? WHERE call_id = ?")
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(http_status as i64)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_chunk(
        &self,
        call_id: &str,
        seq: i64,
        elapsed_ms: i64,
        data: &[u8],
        detailed: bool,
    ) -> Result<()> {
        let chunk = if detailed {
            BufferedLlmChunk::new(seq, elapsed_ms, data)
        } else {
            BufferedLlmChunk::metrics(seq, elapsed_ms, data.len())
        };
        self.record_llm_chunks(call_id, &[chunk], detailed).await
    }

    pub(crate) async fn record_llm_chunks(
        &self,
        call_id: &str,
        chunks: &[BufferedLlmChunk],
        detailed: bool,
    ) -> Result<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let byte_count = chunks
            .iter()
            .map(|chunk| chunk.byte_count as i64)
            .sum::<i64>();
        let event_count = chunks.len() as i64;
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if detailed {
            for chunk in chunks {
                let data = chunk.data.as_deref().ok_or_else(|| {
                    crate::Error::Store("detailed LLM chunk is missing payload data".into())
                })?;
                let encoded = compression::encode(data)?;
                sqlx::query("INSERT INTO llm_call_response_chunks(call_id, seq, received_offset_ms, data, byte_count, encoding) SELECT ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM llm_calls WHERE call_id = ?)")
                    .bind(call_id)
                    .bind(chunk.seq)
                    .bind(chunk.elapsed_ms)
                    .bind(&encoded.data)
                    .bind(chunk.byte_count as i64)
                    .bind(encoded.encoding)
                    .bind(call_id)
                    .execute(&mut *transaction)
                    .await?;
            }
        }
        sqlx::query("UPDATE llm_calls SET first_event_at_ms = COALESCE(first_event_at_ms, ?), response_bytes = response_bytes + ?, stream_event_count = stream_event_count + ? WHERE call_id = ?")
            .bind(now_ms())
            .bind(byte_count)
            .bind(event_count)
            .bind(call_id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn record_llm_first_valid_response(
        &self,
        call_id: &str,
        elapsed_ms: i64,
    ) -> Result<()> {
        let _write = self.writes.lock().await;
        sqlx::query("UPDATE llm_calls SET first_valid_response_at_ms = COALESCE(first_valid_response_at_ms, ?), ttfr_ms = COALESCE(ttfr_ms, ?) WHERE call_id = ?")
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_first_text(&self, call_id: &str, elapsed_ms: i64) -> Result<()> {
        let _write = self.writes.lock().await;
        sqlx::query("UPDATE llm_calls SET first_text_at_ms = COALESCE(first_text_at_ms, ?), ttft_ms = COALESCE(ttft_ms, ?) WHERE call_id = ?")
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_usage(&self, call_id: &str, usage: Usage) -> Result<()> {
        let usage_json = serde_json::to_string(&usage)?;
        let _write = self.writes.lock().await;
        sqlx::query("UPDATE llm_calls SET input_tokens = ?, output_tokens = ?, total_tokens = ?, cache_read_tokens = ?, cache_write_tokens = ?, reasoning_tokens = ?, usage_json = ? WHERE call_id = ?")
            .bind(as_i64(usage.input_tokens))
            .bind(as_i64(usage.output_tokens))
            .bind(as_i64(usage.total_tokens))
            .bind(as_i64(usage.cache_read_tokens))
            .bind(as_i64(usage.cache_write_tokens))
            .bind(as_i64(usage.reasoning_tokens))
            .bind(usage_json)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn finish_llm_call(
        &self,
        call_id: &str,
        status: &str,
        finish_reason: Option<&str>,
        elapsed_ms: i64,
        error_kind: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let _write = self.writes.lock().await;
        sqlx::query("UPDATE llm_calls SET status = ?, finish_reason = ?, finished_at_ms = ?, duration_ms = ?, error_kind = ?, error_message = ? WHERE call_id = ? AND status = 'running'")
            .bind(status)
            .bind(finish_reason)
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(error_kind)
            .bind(error_message)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        drop(_write);
        self.maybe_schedule_observability_prune();
        Ok(())
    }

    pub(crate) async fn latest_context_usage(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ContextUsageAnchor>> {
        let row = sqlx::query(
            "SELECT usage_json, message_count FROM llm_calls
             WHERE conversation_id = ?
               AND json_extract(usage_json, '$.context_input_tokens') IS NOT NULL
             ORDER BY created_at_ms DESC, rowid DESC
             LIMIT 1",
        )
        .bind(conversation_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let usage: Usage = serde_json::from_str(row.try_get("usage_json")?)?;
        let Some(context_input_tokens) = usage.context_input_tokens else {
            return Ok(None);
        };
        let message_count = row.try_get::<i64, _>("message_count")?;
        let Ok(message_count) = usize::try_from(message_count) else {
            return Ok(None);
        };
        Ok(Some(ContextUsageAnchor {
            context_input_tokens,
            message_count,
        }))
    }

    pub async fn llm_calls(&self, limit: i64) -> Result<Vec<LlmCallSummary>> {
        let rows = sqlx::query("SELECT * FROM llm_calls ORDER BY created_at_ms DESC LIMIT ?")
            .bind(limit.clamp(1, 500))
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(summary_from_row).collect()
    }

    pub async fn llm_call(&self, call_id: &str) -> Result<Option<LlmCallSummary>> {
        sqlx::query("SELECT * FROM llm_calls WHERE call_id = ?")
            .bind(call_id)
            .fetch_optional(&self.pool)
            .await?
            .map(summary_from_row)
            .transpose()
    }

    pub async fn llm_call_request(&self, call_id: &str) -> Result<Option<LlmCallRequest>> {
        let row = sqlx::query(
            "SELECT headers_data, body_data, headers_encoding, body_encoding, byte_count
             FROM llm_call_requests WHERE call_id = ?",
        )
        .bind(call_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            let headers_data: Vec<u8> = row.try_get("headers_data")?;
            let body_data: Vec<u8> = row.try_get("body_data")?;
            let headers_encoding: String = row.try_get("headers_encoding")?;
            let body_encoding: String = row.try_get("body_encoding")?;
            let headers = compression::decode(&headers_data, &headers_encoding)?;
            let body = compression::decode(&body_data, &body_encoding)?;
            Ok(LlmCallRequest {
                headers: serde_json::from_slice(&headers)?,
                body: serde_json::from_slice(&body)?,
                byte_count: row.try_get("byte_count")?,
            })
        })
        .transpose()
    }

    pub async fn llm_call_chunks(&self, call_id: &str) -> Result<Vec<LlmCallResponseChunk>> {
        let rows = sqlx::query("SELECT seq, received_offset_ms, data, byte_count, encoding FROM llm_call_response_chunks WHERE call_id = ? ORDER BY seq")
            .bind(call_id)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(LlmCallResponseChunk {
                    seq: row.try_get("seq")?,
                    received_offset_ms: row.try_get("received_offset_ms")?,
                    data: {
                        let compressed: Vec<u8> = row.try_get("data")?;
                        let encoding: String = row.try_get("encoding")?;
                        String::from_utf8_lossy(&compression::decode(&compressed, &encoding)?)
                            .into_owned()
                    },
                    byte_count: row.try_get("byte_count")?,
                })
            })
            .collect()
    }

    pub async fn model_usage_summary_between(
        &self,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<ModelUsageRow>> {
        let rows = sqlx::query(&format!(
            r#"SELECT
                COALESCE(NULLIF(TRIM(display_name), ''), NULLIF(TRIM(model_id), ''), 'unknown') AS model_label,
                COALESCE(MAX(NULLIF(TRIM(model_id), '')), '') AS model_id,
                COUNT(*) AS call_count,
                COALESCE(SUM({fresh_input}), 0) AS fresh_input_tokens,
                COALESCE(SUM(COALESCE(input_tokens, 0)), 0) AS input_tokens,
                COALESCE(SUM(COALESCE(output_tokens, 0)), 0) AS output_tokens,
                COALESCE(SUM(COALESCE(cache_read_tokens, 0)), 0) AS cache_read_tokens,
                COALESCE(SUM(COALESCE(cache_write_tokens, 0)), 0) AS cache_write_tokens
               FROM llm_calls
               WHERE created_at_ms >= ? AND created_at_ms < ?
               GROUP BY model_label
               ORDER BY (fresh_input_tokens + cache_read_tokens + cache_write_tokens + output_tokens) DESC"#,
            fresh_input = super::overview::fresh_input_sql(),
        ))
        .bind(start_ms)
        .bind(end_ms)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                Ok(ModelUsageRow {
                    model_label: row.try_get("model_label")?,
                    model_id: row.try_get("model_id")?,
                    call_count: row.try_get("call_count")?,
                    fresh_input_tokens: row.try_get::<i64, _>("fresh_input_tokens")?.max(0),
                    input_tokens: row.try_get("input_tokens")?,
                    output_tokens: row.try_get("output_tokens")?,
                    cache_read_tokens: row.try_get("cache_read_tokens")?,
                    cache_write_tokens: row.try_get("cache_write_tokens")?,
                })
            })
            .collect()
    }

    pub async fn daily_model_usage_between(
        &self,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<DailyModelUsageRow>> {
        let rows = sqlx::query(&format!(
            r#"SELECT
                ((created_at_ms / 86400000) * 86400000) AS day_start_ms,
                COALESCE(NULLIF(TRIM(display_name), ''), NULLIF(TRIM(model_id), ''), 'unknown') AS category,
                COALESCE(MAX(NULLIF(TRIM(model_id), '')), '') AS model_id,
                COALESCE(SUM({fresh_input}), 0) AS fresh_input_tokens,
                COALESCE(SUM(COALESCE(input_tokens, 0)), 0) AS input_tokens,
                COALESCE(SUM(COALESCE(output_tokens, 0)), 0) AS output_tokens,
                COALESCE(SUM(COALESCE(cache_read_tokens, 0)), 0) AS cache_read_tokens,
                COALESCE(SUM(COALESCE(cache_write_tokens, 0)), 0) AS cache_write_tokens
               FROM llm_calls
               WHERE created_at_ms >= ? AND created_at_ms < ?
               GROUP BY day_start_ms, category
               ORDER BY day_start_ms ASC, category ASC"#,
            fresh_input = super::overview::fresh_input_sql(),
        ))
        .bind(start_ms)
        .bind(end_ms)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                Ok(DailyModelUsageRow {
                    day_start_ms: row.try_get("day_start_ms")?,
                    category: row.try_get("category")?,
                    model_id: row.try_get("model_id")?,
                    fresh_input_tokens: row.try_get::<i64, _>("fresh_input_tokens")?.max(0),
                    input_tokens: row.try_get("input_tokens")?,
                    output_tokens: row.try_get("output_tokens")?,
                    cache_read_tokens: row.try_get("cache_read_tokens")?,
                    cache_write_tokens: row.try_get("cache_write_tokens")?,
                })
            })
            .collect()
    }
}

pub(super) fn sanitize_recorded_request_body(body: &Value) -> Cow<'_, Value> {
    if !contains_omittable_base64(body) {
        return Cow::Borrowed(body);
    }
    let mut sanitized = body.clone();
    omit_base64_in_value(&mut sanitized);
    Cow::Owned(sanitized)
}

fn contains_omittable_base64(value: &Value) -> bool {
    match value {
        Value::String(text) => is_omittable_data_url(text) || has_embedded_binary_data_url(text),
        Value::Array(items) => items.iter().any(contains_omittable_base64),
        Value::Object(map) => {
            if is_anthropic_base64_source(map) || has_inline_audio(map) {
                return true;
            }
            for (key, child) in map {
                if is_binary_base64_key(key) {
                    if let Value::String(text) = child {
                        if is_omittable_raw_base64(text) {
                            return true;
                        }
                    }
                }
                if contains_omittable_base64(child) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn omit_base64_in_value(value: &mut Value) {
    match value {
        Value::String(text) => {
            if let Some(replacement) = omit_data_url_string(text) {
                *text = replacement;
            } else if has_embedded_binary_data_url(text) {
                *text = omit_embedded_data_urls(text);
            }
        }
        Value::Array(items) => {
            for item in items {
                omit_base64_in_value(item);
            }
        }
        Value::Object(map) => {
            if has_inline_audio(map) {
                if let Some(Value::String(data)) = map
                    .get_mut("input_audio")
                    .and_then(|audio| audio.get_mut("data"))
                {
                    *data = format!("[omitted audio payload, bytes={}]", data.len());
                }
            }
            if is_anthropic_base64_source(map) {
                let media_type = map
                    .get("media_type")
                    .and_then(Value::as_str)
                    .unwrap_or("binary")
                    .to_owned();
                if let Some(Value::String(data)) = map.get_mut("data") {
                    let bytes = data.len();
                    *data = format!("[omitted base64 {media_type} payload; bytes={bytes}]");
                }
            }
            for (key, child) in map.iter_mut() {
                if is_binary_base64_key(key) {
                    if let Value::String(text) = child {
                        if is_omittable_raw_base64(text) {
                            let bytes = text.len();
                            *text = format!("[omitted base64 payload; bytes={bytes}]");
                            continue;
                        }
                    }
                }
                omit_base64_in_value(child);
            }
        }
        _ => {}
    }
}

fn has_inline_audio(map: &serde_json::Map<String, Value>) -> bool {
    map.get("input_audio")
        .and_then(|audio| audio.get("data"))
        .and_then(Value::as_str)
        .is_some_and(|data| !data.is_empty() && !data.starts_with("[omitted "))
}

fn is_anthropic_base64_source(map: &serde_json::Map<String, Value>) -> bool {
    map.get("type").and_then(Value::as_str) == Some("base64")
        && map
            .get("data")
            .and_then(Value::as_str)
            .is_some_and(is_omittable_raw_base64)
}

fn is_binary_base64_key(key: &str) -> bool {
    matches!(key, "image_data" | "imageData" | "b64_json" | "file_bytes")
}

fn is_omittable_raw_base64(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.len() >= MIN_OMITTED_BASE64_BYTES
        && !trimmed.starts_with("[omitted ")
        && !trimmed.starts_with("[base64 ")
}

fn is_binary_mime(mime: &str) -> bool {
    mime.starts_with("image/")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || mime == "application/octet-stream"
        || mime == "application/pdf"
}

fn is_omittable_data_url(text: &str) -> bool {
    omit_data_url_string(text).is_some()
}

fn omit_data_url_string(text: &str) -> Option<String> {
    let rest = text.strip_prefix("data:")?;
    let marker = rest.find(";base64,")?;
    let mime = &rest[..marker];
    if !is_binary_mime(mime) {
        return None;
    }
    let payload = &rest[marker + ";base64,".len()..];
    if payload.len() < MIN_OMITTED_BASE64_BYTES {
        return None;
    }
    Some(format!(
        "[omitted base64 {mime} payload; bytes={}]",
        payload.len()
    ))
}

fn has_embedded_binary_data_url(text: &str) -> bool {
    if text.len() < EMBEDDED_DATA_URL_SCAN_MIN_BYTES {
        return false;
    }
    for prefix in [
        "data:image/",
        "data:audio/",
        "data:video/",
        "data:application/octet-stream;base64,",
        "data:application/pdf;base64,",
    ] {
        if text.contains(prefix) && text.contains(";base64,") {
            return true;
        }
    }
    false
}

fn omit_embedded_data_urls(text: &str) -> String {
    let mut output = String::with_capacity(text.len().min(4096));
    let mut cursor = 0;
    while let Some(rel_start) = text[cursor..].find("data:") {
        let start = cursor + rel_start;
        output.push_str(&text[cursor..start]);
        let candidate = &text[start + "data:".len()..];
        let Some(marker) = candidate.find(";base64,") else {
            output.push_str("data:");
            cursor = start + "data:".len();
            continue;
        };
        let mime = &candidate[..marker];
        if marker > 64 || !is_binary_mime(mime) {
            output.push_str("data:");
            cursor = start + "data:".len();
            continue;
        }
        let payload_start = start + "data:".len() + marker + ";base64,".len();
        let payload_len = text[payload_start..]
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_')
            })
            .count();
        if payload_len >= MIN_OMITTED_BASE64_BYTES {
            output.push_str(&format!(
                "[omitted base64 {mime} payload; bytes={payload_len}]"
            ));
            cursor = payload_start + payload_len;
        } else {
            output.push_str("data:");
            cursor = start + "data:".len();
        }
    }
    output.push_str(&text[cursor..]);
    output
}

fn as_i64(value: Option<u64>) -> Option<i64> {
    value.map(|value| value.min(i64::MAX as u64) as i64)
}

fn summary_from_row(row: sqlx::sqlite::SqliteRow) -> Result<LlmCallSummary> {
    let usage = row.try_get::<Option<String>, _>("usage_json")?;
    Ok(LlmCallSummary {
        call_id: row.try_get("call_id")?,
        run_id: row.try_get("run_id")?,
        conversation_id: row.try_get("conversation_id")?,
        provider_call_index: row.try_get("provider_call_index")?,
        model_hash: row.try_get("model_hash")?,
        provider_type: row.try_get("provider_type")?,
        provider_url: row.try_get("provider_url")?,
        request_type: row.try_get("request_type")?,
        request_url: row.try_get("request_url")?,
        model_id: row.try_get("model_id")?,
        display_name: row.try_get("display_name")?,
        reasoning_effort: row.try_get("reasoning_effort")?,
        fast: Some(row.try_get("fast")?),
        status: row.try_get("status")?,
        finish_reason: row.try_get("finish_reason")?,
        created_at_ms: row.try_get("created_at_ms")?,
        request_started_at_ms: row.try_get("request_started_at_ms")?,
        response_headers_at_ms: row.try_get("response_headers_at_ms")?,
        first_event_at_ms: row.try_get("first_event_at_ms")?,
        first_text_at_ms: row.try_get("first_text_at_ms")?,
        first_valid_response_at_ms: row.try_get("first_valid_response_at_ms")?,
        finished_at_ms: row.try_get("finished_at_ms")?,
        queue_ms: row.try_get("queue_ms")?,
        ttfb_ms: row.try_get("ttfb_ms")?,
        ttft_ms: row.try_get("ttft_ms")?,
        ttfr_ms: row.try_get("ttfr_ms")?,
        duration_ms: row.try_get("duration_ms")?,
        input_tokens: row.try_get("input_tokens")?,
        output_tokens: row.try_get("output_tokens")?,
        total_tokens: row.try_get("total_tokens")?,
        cache_read_tokens: row.try_get("cache_read_tokens")?,
        cache_write_tokens: row.try_get("cache_write_tokens")?,
        reasoning_tokens: row.try_get("reasoning_tokens")?,
        usage: usage
            .map(|value| serde_json::from_str(&value))
            .transpose()?,
        message_count: row.try_get("message_count")?,
        tool_count: row.try_get("tool_count")?,
        request_bytes: row.try_get("request_bytes")?,
        response_bytes: row.try_get("response_bytes")?,
        stream_event_count: row.try_get("stream_event_count")?,
        http_status: row.try_get("http_status")?,
        error_kind: row.try_get("error_kind")?,
        error_message: row.try_get("error_message")?,
        detailed: row.try_get("detailed")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderType;

    #[test]
    fn recorded_audio_omits_inline_data_without_changing_the_request() {
        let body = serde_json::json!({"content":[{"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}},{"type":"text", "text":"keep"}]});
        let recorded = sanitize_recorded_request_body(&body);
        assert_eq!(body["content"][0]["input_audio"]["data"], "UklGRg==");
        assert!(!recorded.to_string().contains("UklGRg=="));
        assert_eq!(recorded["content"][0]["input_audio"]["format"], "wav");
        assert_eq!(recorded["content"][1]["text"], "keep");
    }

    /// 插件模型不在 model_configs 中,调用记录必须照常落库并可按其稳定 ID 筛选。
    #[tokio::test]
    async fn plugin_calls_record_without_a_model_config_row() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();
        let plugin_model = "plugin:dev.example/codex/gpt-test";
        store
            .start_llm_call(&NewLlmCall {
                call_id: "plugin-call".into(),
                run_id: "run".into(),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: plugin_model.into(),
                provider_type: ProviderType::Plugin,
                provider_url: "plugin://dev.example/codex".into(),
                request_type: ProviderType::Plugin,
                request_url: "plugin://dev.example/codex".into(),
                model_id: "gpt-test".into(),
                display_name: "GPT Test".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            })
            .await
            .unwrap();
        store
            .finish_llm_call("plugin-call", "completed", None, 10, None, None)
            .await
            .unwrap();
        let overview = store
            .overview(None, None, Some(&format!("[\"{plugin_model}\"]")), None)
            .await
            .unwrap();
        assert_eq!(overview.metrics.llm_calls, 1);
        assert_eq!(overview.metrics.successful_calls, 1);
    }

    #[tokio::test]
    async fn latest_context_usage_follows_conversation_chronology() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();

        for (call_id, model_id, context_input_tokens, message_count) in [
            ("call-a-1", "model-a", 100_u64, 3_usize),
            ("call-b", "model-b", 200_u64, 5_usize),
            ("call-a-2", "model-a", 300_u64, 7_usize),
        ] {
            store
                .start_llm_call(&NewLlmCall {
                    call_id: call_id.into(),
                    run_id: format!("run-{call_id}"),
                    conversation_id: "conversation".into(),
                    provider_call_index: 0,
                    model_hash: model_id.into(),
                    provider_type: ProviderType::Plugin,
                    provider_url: "plugin://test".into(),
                    request_type: ProviderType::Plugin,
                    request_url: "plugin://test".into(),
                    model_id: model_id.into(),
                    display_name: model_id.into(),
                    reasoning_effort: None,
                    fast: false,
                    message_count,
                    tool_count: 0,
                    detailed: false,
                })
                .await
                .unwrap();
            store
                .record_llm_usage(
                    call_id,
                    Usage {
                        input_tokens: Some(context_input_tokens),
                        context_input_tokens: Some(context_input_tokens),
                        output_tokens: Some(10),
                        total_tokens: Some(context_input_tokens + 10),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }

        assert_eq!(
            store.latest_context_usage("conversation").await.unwrap(),
            Some(ContextUsageAnchor {
                context_input_tokens: 300,
                message_count: 7,
            })
        );
        assert_eq!(store.latest_context_usage("other").await.unwrap(), None);
    }
}
