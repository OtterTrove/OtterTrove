pub mod api;
pub mod auth;
pub mod catalog;
pub mod credentials;
pub mod db;
pub mod directories;
pub mod error;
pub mod grouping;
pub mod identifier;
mod library_filter;
pub mod library_index;
mod library_rescrape;
pub mod locks;
pub mod metadata;
pub mod model;
pub mod naming;
mod nfo_mappings;
pub mod organize;
pub mod playground;
pub mod progress;
pub mod registry;
pub mod scan;
pub mod scheduler;
pub mod source_login;
pub mod suffix;
pub mod translation;
pub mod worker;
pub mod workflow;

use sqlx::SqlitePool;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct App {
    pub external: api::external::Access,
    pub db: SqlitePool,
    pub data: PathBuf,
    pub worker: worker::Pool,
    pub logins: Arc<Mutex<source_login::Sessions>>,
    pub progress: progress::Progress,
    pub wake: Arc<Notify>,
    pub writes: Arc<Mutex<()>>,
    pub executions: Arc<locks::ExecutionLocks>,
    pub stop: CancellationToken,
    pub desktop_token: Option<String>,
    pub bootstrap_token: String,
    pub allowed_origin: Option<String>,
    pub auth_attempts: Arc<Mutex<Vec<std::time::Instant>>>,
}
