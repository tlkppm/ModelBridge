//! Wires the Cursor-facing API routes.

pub mod bidi;
mod diagnostics;
mod handlers;
mod health;
mod metadata_cache;
pub mod proxy;
mod run_sse;

pub use handlers::{router, router_with_services, router_with_version};
