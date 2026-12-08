//! Initializes and configures SQLite storage.
use std::{
    path::{Path, PathBuf},
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicU64},
        Arc,
    },
    time::Duration,
};

use sqlx::{
    sqlite::{
        SqliteAutoVacuum, SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions,
        SqliteSynchronous,
    },
    SqlitePool,
};

use crate::Result;

use super::{migrations, model_file::ModelConfigStore, writer::WriteCoordinator};

#[derive(Clone)]
pub struct Store {
    pub(crate) pool: SqlitePool,
    pub(crate) writes: WriteCoordinator,
    pub(crate) models: ModelConfigStore,
    pub(crate) database_path: Option<PathBuf>,
    pub(crate) observability_writes: Arc<AtomicU64>,
    pub(crate) pruning_observability: Arc<AtomicBool>,
}

impl Store {
    pub async fn connect(database_url: &str) -> Result<Self> {
        let options = SqliteConnectOptions::from_str(database_url)?
            .create_if_missing(true)
            .foreign_keys(true)
            .auto_vacuum(SqliteAutoVacuum::Incremental)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Full)
            .busy_timeout(Duration::from_secs(5));
        let raw_database_path = options.get_filename().to_owned();
        let database_path = resolve_file_database_path(database_url, &raw_database_path);
        let models_path = ModelConfigStore::path_for_database(database_path.as_deref());
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await?;
        migrations::run(&pool, &raw_database_path).await?;
        let models = ModelConfigStore::load_or_migrate(&pool, models_path).await?;
        let store = Self {
            pool,
            writes: WriteCoordinator::default(),
            models,
            database_path,
            observability_writes: Arc::new(AtomicU64::new(0)),
            pruning_observability: Arc::new(AtomicBool::new(false)),
        };
        store.compact_observability().await?;
        store.prune_observability_storage().await?;
        store.reclaim_database_space_on_startup().await?;
        Ok(store)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn database_path(&self) -> Option<&Path> {
        self.database_path.as_deref()
    }

    pub fn models_config_path(&self) -> Option<&Path> {
        self.models.path()
    }
}

fn resolve_file_database_path(database_url: &str, filename: &Path) -> Option<PathBuf> {
    if database_url.contains(":memory:")
        || database_url.contains("mode=memory")
        || filename.as_os_str().is_empty()
        || filename == Path::new(":memory:")
    {
        return None;
    }
    Some(filename.to_owned())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
