//! Row accounting and cleanup for disposable observability data.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Result;

use super::{compression, llm_calls::sanitize_recorded_request_body, now_ms, Store};

const MIB: i64 = 1024 * 1024;
const MAX_RETAINED_DETAILED_CALLS: usize = 300;
const MAX_RETAINED_DETAIL_BYTES: i64 = 128 * MIB;
const MAX_RETAINED_CURSOR_TRACES: usize = 100;
const MAX_RETAINED_TRACE_BYTES: i64 = 128 * MIB;
const RUNNING_GRACE_PERIOD_MS: i64 = 6 * 60 * 60 * 1000;
const PRUNE_INTERVAL_WRITES: u64 = 32;
const STARTUP_VACUUM_FREELIST_BYTES: i64 = 32 * MIB;
const STARTUP_AUTO_VACUUM_INIT_MAX_BYTES: i64 = 256 * MIB;
const STARTUP_INCREMENTAL_FREELIST_BYTES: i64 = 16 * MIB;
const STARTUP_COMPACT_FREELIST_BYTES: i64 = 128 * MIB;
const INCREMENTAL_VACUUM_PAGES: i64 = 512;
const AUTO_VACUUM_INCREMENTAL: i64 = 2;

#[derive(Clone, Debug, Default, Serialize)]
pub struct StatisticsStorage {
    pub call_count: i64,
    pub trace_count: i64,
    pub database_bytes: i64,
    pub detail_bytes: i64,
    pub compressed_bytes: i64,
    pub reclaimable_bytes: i64,
    pub models_config_path: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StatisticsStorageScope {
    #[default]
    Details,
    All,
}

#[derive(Clone, Copy, Debug)]
struct RetentionLimits {
    max_detailed_calls: usize,
    max_detail_bytes: i64,
    max_cursor_traces: usize,
    max_trace_bytes: i64,
    running_grace_period_ms: i64,
}

impl Default for RetentionLimits {
    fn default() -> Self {
        Self {
            max_detailed_calls: MAX_RETAINED_DETAILED_CALLS,
            max_detail_bytes: MAX_RETAINED_DETAIL_BYTES,
            max_cursor_traces: MAX_RETAINED_CURSOR_TRACES,
            max_trace_bytes: MAX_RETAINED_TRACE_BYTES,
            running_grace_period_ms: RUNNING_GRACE_PERIOD_MS,
        }
    }
}

impl Store {
    pub async fn statistics_storage(&self) -> Result<StatisticsStorage> {
        let (call_count, trace_count) = sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM llm_calls), (SELECT COUNT(*) FROM cursor_run_traces)",
        )
        .fetch_one(&self.pool)
        .await?;
        let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let freelist_count: i64 = sqlx::query_scalar("PRAGMA freelist_count")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let (request_bytes, response_bytes, blob_bytes): (i64, i64, i64) = sqlx::query_as(
            "SELECT
                COALESCE((SELECT SUM(length(headers_data) + length(body_data)) FROM llm_call_requests), 0),
                COALESCE((SELECT SUM(length(data)) FROM llm_call_response_chunks), 0),
                COALESCE((SELECT SUM(length(data)) FROM blobs), 0)",
        )
        .fetch_one(&self.pool)
        .await?;
        let wal_bytes = self
            .database_path
            .as_deref()
            .map(wal_file_bytes)
            .unwrap_or(0);
        Ok(StatisticsStorage {
            call_count,
            trace_count,
            database_bytes: page_size
                .saturating_mul(page_count)
                .saturating_add(wal_bytes),
            detail_bytes: request_bytes.saturating_add(response_bytes),
            compressed_bytes: blob_bytes,
            reclaimable_bytes: page_size.saturating_mul(freelist_count),
            models_config_path: self.models.path().map(|path| path.display().to_string()),
        })
    }

    pub async fn compact_observability(&self) -> Result<()> {
        let completed = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = 'observability_compression_v1'",
        )
        .fetch_optional(&self.pool)
        .await?;
        if completed.as_deref() == Some("true") {
            return Ok(());
        }

        let _write = self.writes.lock().await;
        let mut last_request_rowid: i64 = 0;
        loop {
            let rows = sqlx::query(
                "SELECT rowid, headers_data, body_data, headers_encoding, body_encoding
                 FROM llm_call_requests
                 WHERE rowid > ?
                   AND (headers_encoding = 'identity' OR body_encoding = 'identity')
                 ORDER BY rowid ASC
                 LIMIT 64",
            )
            .bind(last_request_rowid)
            .fetch_all(&self.pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            let mut updates = Vec::new();
            for row in rows {
                let rowid: i64 = row.try_get("rowid")?;
                last_request_rowid = rowid;
                let headers_data: Vec<u8> = row.try_get("headers_data")?;
                let body_data: Vec<u8> = row.try_get("body_data")?;
                let headers_encoding: String = row.try_get("headers_encoding")?;
                let body_encoding: String = row.try_get("body_encoding")?;

                let mut changed = false;
                let (next_headers_data, next_headers_encoding) =
                    if headers_encoding == compression::IDENTITY_ENCODING {
                        let encoded = compression::encode(&headers_data)?;
                        if encoded.encoding != compression::IDENTITY_ENCODING {
                            changed = true;
                            (encoded.data, encoded.encoding.to_owned())
                        } else {
                            (headers_data, headers_encoding)
                        }
                    } else {
                        (headers_data, headers_encoding)
                    };

                let (next_body_data, next_body_encoding) =
                    if body_encoding == compression::IDENTITY_ENCODING {
                        let prepared = sanitize_raw_request_body(&body_data);
                        let sanitized_changed = matches!(prepared, Cow::Owned(_));
                        let encoded = compression::encode(&prepared)?;
                        if sanitized_changed || encoded.encoding != compression::IDENTITY_ENCODING {
                            changed = true;
                            (encoded.data, encoded.encoding.to_owned())
                        } else {
                            (body_data, body_encoding)
                        }
                    } else {
                        (body_data, body_encoding)
                    };

                if changed {
                    updates.push((
                        rowid,
                        next_headers_data,
                        next_body_data,
                        next_headers_encoding,
                        next_body_encoding,
                    ));
                }
            }
            if !updates.is_empty() {
                let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                for (rowid, headers_data, body_data, headers_encoding, body_encoding) in updates {
                    sqlx::query(
                        "UPDATE llm_call_requests
                         SET headers_data = ?, body_data = ?, headers_encoding = ?, body_encoding = ?
                         WHERE rowid = ?",
                    )
                    .bind(headers_data)
                    .bind(body_data)
                    .bind(headers_encoding)
                    .bind(body_encoding)
                    .bind(rowid)
                    .execute(&mut *transaction)
                    .await?;
                }
                transaction.commit().await?;
            }
        }

        let mut last_chunk_rowid: i64 = 0;
        loop {
            let rows = sqlx::query(
                "SELECT rowid, data FROM llm_call_response_chunks
                 WHERE rowid > ? AND encoding = 'identity'
                 ORDER BY rowid ASC
                 LIMIT 128",
            )
            .bind(last_chunk_rowid)
            .fetch_all(&self.pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            let mut updates = Vec::new();
            for row in rows {
                let rowid: i64 = row.try_get("rowid")?;
                last_chunk_rowid = rowid;
                let data: Vec<u8> = row.try_get("data")?;
                let encoded = compression::encode(&data)?;
                if encoded.encoding != compression::IDENTITY_ENCODING {
                    updates.push((rowid, encoded.data, encoded.encoding));
                }
            }
            if !updates.is_empty() {
                let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                for (rowid, data, encoding) in updates {
                    sqlx::query(
                        "UPDATE llm_call_response_chunks SET data = ?, encoding = ? WHERE rowid = ?",
                    )
                    .bind(data)
                    .bind(encoding)
                    .bind(rowid)
                    .execute(&mut *transaction)
                    .await?;
                }
                transaction.commit().await?;
            }
        }

        let mut last_blob_id: Option<Vec<u8>> = None;
        loop {
            let rows = if let Some(last) = last_blob_id.as_deref() {
                sqlx::query(
                    "SELECT blob_id, data FROM blobs
                     WHERE blob_id > ? AND encoding = 'identity'
                     ORDER BY blob_id ASC
                     LIMIT 128",
                )
                .bind(last)
                .fetch_all(&self.pool)
                .await?
            } else {
                sqlx::query(
                    "SELECT blob_id, data FROM blobs
                     WHERE encoding = 'identity'
                     ORDER BY blob_id ASC
                     LIMIT 128",
                )
                .fetch_all(&self.pool)
                .await?
            };
            if rows.is_empty() {
                break;
            }
            let mut updates = Vec::new();
            for row in rows {
                let blob_id: Vec<u8> = row.try_get("blob_id")?;
                last_blob_id = Some(blob_id.clone());
                let data: Vec<u8> = row.try_get("data")?;
                let encoded = compression::encode(&data)?;
                if encoded.encoding != compression::IDENTITY_ENCODING {
                    updates.push((blob_id, encoded.data, encoded.encoding));
                }
            }
            if !updates.is_empty() {
                let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                for (blob_id, data, encoding) in updates {
                    sqlx::query("UPDATE blobs SET data = ?, encoding = ? WHERE blob_id = ?")
                        .bind(data)
                        .bind(encoding)
                        .bind(blob_id)
                        .execute(&mut *transaction)
                        .await?;
                }
                transaction.commit().await?;
            }
        }

        self.reclaim_database_space_full_locked().await?;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms)
             VALUES ('observability_compression_v1', 'true', ?)
             ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) fn maybe_schedule_observability_prune(&self) {
        let count = self.observability_writes.fetch_add(1, Ordering::Relaxed) + 1;
        if !count.is_multiple_of(PRUNE_INTERVAL_WRITES) {
            return;
        }
        if self
            .pruning_observability
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            self.pruning_observability.store(false, Ordering::Release);
            return;
        };
        let store = self.clone();
        runtime.spawn(async move {
            if let Err(error) = store.prune_observability_storage().await {
                tracing::warn!(%error, "background observability pruning failed");
            }
            store.pruning_observability.store(false, Ordering::Release);
        });
    }

    pub(crate) async fn prune_observability_storage(&self) -> Result<bool> {
        self.prune_observability_with_limits(RetentionLimits::default())
            .await
    }

    async fn prune_observability_with_limits(&self, limits: RetentionLimits) -> Result<bool> {
        let cutoff = now_ms().saturating_sub(limits.running_grace_period_ms);
        let _write = self.writes.lock().await;
        let mut pruned_any = false;

        let detailed_rows = sqlx::query(
            "SELECT
                c.call_id,
                c.status,
                c.created_at_ms,
                COALESCE(length(r.headers_data) + length(r.body_data), 0)
                    + COALESCE((SELECT SUM(length(ch.data)) FROM llm_call_response_chunks ch WHERE ch.call_id = c.call_id), 0)
                    AS stored_bytes
             FROM llm_calls c
             LEFT JOIN llm_call_requests r ON r.call_id = c.call_id
             WHERE r.call_id IS NOT NULL
                OR EXISTS (SELECT 1 FROM llm_call_response_chunks ch WHERE ch.call_id = c.call_id)
             ORDER BY c.created_at_ms DESC, c.rowid DESC",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut kept_calls = 0usize;
        let mut kept_detail_bytes = 0i64;
        let mut detail_budget_exhausted = false;
        let mut call_ids_to_prune = Vec::new();
        for row in detailed_rows {
            let call_id: String = row.try_get("call_id")?;
            let status: String = row.try_get("status")?;
            let created_at_ms: i64 = row.try_get("created_at_ms")?;
            let stored_bytes: i64 = row.try_get("stored_bytes")?;
            let is_active_running = status == "running" && created_at_ms >= cutoff;
            if is_active_running {
                kept_calls += 1;
                kept_detail_bytes = kept_detail_bytes.saturating_add(stored_bytes);
                continue;
            }
            if !detail_budget_exhausted
                && kept_calls < limits.max_detailed_calls
                && kept_detail_bytes.saturating_add(stored_bytes) <= limits.max_detail_bytes
            {
                kept_calls += 1;
                kept_detail_bytes = kept_detail_bytes.saturating_add(stored_bytes);
            } else {
                detail_budget_exhausted = true;
                call_ids_to_prune.push(call_id);
            }
        }

        if !call_ids_to_prune.is_empty() {
            let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for call_id in &call_ids_to_prune {
                sqlx::query("DELETE FROM llm_call_requests WHERE call_id = ?")
                    .bind(call_id)
                    .execute(&mut *transaction)
                    .await?;
                sqlx::query("DELETE FROM llm_call_response_chunks WHERE call_id = ?")
                    .bind(call_id)
                    .execute(&mut *transaction)
                    .await?;
                sqlx::query("UPDATE llm_calls SET detailed = 0 WHERE call_id = ?")
                    .bind(call_id)
                    .execute(&mut *transaction)
                    .await?;
            }
            transaction.commit().await?;
            pruned_any = true;
            tracing::info!(
                pruned_calls = call_ids_to_prune.len(),
                "pruned old detailed LLM call payloads"
            );
        }

        let trace_rows = sqlx::query(
            "SELECT
                t.request_id,
                t.status,
                t.received_at_ms,
                COALESCE((
                    SELECT SUM(length(b.data))
                    FROM (SELECT DISTINCT blob_id FROM cursor_run_trace_artifacts a WHERE a.request_id = t.request_id) d
                    JOIN blobs b ON b.blob_id = d.blob_id
                ), 0) AS stored_bytes
             FROM cursor_run_traces t
             ORDER BY t.received_at_ms DESC, t.rowid DESC",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut kept_traces = 0usize;
        let mut kept_trace_bytes = 0i64;
        let mut trace_budget_exhausted = false;
        let mut trace_ids_to_prune = Vec::new();
        for row in trace_rows {
            let request_id: String = row.try_get("request_id")?;
            let status: String = row.try_get("status")?;
            let received_at_ms: i64 = row.try_get("received_at_ms")?;
            let stored_bytes: i64 = row.try_get("stored_bytes")?;
            let is_active_running = status == "running" && received_at_ms >= cutoff;
            if is_active_running {
                kept_traces += 1;
                kept_trace_bytes = kept_trace_bytes.saturating_add(stored_bytes);
                continue;
            }
            if !trace_budget_exhausted
                && kept_traces < limits.max_cursor_traces
                && kept_trace_bytes.saturating_add(stored_bytes) <= limits.max_trace_bytes
            {
                kept_traces += 1;
                kept_trace_bytes = kept_trace_bytes.saturating_add(stored_bytes);
            } else {
                trace_budget_exhausted = true;
                trace_ids_to_prune.push(request_id);
            }
        }

        if !trace_ids_to_prune.is_empty() {
            let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            Self::prune_trace_requests_tx(&mut transaction, &trace_ids_to_prune).await?;
            transaction.commit().await?;
            pruned_any = true;
            tracing::info!(
                pruned_traces = trace_ids_to_prune.len(),
                "pruned old Cursor run traces and unreferenced blobs"
            );
        }

        if pruned_any {
            self.reclaim_incremental_locked().await?;
        }
        Ok(pruned_any)
    }

    pub(crate) async fn reclaim_database_space_on_startup(&self) -> Result<()> {
        if self.database_path.is_none() {
            return Ok(());
        }
        let _write = self.writes.lock().await;
        let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let freelist_count: i64 = sqlx::query_scalar("PRAGMA freelist_count")
            .persistent(false)
            .fetch_one(&self.pool)
            .await?;
        let total_bytes = page_size.saturating_mul(page_count);
        let freelist_bytes = page_size.saturating_mul(freelist_count);

        let needs_full_vacuum = (auto_vacuum != AUTO_VACUUM_INCREMENTAL
            && (freelist_bytes >= STARTUP_VACUUM_FREELIST_BYTES
                || total_bytes <= STARTUP_AUTO_VACUUM_INIT_MAX_BYTES))
            || (freelist_bytes >= STARTUP_COMPACT_FREELIST_BYTES
                && freelist_count.saturating_mul(2) >= page_count);

        if needs_full_vacuum {
            tracing::info!(
                total_bytes,
                freelist_bytes,
                auto_vacuum,
                "reclaiming SQLite freelist space on startup"
            );
            self.reclaim_database_space_full_locked().await?;
        } else if auto_vacuum == AUTO_VACUUM_INCREMENTAL
            && freelist_bytes >= STARTUP_INCREMENTAL_FREELIST_BYTES
        {
            tracing::info!(
                total_bytes,
                freelist_bytes,
                "running incremental vacuum on startup"
            );
            self.reclaim_incremental_all_locked().await?;
        }
        Ok(())
    }

    pub async fn clear_statistics_storage(&self) -> Result<StatisticsStorage> {
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::clear_detail_storage_tx(&mut transaction).await?;
        transaction.commit().await?;
        self.reclaim_database_space_full_locked().await?;
        drop(_write);
        self.statistics_storage().await
    }

    pub async fn clear_all_statistics_storage(&self) -> Result<StatisticsStorage> {
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::clear_trace_artifacts_tx(&mut transaction).await?;
        sqlx::query("DELETE FROM llm_calls")
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM cursor_run_traces")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        self.reclaim_database_space_full_locked().await?;
        drop(_write);
        self.statistics_storage().await
    }

    async fn reclaim_database_space_full_locked(&self) -> Result<()> {
        if self.database_path.is_none() {
            return Ok(());
        }
        let mut conn = self.pool.acquire().await?;
        sqlx::query("PRAGMA auto_vacuum = INCREMENTAL")
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        sqlx::query("VACUUM")
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }

    async fn reclaim_incremental_locked(&self) -> Result<()> {
        if self.database_path.is_none() {
            return Ok(());
        }
        let mut conn = self.pool.acquire().await?;
        let pragma = format!("PRAGMA incremental_vacuum({INCREMENTAL_VACUUM_PAGES})");
        sqlx::query(&pragma)
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        sqlx::query("PRAGMA wal_checkpoint(PASSIVE)")
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }

    async fn reclaim_incremental_all_locked(&self) -> Result<()> {
        if self.database_path.is_none() {
            return Ok(());
        }
        let mut conn = self.pool.acquire().await?;
        sqlx::query("PRAGMA incremental_vacuum")
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .persistent(false)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }

    async fn clear_detail_storage_tx(
        transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<()> {
        sqlx::query("DELETE FROM llm_call_requests")
            .execute(&mut **transaction)
            .await?;
        sqlx::query("DELETE FROM llm_call_response_chunks")
            .execute(&mut **transaction)
            .await?;
        sqlx::query("UPDATE llm_calls SET detailed = 0 WHERE detailed != 0")
            .execute(&mut **transaction)
            .await?;
        Self::clear_trace_artifacts_tx(transaction).await
    }

    async fn clear_trace_artifacts_tx(
        transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<()> {
        sqlx::query(
            "CREATE TEMP TABLE IF NOT EXISTS clear_statistics_blob_ids(
                blob_id BLOB PRIMARY KEY
             )",
        )
        .execute(&mut **transaction)
        .await?;
        sqlx::query("DELETE FROM clear_statistics_blob_ids")
            .execute(&mut **transaction)
            .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO clear_statistics_blob_ids(blob_id)
             SELECT blob_id FROM cursor_run_trace_artifacts",
        )
        .execute(&mut **transaction)
        .await?;
        sqlx::query("DELETE FROM cursor_run_trace_artifacts")
            .execute(&mut **transaction)
            .await?;
        sqlx::query(
            "DELETE FROM blobs
             WHERE blob_id IN (SELECT blob_id FROM clear_statistics_blob_ids)
               AND NOT EXISTS (
                   SELECT 1 FROM cursor_run_trace_artifacts a WHERE a.blob_id = blobs.blob_id
               )
               AND NOT EXISTS (
                   SELECT 1 FROM blob_edges e
                   WHERE e.parent_blob_id = blobs.blob_id OR e.child_blob_id = blobs.blob_id
               )",
        )
        .execute(&mut **transaction)
        .await?;
        sqlx::query("DROP TABLE clear_statistics_blob_ids")
            .execute(&mut **transaction)
            .await?;
        Ok(())
    }

    async fn prune_trace_requests_tx(
        transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        request_ids: &[String],
    ) -> Result<()> {
        sqlx::query(
            "CREATE TEMP TABLE IF NOT EXISTS prune_trace_blob_ids(
                blob_id BLOB PRIMARY KEY
             )",
        )
        .execute(&mut **transaction)
        .await?;
        sqlx::query("DELETE FROM prune_trace_blob_ids")
            .execute(&mut **transaction)
            .await?;
        for request_id in request_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO prune_trace_blob_ids(blob_id)
                 SELECT blob_id FROM cursor_run_trace_artifacts WHERE request_id = ?",
            )
            .bind(request_id)
            .execute(&mut **transaction)
            .await?;
            sqlx::query("DELETE FROM cursor_run_trace_artifacts WHERE request_id = ?")
                .bind(request_id)
                .execute(&mut **transaction)
                .await?;
            sqlx::query("DELETE FROM cursor_run_traces WHERE request_id = ?")
                .bind(request_id)
                .execute(&mut **transaction)
                .await?;
        }
        sqlx::query(
            "DELETE FROM blobs
             WHERE blob_id IN (SELECT blob_id FROM prune_trace_blob_ids)
               AND NOT EXISTS (
                   SELECT 1 FROM cursor_run_trace_artifacts a WHERE a.blob_id = blobs.blob_id
               )
               AND NOT EXISTS (
                   SELECT 1 FROM blob_edges e
                   WHERE e.parent_blob_id = blobs.blob_id OR e.child_blob_id = blobs.blob_id
               )",
        )
        .execute(&mut **transaction)
        .await?;
        sqlx::query("DROP TABLE prune_trace_blob_ids")
            .execute(&mut **transaction)
            .await?;
        Ok(())
    }
}

fn sanitize_raw_request_body(body_data: &[u8]) -> Cow<'_, [u8]> {
    let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(body_data) else {
        return Cow::Borrowed(body_data);
    };
    match sanitize_recorded_request_body(&parsed) {
        Cow::Borrowed(_) => Cow::Borrowed(body_data),
        Cow::Owned(sanitized) => match serde_json::to_vec(&sanitized) {
            Ok(encoded) => Cow::Owned(encoded),
            Err(_) => Cow::Borrowed(body_data),
        },
    }
}

fn wal_file_bytes(database_path: &Path) -> i64 {
    let mut wal_path = database_path.as_os_str().to_os_string();
    wal_path.push("-wal");
    std::fs::metadata(PathBuf::from(wal_path))
        .map(|metadata| i64::try_from(metadata.len()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{NewLlmCall, ProviderType},
        store::{BlobEdge, BlobId, BufferedCursorTraceChunk},
    };

    fn sample_call(call_id: &str, detailed: bool) -> NewLlmCall {
        NewLlmCall {
            call_id: call_id.into(),
            run_id: format!("run-{call_id}"),
            conversation_id: "conv-1".into(),
            provider_call_index: 0,
            model_hash: "model-1".into(),
            provider_type: ProviderType::OpenAiChat,
            provider_url: "https://example.com".into(),
            request_type: ProviderType::OpenAiChat,
            request_url: "https://example.com/v1/chat/completions".into(),
            model_id: "gpt-test".into(),
            display_name: "GPT Test".into(),
            reasoning_effort: None,
            fast: false,
            message_count: 1,
            tool_count: 0,
            detailed,
        }
    }

    fn incompressible_bytes(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed | 1;
        let mut output = Vec::with_capacity(len);
        for _ in 0..len {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            output.push((state & 0xff) as u8);
        }
        output
    }

    #[tokio::test]
    async fn compact_observability_terminates_with_small_and_incompressible_rows() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        sqlx::query(
            "DELETE FROM service_settings WHERE setting_key = 'observability_compression_v1'",
        )
        .execute(store.pool())
        .await
        .unwrap();
        store
            .start_llm_call(&sample_call("small-call", true))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO llm_call_requests(call_id, headers_data, body_data, headers_encoding, body_encoding, byte_count)
             VALUES ('small-call', ?, ?, 'identity', 'identity', 12)",
        )
        .bind(b"{}".as_slice())
        .bind(b"{\"a\":1}".as_slice())
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO llm_call_response_chunks(call_id, seq, received_offset_ms, data, byte_count, encoding)
             VALUES ('small-call', 0, 1, ?, 4, 'identity')",
        )
        .bind(b"tiny".as_slice())
        .execute(store.pool())
        .await
        .unwrap();

        let random_blob = incompressible_bytes(4096, 42);
        let blob_id = BlobId::digest(&random_blob);
        sqlx::query(
            "INSERT INTO blobs(blob_id, data, encoding, created_at_ms) VALUES (?, ?, 'identity', 1)",
        )
        .bind(blob_id.as_bytes().as_slice())
        .bind(&random_blob)
        .execute(store.pool())
        .await
        .unwrap();

        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            store.compact_observability(),
        )
        .await
        .expect("compact_observability must not loop forever")
        .unwrap();

        assert_eq!(
            store.get_blob(&blob_id).await.unwrap().unwrap(),
            random_blob
        );
    }

    #[tokio::test]
    async fn record_llm_request_strips_inline_base64_images_while_keeping_wire_size() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        let fake_image_b64 = "A".repeat(4096);
        let embedded_b64 = "B".repeat(2048);
        let body = serde_json::json!({
            "messages": [
                {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": "describe this" },
                        { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{fake_image_b64}") } },
                        { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": fake_image_b64 } }
                    ]
                },
                {
                    "role": "tool",
                    "content": format!("prefix data:image/webp;base64,{embedded_b64} suffix")
                }
            ]
        });
        let wire_len = serde_json::to_vec(&body).unwrap().len() as i64;

        store
            .start_llm_call(&sample_call("img-call", true))
            .await
            .unwrap();
        store
            .record_llm_request(
                "img-call",
                &serde_json::json!({"content-type": "application/json"}),
                &body,
                true,
            )
            .await
            .unwrap();

        let call = store.llm_call("img-call").await.unwrap().unwrap();
        assert_eq!(call.request_bytes, Some(wire_len));

        let recorded = store.llm_call_request("img-call").await.unwrap().unwrap();
        assert_eq!(recorded.byte_count, wire_len);
        let serialized = serde_json::to_string(&recorded.body).unwrap();
        assert!(serialized.len() < 1024);
        assert!(serialized.contains("[omitted base64 image/png payload; bytes=4096]"));
        assert!(serialized.contains("[omitted base64 image/jpeg payload; bytes=4096]"));
        assert!(serialized.contains("[omitted base64 image/webp payload; bytes=2048]"));
        assert!(serialized.contains("describe this"));
    }

    #[tokio::test]
    async fn clear_statistics_and_startup_reclaim_actually_shrink_database_file() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("cursor-byok.db");
        let url = format!("sqlite://{}", db_path.display());
        let store = Store::connect(&url).await.unwrap();
        store.set_detailed_logging(true).await.unwrap();

        for idx in 0..8u64 {
            let request_id = format!("trace-{idx}");
            store
                .start_cursor_trace_if_detailed(
                    &request_id,
                    Some("conv-1"),
                    "local_byok",
                    Some("m"),
                )
                .await
                .unwrap();
            let payload = incompressible_bytes(512 * 1024, idx * 2 + 11);
            store
                .append_cursor_trace_request(
                    &request_id,
                    "bidi_request",
                    "cursor_client",
                    &payload,
                    &serde_json::json!({}),
                )
                .await
                .unwrap();
            store.finish_cursor_trace(&request_id, None).await.unwrap();
        }
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(store.pool())
            .await
            .unwrap();
        let before_bytes = std::fs::metadata(&db_path).unwrap().len();
        assert!(before_bytes > 3 * 1024 * 1024);

        let stats = store.clear_all_statistics_storage().await.unwrap();
        let after_bytes = std::fs::metadata(&db_path).unwrap().len();
        assert!(
            after_bytes < before_bytes / 4,
            "expected clear to shrink db from {before_bytes} bytes, got {after_bytes}"
        );
        assert_eq!(stats.call_count, 0);
        assert_eq!(stats.trace_count, 0);
        assert_eq!(stats.reclaimable_bytes, 0);
        assert_eq!(
            stats.models_config_path.as_deref(),
            Some(
                directory
                    .path()
                    .join("models.json")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .persistent(false)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(auto_vacuum, AUTO_VACUUM_INCREMENTAL);
    }

    #[tokio::test]
    async fn startup_reclaims_large_legacy_freelist_and_enables_incremental_vacuum() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("legacy-bloat.db");
        let url = format!("sqlite://{}", db_path.display());
        let store = Store::connect(&url).await.unwrap();

        let mut conn = store.pool().acquire().await.unwrap();
        sqlx::query("PRAGMA auto_vacuum = NONE")
            .persistent(false)
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("VACUUM")
            .persistent(false)
            .execute(&mut *conn)
            .await
            .unwrap();
        drop(conn);

        for idx in 0..36u64 {
            let payload = incompressible_bytes(1024 * 1024, idx * 2 + 101);
            store.put_blob(&payload, &[]).await.unwrap();
        }
        sqlx::query("DELETE FROM blobs")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .persistent(false)
            .execute(store.pool())
            .await
            .unwrap();
        store.pool().close().await;

        let bloated_bytes = std::fs::metadata(&db_path).unwrap().len();
        assert!(bloated_bytes > 34 * 1024 * 1024);

        let reopened = Store::connect(&url).await.unwrap();
        let reclaimed_bytes = std::fs::metadata(&db_path).unwrap().len();
        assert!(
            reclaimed_bytes < 1024 * 1024,
            "expected startup reclaim to shrink {bloated_bytes} bytes below 1 MiB, got {reclaimed_bytes}"
        );
        let mut check_conn = reopened.pool().acquire().await.unwrap();
        let _: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master")
            .fetch_one(&mut *check_conn)
            .await
            .unwrap();
        let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .persistent(false)
            .fetch_one(&mut *check_conn)
            .await
            .unwrap();
        assert_eq!(auto_vacuum, AUTO_VACUUM_INCREMENTAL);
    }

    #[tokio::test]
    async fn prune_observability_enforces_limits_while_keeping_summaries_and_checkpoint_blobs() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();
        store.set_detailed_logging(true).await.unwrap();

        for idx in 0..5i64 {
            let call_id = format!("call-{idx}");
            store
                .start_llm_call(&sample_call(&call_id, true))
                .await
                .unwrap();
            sqlx::query("UPDATE llm_calls SET created_at_ms = ? WHERE call_id = ?")
                .bind(1_000 + idx)
                .bind(&call_id)
                .execute(store.pool())
                .await
                .unwrap();
            store
                .record_llm_request(
                    &call_id,
                    &serde_json::json!({}),
                    &serde_json::json!({"index": idx}),
                    true,
                )
                .await
                .unwrap();
            store
                .record_llm_chunk(&call_id, 0, 1, b"chunk-data", true)
                .await
                .unwrap();
            store
                .finish_llm_call(&call_id, "completed", Some("stop"), 10, None, None)
                .await
                .unwrap();
        }

        let protected_child = store.put_blob(b"protected-child", &[]).await.unwrap();
        let protected_parent = store
            .put_blob(
                b"protected-parent",
                &[BlobEdge {
                    child: protected_child.clone(),
                    field_name: "step".into(),
                }],
            )
            .await
            .unwrap();

        for idx in 0..4i64 {
            let request_id = format!("req-{idx}");
            store
                .start_cursor_trace_if_detailed(
                    &request_id,
                    Some("conv-1"),
                    "local_byok",
                    Some("m"),
                )
                .await
                .unwrap();
            sqlx::query("UPDATE cursor_run_traces SET received_at_ms = ? WHERE request_id = ?")
                .bind(2_000 + idx)
                .bind(&request_id)
                .execute(store.pool())
                .await
                .unwrap();
            store
                .add_cursor_trace_response_chunks(
                    &request_id,
                    &[
                        BufferedCursorTraceChunk::new(
                            "byok_server",
                            format!("part-a-{idx}").as_bytes(),
                        ),
                        BufferedCursorTraceChunk::new(
                            "byok_server",
                            format!("part-b-{idx}").as_bytes(),
                        ),
                    ],
                )
                .await
                .unwrap();
            store
                .link_cursor_trace_artifact(
                    &request_id,
                    "blob_set",
                    "byok_server",
                    &protected_child,
                    &serde_json::json!({}),
                )
                .await
                .unwrap();
            store.finish_cursor_trace(&request_id, None).await.unwrap();
        }

        let pruned = store
            .prune_observability_with_limits(RetentionLimits {
                max_detailed_calls: 2,
                max_detail_bytes: 10 * MIB,
                max_cursor_traces: 1,
                max_trace_bytes: 10 * MIB,
                running_grace_period_ms: RUNNING_GRACE_PERIOD_MS,
            })
            .await
            .unwrap();
        assert!(pruned);

        assert_eq!(store.llm_calls(20).await.unwrap().len(), 5);
        assert!(store.llm_call_request("call-4").await.unwrap().is_some());
        assert!(store.llm_call_request("call-3").await.unwrap().is_some());
        assert!(store.llm_call_request("call-2").await.unwrap().is_none());
        assert!(store.llm_call_chunks("call-0").await.unwrap().is_empty());
        assert!(!store.llm_call("call-0").await.unwrap().unwrap().detailed);

        assert!(store.cursor_trace("req-3").await.unwrap().is_some());
        assert!(store.cursor_trace("req-2").await.unwrap().is_none());
        let retained_artifacts = store.cursor_trace_artifacts("req-3").await.unwrap();
        assert_eq!(retained_artifacts.len(), 2);
        assert_eq!(retained_artifacts[0].data, b"part-a-3part-b-3");

        assert!(store.get_blob(&protected_child).await.unwrap().is_some());
        assert!(store.get_blob(&protected_parent).await.unwrap().is_some());
    }
}
