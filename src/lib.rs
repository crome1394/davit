//! Davit: a `CardDAV` server with a web UI for contacts.

pub mod about;
pub mod api;
pub mod auth;
pub mod backup;
pub mod bdays;
pub mod cal;
pub mod calapi;
pub mod caldav;
pub mod config;
pub mod contact;
pub mod dash;
pub mod dav;
pub mod event;
pub mod db;
pub mod feeds;
pub mod fetch;
pub mod guard;
pub mod imap;
pub mod ical;
pub mod itip;
pub mod labels;
pub mod mail;
pub mod photo;
pub mod serve;
pub mod subs;
pub mod vcard;
pub mod web;
pub mod xml;

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::middleware;
use axum::routing::{any, get};
use parking_lot::Mutex;
use rusqlite::Connection;

pub struct App {
    pub cfg: config::Config,
    /// The one database connection. Never held across an `.await`.
    pub db: Mutex<Connection>,
    /// Marks this database's sync history; part of every sync token (see
    /// `db::sync_epoch`).
    pub sync_epoch: String,
    pub limiter: auth::Limiter,
    /// Two-step secrets being set up: user id → (secret, started).
    pub pending_totp: Mutex<HashMap<i64, (String, i64)>>,
    /// Only one backup or restore runs at a time.
    pub backup_lock: tokio::sync::Mutex<()>,
}

pub type State = Arc<App>;

impl App {
    pub fn new(cfg: config::Config, conn: Connection) -> State {
        let sync_epoch = db::sync_epoch(&conn).expect("reading the database");
        Arc::new(Self {
            cfg,
            sync_epoch,
            db: Mutex::new(conn),
            limiter: auth::Limiter::default(),
            pending_totp: Mutex::new(HashMap::new()),
            backup_lock: tokio::sync::Mutex::new(()),
        })
    }
}

/// Every route, wrapped in the request guard.
pub fn router(state: State) -> Router {
    let max = state.cfg.max_upload;
    Router::new()
        .route("/.well-known/carddav", any(dav::well_known))
        .route("/.well-known/caldav", any(dav::well_known))
        .route("/dav", any(dav::handle))
        .route("/dav/", any(dav::handle))
        .route("/dav/{*path}", any(dav::handle))
        .route("/feed/{file}", get(feeds::serve))
        .nest("/api", api::routes(state.clone()))
        .route("/", get(web::index))
        .route("/{*path}", get(web::asset))
        .layer(axum::extract::DefaultBodyLimit::max(max))
        .layer(middleware::from_fn_with_state(state.clone(), guard::guard))
        .with_state(state)
}
