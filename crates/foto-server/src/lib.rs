//! Foto's local server.
//!
//! One HTTP server on the computer serves two audiences:
//! - the desktop UI (`/`, `/api/*`), answered only to this computer itself;
//! - the phone import page (`/phone`, `/m/*`), answered on the local network to
//!   phones that carry the pairing token from the QR code.
//!
//! The desktop UI hears about everything that happens (uploads moving, photos
//! stored, duplicates skipped) through one event stream, `/api/events`.

pub mod config;
mod devices;
mod phones;
mod pick;

use anyhow::{Context, Result};
use axum::{
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Path as UrlPath, Query, Request, State},
    http::{header, HeaderMap, StatusCode, Uri},
    middleware::{self, Next},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post, put},
    Json, Router,
};
use foto_core::{
    uploads::{ChunkError, NewUpload, MAX_CHUNK},
    Layout, Library, MediaItem, Outcome,
};
use futures_util::Stream;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_stream::{wrappers::BroadcastStream, StreamExt};

pub use config::Config;

#[derive(rust_embed::Embed)]
#[folder = "../../web/dist"]
struct WebAssets;

/// Something the desktop UI should know about, sent on `/api/events`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    PhoneSeen {
        device: String,
    },
    /// A phone found files the library already has and will not send them.
    Skipped {
        device: String,
        count: u64,
    },
    UploadProgress {
        id: String,
        name: String,
        device: String,
        received: u64,
        size: u64,
    },
    Imported {
        item: MediaItem,
        device: String,
    },
    Duplicate {
        name: String,
        existing: MediaItem,
        device: String,
    },
    Failed {
        name: String,
        error: String,
        device: String,
    },
    Task {
        kind: String,
        done: u64,
        total: u64,
        label: String,
    },
    TaskDone {
        kind: String,
        summary: String,
    },
    LibraryChanged,
    /// Putting photos onto a phone: "sending", then "done" or "error".
    PhoneSend {
        device: String,
        state: String,
        done: u64,
        total: u64,
        message: Option<String>,
    },
    /// The plugged-in devices and what each holds.
    Devices {
        devices: Vec<devices::DeviceView>,
    },
}

pub struct AppState {
    lib: RwLock<Arc<Library>>,
    config: Mutex<Config>,
    /// Where the config is saved; `None` keeps it in memory (tests).
    config_path: Option<PathBuf>,
    events: broadcast::Sender<Event>,
    port: Mutex<u16>,
    sources: devices::Sources,
    devices: Mutex<std::collections::BTreeMap<String, devices::DeviceView>>,
    watch_seen: Mutex<devices::Seen>,
    /// When each device was last listed, to retry ones that showed nothing.
    last_scan: Mutex<std::collections::HashMap<String, std::time::Instant>>,
}

type Shared = Arc<AppState>;

impl AppState {
    pub fn new(config: Config, config_path: Option<PathBuf>) -> Result<Shared> {
        Self::with_sources(config, config_path, foto_devices::sources())
    }

    /// With the given device sources (tests use fake ones).
    pub fn with_sources(
        config: Config,
        config_path: Option<PathBuf>,
        sources: Vec<Box<dyn foto_devices::Source>>,
    ) -> Result<Shared> {
        let lib = Library::open(&config.library)?;
        let (events, _) = broadcast::channel(1024);
        Ok(Arc::new(AppState {
            lib: RwLock::new(Arc::new(lib)),
            port: Mutex::new(config.port),
            config: Mutex::new(config),
            config_path,
            events,
            sources: Arc::new(sources),
            devices: Default::default(),
            watch_seen: Default::default(),
            last_scan: Default::default(),
        }))
    }

    pub fn library(&self) -> Arc<Library> {
        self.lib.read().clone()
    }

    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
    }

    fn save_config(&self) -> Result<()> {
        if let Some(p) = &self.config_path {
            self.config.lock().save(p)?;
        }
        Ok(())
    }

    /// The link a phone opens, one per address this computer has on the LAN.
    pub fn phone_urls(&self) -> Vec<String> {
        let port = *self.port.lock();
        let token = self.config.lock().token.clone();
        lan_addresses()
            .into_iter()
            .map(|ip| format!("http://{ip}:{port}/phone#t={token}"))
            .collect()
    }
}

/// Private IPv4 addresses of this computer, the likeliest first.
pub fn lan_addresses() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    if let Ok(IpAddr::V4(ip)) = local_ip_address::local_ip() {
        out.push(ip);
    }
    if let Ok(all) = local_ip_address::list_afinet_netifas() {
        for (_, ip) in all {
            if let IpAddr::V4(v4) = ip {
                if v4.is_private() && !out.contains(&v4) {
                    out.push(v4);
                }
            }
        }
    }
    if out.is_empty() {
        out.push(Ipv4Addr::LOCALHOST);
    }
    out
}

/// Error answer: a status and a message the UI can show as it is.
struct ApiError(StatusCode, String, Option<serde_json::Value>);

impl ApiError {
    fn bad(msg: impl Into<String>) -> Self {
        ApiError(StatusCode::BAD_REQUEST, msg.into(), None)
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        if e.downcast_ref::<foto_core::CorruptFile>().is_some() {
            return ApiError(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("{e:#}"),
                Some(json!({"corrupt": true})),
            );
        }
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"), None)
    }
}
impl From<tokio::task::JoinError> for ApiError {
    fn from(e: tokio::task::JoinError) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.1 });
        if let (Some(extra), Some(obj)) = (self.2, body.as_object_mut()) {
            if let Some(e) = extra.as_object() {
                obj.extend(e.clone());
            }
        }
        (self.0, Json(body)).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

/// Runs blocking library work off the async threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> ApiResult<T> {
    Ok(tokio::task::spawn_blocking(f).await??)
}

pub fn router(state: Shared) -> Router {
    let desktop = Router::new()
        .route("/api/state", get(api_state))
        .route("/api/media", get(api_media))
        .route("/api/media/{id}", get(api_item))
        .route("/api/thumb/{id}", get(api_thumb))
        .route("/api/file/{id}", get(api_file))
        .route("/api/reveal/{id}", post(api_reveal))
        .route("/api/events", get(api_events))
        .route("/api/layout/preview", post(api_layout_preview))
        .route("/api/layout", put(api_set_layout))
        .route("/api/reorganize", post(api_reorganize))
        .route("/api/scan", post(api_scan))
        .route("/api/import-folder", post(api_import_folder))
        .route("/api/pick-folder", post(api_pick_folder))
        .route("/api/library", post(api_switch_library))
        .route("/api/pairing/reset", post(api_reset_pairing))
        .route("/api/devices", get(api_devices))
        .route("/api/devices/scan", post(api_device_scan))
        .route("/api/devices/import", post(api_device_import))
        .route("/api/devices/auto", post(api_device_auto))
        .route(
            "/api/watch-folders",
            get(api_watch_folders).put(api_set_watch_folders),
        )
        .route("/api/bluetooth/receive", post(api_bluetooth_receive))
        .route("/api/phones", get(api_phones).put(api_set_phones))
        .route("/api/phones/send", post(api_phone_send))
        .route("/api/phones/open-apple", post(api_open_apple))
        .layer(middleware::from_fn(only_this_computer));

    let phone = Router::new()
        .route("/m/hello", post(m_hello))
        .route("/m/check", post(m_check))
        .route("/m/uploads", post(m_begin))
        .route(
            "/m/uploads/{id}",
            put(m_chunk)
                .delete(m_cancel)
                .layer(DefaultBodyLimit::max(MAX_CHUNK as usize + 64 * 1024)),
        )
        .route("/m/uploads/{id}/finish", post(m_finish))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            paired_phones_only,
        ));

    Router::new()
        .merge(desktop)
        .merge(phone)
        .fallback(static_files)
        .with_state(state)
}

/// Starts the server on `0.0.0.0:<port>` (or the next free port). Returns the
/// port it listens on; the server runs until the runtime stops.
pub async fn start(state: Shared) -> Result<u16> {
    let wanted = *state.port.lock();
    let mut listener = None;
    for port in wanted..wanted.saturating_add(20) {
        if let Ok(l) = tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await {
            listener = Some(l);
            break;
        }
    }
    let listener = listener.with_context(|| format!("no free port from {wanted}"))?;
    let port = listener.local_addr()?.port();
    *state.port.lock() = port;
    tokio::spawn(devices::run(state.clone()));
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("server stopped: {e}");
        }
    });
    Ok(port)
}

// ---- guards -----------------------------------------------------------------

/// The desktop UI and its API answer only to this computer.
async fn only_this_computer(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            "Foto's library is only open on the computer it runs on.",
        )
            .into_response();
    }
    next.run(req).await
}

async fn paired_phones_only(State(st): State<Shared>, req: Request, next: Next) -> Response {
    let token = st.config.lock().token.clone();
    let given = req
        .headers()
        .get("x-foto-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(given.as_bytes(), token.as_bytes()) {
        return ApiError(
            StatusCode::UNAUTHORIZED,
            "This link is no longer paired. Scan the QR code on your computer again.".into(),
            None,
        )
        .into_response();
    }
    next.run(req).await
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---- static files -----------------------------------------------------------

async fn static_files(ConnectInfo(addr): ConnectInfo<SocketAddr>, uri: Uri) -> Response {
    let mut path = uri.path().trim_start_matches('/').to_string();
    if path.is_empty() {
        if !addr.ip().is_loopback() {
            // A phone that opened the bare address: send it to the import page.
            return (StatusCode::FOUND, [(header::LOCATION, "/phone")]).into_response();
        }
        path = "index.html".into();
    } else if path == "phone" || path == "phone/" {
        path = "phone.html".into();
    }
    if path == "index.html" && !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            "Foto's library is only open on the computer it runs on.",
        )
            .into_response();
    }
    match WebAssets::get(&path) {
        Some(file) => {
            let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
            (
                [(header::CONTENT_TYPE, file.metadata.mimetype().to_string()), (header::CACHE_CONTROL, cache.to_string())],
                file.data,
            )
                .into_response()
        }
        None if path == "index.html" || path == "phone.html" => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<h1>Foto</h1><p>The web UI was not built into this binary. Run <code>npm run build</code> in <code>web/</code> and build again.</p>",
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

// ---- desktop API ------------------------------------------------------------

async fn api_state(State(st): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let lib = st.library();
    let (stats, layout, uploads) =
        blocking(move || Ok((lib.stats()?, lib.layout()?, lib.open_uploads()?))).await?;
    let urls = st.phone_urls();
    let qr = urls.first().map(|u| qr_svg(u)).unwrap_or_default();
    Ok(Json(json!({
        "library": st.library().root(),
        "stats": stats,
        "layout": layout,
        "tokens": foto_core::template::TOKENS.iter().map(|(n, d)| json!({"name": n, "about": d})).collect::<Vec<_>>(),
        "phone": { "urls": urls, "qr": qr },
        "open_uploads": uploads,
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

fn qr_svg(text: &str) -> String {
    use qrcode::render::svg;
    match qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M) {
        Ok(code) => code
            .render::<svg::Color>()
            .min_dimensions(260, 260)
            .quiet_zone(false)
            .dark_color(svg::Color("#0b0d12"))
            .light_color(svg::Color("#ffffff"))
            .build(),
        Err(_) => String::new(),
    }
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    offset: u64,
    #[serde(default = "default_limit")]
    limit: u64,
}
fn default_limit() -> u64 {
    200
}

async fn api_media(
    State(st): State<Shared>,
    Query(p): Query<Page>,
) -> ApiResult<Json<Vec<MediaItem>>> {
    let lib = st.library();
    Ok(Json(
        blocking(move || lib.list(p.offset, p.limit.min(2000))).await?,
    ))
}

async fn item_or_404(st: &Shared, id: i64) -> ApiResult<(Arc<Library>, MediaItem)> {
    let lib = st.library();
    let l2 = lib.clone();
    let item = blocking(move || l2.get(id)).await?;
    item.map(|i| (lib, i))
        .ok_or(ApiError(StatusCode::NOT_FOUND, "no such item".into(), None))
}

async fn api_item(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<MediaItem>> {
    Ok(Json(item_or_404(&st, id).await?.1))
}

async fn api_thumb(State(st): State<Shared>, UrlPath(id): UrlPath<i64>) -> ApiResult<Response> {
    let (lib, item) = item_or_404(&st, id).await?;
    let made = tokio::task::spawn_blocking(move || lib.thumbnail(&item)).await?;
    match made {
        Ok(path) => {
            let bytes = tokio::fs::read(path)
                .await
                .map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
            Ok((
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                ],
                bytes,
            )
                .into_response())
        }
        Err(_) => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

async fn api_file(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<i64>,
    req: Request,
) -> ApiResult<Response> {
    let (lib, item) = item_or_404(&st, id).await?;
    let path = lib.abs_path(&item);
    // ServeFile answers Range requests, so videos can seek.
    // ServeFile never fails (its error type is Infallible).
    let Ok(mut res) = tower::ServiceExt::oneshot(
        tower_http::services::ServeFile::new_with_mime(
            path,
            &foto_core::meta::mime_of(&item.original_name)
                .parse()
                .unwrap(),
        ),
        req,
    )
    .await;
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        "private, max-age=3600".parse().unwrap(),
    );
    Ok(res.map(Body::new))
}

async fn api_reveal(State(st): State<Shared>, UrlPath(id): UrlPath<i64>) -> ApiResult<StatusCode> {
    let (lib, item) = item_or_404(&st, id).await?;
    let path = lib.abs_path(&item);
    reveal(&path).map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Shows a file in Explorer / Finder / the file manager.
fn reveal(path: &std::path::Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        open::that_detached(path.parent().unwrap_or(path))?;
    }
    Ok(())
}

async fn api_events(
    State(st): State<Shared>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let stream = BroadcastStream::new(st.events.subscribe()).filter_map(|e| {
        e.ok()
            .map(|e| Ok(SseEvent::default().data(serde_json::to_string(&e).unwrap_or_default())))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn api_layout_preview(
    State(st): State<Shared>,
    Json(layout): Json<Layout>,
) -> ApiResult<Json<serde_json::Value>> {
    if let Err(e) = layout.validate() {
        return Ok(Json(json!({ "error": format!("{e:#}") })));
    }
    let lib = st.library();
    let plan = blocking(move || lib.plan_reorganize(&layout)).await?;
    let samples: Vec<_> = plan.iter().take(8).collect();
    Ok(Json(json!({ "moves": plan.len(), "samples": samples })))
}

async fn api_set_layout(
    State(st): State<Shared>,
    Json(layout): Json<Layout>,
) -> ApiResult<StatusCode> {
    layout
        .validate()
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    let lib = st.library();
    blocking(move || lib.set_layout(&layout)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_reorganize(
    State(st): State<Shared>,
    Json(layout): Json<Layout>,
) -> ApiResult<StatusCode> {
    layout
        .validate()
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    let lib = st.library();
    let st2 = st.clone();
    tokio::task::spawn_blocking(move || {
        let res = lib.reorganize(&layout, |done, total| {
            st2.emit(Event::Task {
                kind: "reorganize".into(),
                done: done as u64,
                total: total as u64,
                label: "Moving files".into(),
            })
        });
        let summary = match res {
            Ok(n) => format!("Moved {n} files into the new layout"),
            Err(e) => format!("Reorganizing stopped: {e:#}"),
        };
        st2.emit(Event::TaskDone {
            kind: "reorganize".into(),
            summary,
        });
        st2.emit(Event::LibraryChanged);
    });
    Ok(StatusCode::ACCEPTED)
}

async fn api_scan(State(st): State<Shared>) -> ApiResult<Json<foto_core::ScanReport>> {
    let lib = st.library();
    let report = blocking(move || lib.scan()).await?;
    st.emit(Event::LibraryChanged);
    Ok(Json(report))
}

#[derive(Deserialize)]
struct FolderReq {
    path: PathBuf,
}

async fn api_import_folder(
    State(st): State<Shared>,
    Json(req): Json<FolderReq>,
) -> ApiResult<StatusCode> {
    if !req.path.is_dir() {
        return Err(ApiError::bad(format!(
            "{} is not a folder",
            req.path.display()
        )));
    }
    let lib = st.library();
    let (root, path) = (
        lib.root()
            .canonicalize()
            .unwrap_or(lib.root().to_path_buf()),
        req.path.canonicalize().unwrap_or(req.path.clone()),
    );
    if path.starts_with(&root) {
        return Err(ApiError::bad("that folder is already in the library"));
    }
    if root.starts_with(&path) {
        return Err(ApiError::bad(
            "that folder holds the library itself; choose the folders beside it",
        ));
    }
    let st2 = st.clone();
    let source = req
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Import".into());
    tokio::task::spawn_blocking(move || {
        // Count first, so the progress bar knows the whole.
        let total = walkdir::WalkDir::new(&req.path)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && foto_core::meta::kind_of(&e.file_name().to_string_lossy()).is_some()
            })
            .count() as u64;
        let mut done = 0u64;
        let report = lib.import_folder(&req.path, &source, |path, res| {
            done += 1;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            match res {
                Ok(Outcome::Imported { item }) => st2.emit(Event::Imported {
                    item: item.clone(),
                    device: source.clone(),
                }),
                Ok(Outcome::Duplicate { existing }) => st2.emit(Event::Duplicate {
                    name: name.clone(),
                    existing: existing.clone(),
                    device: source.clone(),
                }),
                Err(e) => st2.emit(Event::Failed {
                    name: name.clone(),
                    error: format!("{e:#}"),
                    device: source.clone(),
                }),
            }
            st2.emit(Event::Task {
                kind: "import".into(),
                done,
                total,
                label: name,
            });
        });
        st2.emit(Event::TaskDone {
            kind: "import".into(),
            summary: format!(
                "Imported {} new, skipped {} already in the library{}",
                report.imported,
                report.duplicates,
                if report.failed.is_empty() {
                    String::new()
                } else {
                    format!(", {} failed", report.failed.len())
                }
            ),
        });
    });
    Ok(StatusCode::ACCEPTED)
}

async fn api_pick_folder() -> ApiResult<Json<serde_json::Value>> {
    let path = blocking(pick::folder).await?;
    Ok(Json(json!({ "path": path })))
}

async fn api_switch_library(
    State(st): State<Shared>,
    Json(req): Json<FolderReq>,
) -> ApiResult<StatusCode> {
    let path = req.path.clone();
    let lib = blocking(move || Library::open(&path)).await?;
    *st.lib.write() = Arc::new(lib);
    st.config.lock().library = req.path;
    st.save_config()?;
    st.emit(Event::LibraryChanged);
    Ok(StatusCode::NO_CONTENT)
}

async fn api_reset_pairing(State(st): State<Shared>) -> ApiResult<StatusCode> {
    st.config.lock().token = Config::new_token();
    st.save_config()?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- devices, watched folders, Bluetooth ------------------------------------

async fn api_devices(State(st): State<Shared>) -> Json<Vec<devices::DeviceView>> {
    Json(st.devices.lock().values().cloned().collect())
}

#[derive(Deserialize)]
struct DeviceReq {
    id: String,
    #[serde(default)]
    on: bool,
}

async fn api_device_scan(State(st): State<Shared>, Json(r): Json<DeviceReq>) -> StatusCode {
    tokio::task::spawn_blocking(move || devices::scan(&st, &r.id));
    StatusCode::ACCEPTED
}

async fn api_device_import(State(st): State<Shared>, Json(r): Json<DeviceReq>) -> StatusCode {
    tokio::task::spawn_blocking(move || devices::import(&st, &r.id));
    StatusCode::ACCEPTED
}

async fn api_device_auto(
    State(st): State<Shared>,
    Json(r): Json<DeviceReq>,
) -> ApiResult<StatusCode> {
    let s2 = st.clone();
    blocking(move || devices::set_auto(&s2, &r.id, r.on)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_watch_folders(State(st): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let s2 = st.clone();
    let folders = blocking(move || Ok(devices::watch_folders(&s2))).await?;
    Ok(Json(
        json!({ "folders": folders, "inbox": devices::default_inbox(), "bluetooth_here": cfg!(windows) }),
    ))
}

async fn api_set_watch_folders(
    State(st): State<Shared>,
    Json(folders): Json<Vec<devices::WatchFolder>>,
) -> ApiResult<StatusCode> {
    devices::check_watch_folders(&st, &folders).map_err(|e| ApiError::bad(format!("{e:#}")))?;
    for f in &folders {
        std::fs::create_dir_all(&f.path)
            .map_err(|e| ApiError::bad(format!("cannot use {}: {e}", f.path.display())))?;
    }
    st.library().set_setting(devices::WATCH_KEY, &folders)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_bluetooth_receive() -> ApiResult<StatusCode> {
    devices::bluetooth_receive().map_err(|e| ApiError::bad(format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_phones(State(st): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let s2 = st.clone();
    let (sets, folders) =
        blocking(move || Ok((phones::views(&s2)?, s2.library().folders()?))).await?;
    let lib = st.library();
    let devices: Vec<serde_json::Value> = st
        .devices
        .lock()
        .values()
        .filter(|d| d.kind == "phone")
        .map(|d| {
            let apple = phones::is_apple(&d.name);
            let can_put = !apple
                && devices::source_for(&st, &d.id).is_some_and(|i| st.sources[i].can_put(&d.id));
            json!({
                "id": d.id, "name": d.name, "apple": apple, "can_put": can_put,
                "default_folder": phones::default_folder(lib.root(), &d.name),
            })
        })
        .collect();
    Ok(Json(json!({
        "sets": sets, "folders": folders, "devices": devices,
        "phone_dest": phones::PHONE_DEST, "windows": cfg!(windows),
    })))
}

async fn api_set_phones(
    State(st): State<Shared>,
    Json(sets): Json<Vec<foto_core::phones::PhoneSet>>,
) -> ApiResult<StatusCode> {
    let s2 = st.clone();
    blocking(move || phones::save(&s2, sets))
        .await
        .map_err(|e| ApiError::bad(e.1))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PhoneSendReq {
    device: String,
    #[serde(default)]
    open_apple: bool,
}

async fn api_phone_send(State(st): State<Shared>, Json(r): Json<PhoneSendReq>) -> StatusCode {
    tokio::task::spawn_blocking(move || phones::send(&st, &r.device, r.open_apple));
    StatusCode::ACCEPTED
}

async fn api_open_apple() -> ApiResult<StatusCode> {
    phones::open_apple_devices().map_err(|e| ApiError::bad(format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- phone API --------------------------------------------------------------

#[derive(Deserialize)]
struct Hello {
    device: String,
}

async fn m_hello(State(st): State<Shared>, Json(h): Json<Hello>) -> Json<serde_json::Value> {
    st.emit(Event::PhoneSeen { device: h.device });
    let lib = st.library();
    let name = lib
        .root()
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Foto".into());
    Json(json!({ "library": name, "max_chunk": MAX_CHUNK }))
}

#[derive(Deserialize)]
struct CheckReq {
    files: Vec<CheckFile>,
    #[serde(default)]
    device: String,
}
#[derive(Deserialize)]
struct CheckFile {
    size: u64,
    quick: String,
}

async fn m_check(
    State(st): State<Shared>,
    Json(req): Json<CheckReq>,
) -> ApiResult<Json<serde_json::Value>> {
    let lib = st.library();
    let device = req.device.clone();
    let known = blocking(move || {
        req.files
            .iter()
            .map(|f| lib.probably_known(f.size, &f.quick))
            .collect::<Result<Vec<_>>>()
    })
    .await?;
    let count = known.iter().filter(|k| **k).count() as u64;
    if count > 0 {
        st.emit(Event::Skipped { device, count });
    }
    Ok(Json(json!({ "known": known })))
}

#[derive(Deserialize)]
struct BeginReq {
    key: String,
    name: String,
    size: u64,
    last_modified: Option<i64>,
    quick: String,
    device: String,
}

async fn m_begin(
    State(st): State<Shared>,
    Json(r): Json<BeginReq>,
) -> ApiResult<Json<foto_core::uploads::UploadState>> {
    if foto_core::meta::kind_of(&r.name).is_none() {
        return Err(ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("{} is not a photo or video", r.name),
            None,
        ));
    }
    let lib = st.library();
    let state = blocking(move || {
        lib.begin_upload(&NewUpload {
            client_key: &r.key,
            name: &r.name,
            size: r.size,
            last_modified: r.last_modified,
            quick: &r.quick,
            device: &r.device,
        })
    })
    .await?;
    Ok(Json(state))
}

#[derive(Deserialize)]
struct ChunkQuery {
    offset: u64,
}

async fn m_chunk(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<ChunkQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<serde_json::Value>> {
    let chunk_hash = headers
        .get("x-chunk-hash")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let lib = st.library();
    let id2 = id.clone();
    let res = tokio::task::spawn_blocking(move || {
        let r = lib.write_chunk(&id2, q.offset, &body, &chunk_hash);
        (r, lib.upload_state(&id2).ok().flatten())
    })
    .await?;
    match res {
        (Ok(received), Some(up)) => {
            st.emit(Event::UploadProgress {
                id,
                name: up.name,
                device: up.device,
                received,
                size: up.size,
            });
            Ok(Json(json!({ "received": received })))
        }
        (Ok(received), None) => Ok(Json(json!({ "received": received }))),
        (Err(ChunkError::WrongOffset { received }), _) => Err(ApiError(
            StatusCode::CONFLICT,
            format!("expected the chunk at byte {received}"),
            Some(json!({ "received": received })),
        )),
        (Err(ChunkError::Damaged), _) => Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the chunk was damaged on the way".into(),
            Some(json!({"damaged": true})),
        )),
        (Err(ChunkError::Unknown), _) => Err(ApiError(
            StatusCode::NOT_FOUND,
            "unknown upload".into(),
            None,
        )),
        (Err(ChunkError::TooLarge), _) => Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the chunk is too large".into(),
            None,
        )),
        (Err(ChunkError::Io(e)), _) => Err(ApiError::from(e)),
    }
}

#[derive(Deserialize)]
struct FinishReq {
    hash: String,
}

async fn m_finish(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
    Json(r): Json<FinishReq>,
) -> ApiResult<Json<Outcome>> {
    let lib = st.library();
    let id2 = id.clone();
    let up = {
        let lib = lib.clone();
        let id = id.clone();
        blocking(move || lib.upload_state(&id)).await?
    };
    let (name, device) = up.map(|u| (u.name, u.device)).unwrap_or_default();
    let res = blocking(move || lib.finish_upload(&id2, &r.hash)).await;
    match &res {
        Ok(Outcome::Imported { item }) => st.emit(Event::Imported {
            item: item.clone(),
            device,
        }),
        Ok(Outcome::Duplicate { existing }) => st.emit(Event::Duplicate {
            name,
            existing: existing.clone(),
            device,
        }),
        Err(e) => st.emit(Event::Failed {
            name,
            error: e.1.clone(),
            device,
        }),
    }
    res.map(Json)
}

async fn m_cancel(State(st): State<Shared>, UrlPath(id): UrlPath<String>) -> ApiResult<StatusCode> {
    let lib = st.library();
    blocking(move || lib.cancel_upload(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
