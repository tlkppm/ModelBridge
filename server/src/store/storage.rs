//! Row accounting and cleanup for disposable observability data.

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Result;

use super::{compression, now_ms, Store};

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct StatisticsStorage {
    pub call_count: i64,
    pub trace_count: i64,
    pub database_bytes: i64,
    pub detail_bytes: i64,
    pub compressed_bytes: i64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StatisticsStorageScope {
    #[default]
    Details,
    All,
}

impl Store {
    pub async fn statistics_storage(&self) -> Result<StatisticsStorage> {
        let (call_count, trace_count) = sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM llm_calls), (SELECT COUNT(*) FROM cursor_run_traces)",
        )
        .fetch_one(&self.pool)
        .await?;
        let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
            .fetch_one(&self.pool)
            .await?;
        let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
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
        Ok(StatisticsStorage {
            call_count,
            trace_count,
            database_bytes: page_size.saturating_mul(page_count),
            detail_bytes: request_bytes.saturating_add(response_bytes),
            compressed_bytes: blob_bytes,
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
        loop {
            let rows = sqlx::query(
                "SELECT rowid, headers_data, body_data, headers_encoding, body_encoding
                 FROM llm_call_requests
                 WHERE headers_encoding = 'identity' OR body_encoding = 'identity'
                 LIMIT 64",
            )
            .fetch_all(&self.pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for row in rows {
                let rowid: i64 = row.try_get("rowid")?;
                let headers_data: Vec<u8> = row.try_get("headers_data")?;
                let body_data: Vec<u8> = row.try_get("body_data")?;
                let headers_encoding: String = row.try_get("headers_encoding")?;
                let body_encoding: String = row.try_get("body_encoding")?;
                let (headers_data, headers_encoding) =
                    if headers_encoding == compression::IDENTITY_ENCODING {
                        let encoded = compression::encode(&headers_data)?;
                        (encoded.data, encoded.encoding)
                    } else {
                        (headers_data, compression::GZIP_ENCODING)
                    };
                let (body_data, body_encoding) =
                    if body_encoding == compression::IDENTITY_ENCODING {
                        let encoded = compression::encode(&body_data)?;
                        (encoded.data, encoded.encoding)
                    } else {
                        (body_data, compression::GZIP_ENCODING)
                    };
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

        loop {
            let rows = sqlx::query(
                "SELECT rowid, data FROM llm_call_response_chunks
                 WHERE encoding = 'identity' LIMIT 128",
            )
            .fetch_all(&self.pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for row in rows {
                let rowid: i64 = row.try_get("rowid")?;
                let data: Vec<u8> = row.try_get("data")?;
                let encoded = compression::encode(&data)?;
                sqlx::query(
                    "UPDATE llm_call_response_chunks SET data = ?, encoding = ? WHERE rowid = ?",
                )
                .bind(encoded.data)
                .bind(encoded.encoding)
                .bind(rowid)
                .execute(&mut *transaction)
                .await?;
            }
            transaction.commit().await?;
        }

        loop {
            let rows = sqlx::query(
                "SELECT blob_id, data FROM blobs WHERE encoding = 'identity' LIMIT 128",
            )
            .fetch_all(&self.pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for row in rows {
                let blob_id: Vec<u8> = row.try_get("blob_id")?;
                let data: Vec<u8> = row.try_get("data")?;
                let encoded = compression::encode(&data)?;
                sqlx::query("UPDATE blobs SET data = ?, encoding = ? WHERE blob_id = ?")
                    .bind(encoded.data)
                    .bind(encoded.encoding)
                    .bind(blob_id)
                    .execute(&mut *transaction)
                    .await?;
            }
            transaction.commit().await?;
        }
        drop(_write);

        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await?;
        sqlx::query("VACUUM").execute(&self.pool).await?;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms)
             VALUES ('observability_compression_v1', 'true', ?)
             ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(super::now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn clear_statistics_storage(&self) -> Result<StatisticsStorage> {
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        Self::clear_detail_storage_tx(&mut transaction).await?;
        transaction.commit().await?;
        self.statistics_storage().await
    }

    pub async fn clear_all_statistics_storage(&self) -> Result<StatisticsStorage> {
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        Self::clear_trace_artifacts_tx(&mut transaction).await?;
        sqlx::query("DELETE FROM llm_calls")
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM cursor_run_traces")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        self.statistics_storage().await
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
}
