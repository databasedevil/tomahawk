//! Tomahawk engine: a local Nginx + PHP + PostgreSQL/MariaDB/MySQL stack for Windows.
//!
//! The desktop app (`src-tauri`) is a thin layer over [`engine::Engine`].

pub mod bots;
pub mod catalog;
pub mod craft;
pub mod dns;
pub mod engine;
pub mod git;
pub mod hosts;
pub mod htaccess;
pub mod install;
pub mod layout;
pub mod monitor;
pub mod nginx;
pub mod php;
pub mod secrets;
pub mod services;
pub mod settings;
pub mod shims;
pub mod sitedb;
pub mod sites;
pub mod tailscale;
pub mod tls;
pub mod util;

pub use engine::{Engine, EventSink};
