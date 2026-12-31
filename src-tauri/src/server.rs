//! Loopback axum server: SSE transfer-progress events for the desktop
//! webview. USB pull/push reports progress through `emit` on the same
//! broadcast channel the SSE endpoint streams.

use std::{
    collections::HashMap, convert::Infallible, path::PathBuf, sync::atomic::AtomicBool, sync::Arc,
};

use axum::{
    extract::State,
    response::{
        sse::{Event, KeepAlive, Sse},
        Response,
    },
    routing::get,
    Router,
};
use tokio::sync::broadcast;
use tokio_stream::{wrappers::BroadcastStream, StreamExt};

/// Emit a progress event at most once per this many bytes received.
pub const PROGRESS_CHUNK: u64 = 1024 * 1024;

#[derive(Clone)]
pub struct TransferEvent {
    pub name: String,
    pub data: String,
}

pub struct AppState {
    events: broadcast::Sender<TransferEvent>,
    /// Canonicalized destination folder for incoming files; swapped in place
    /// at runtime by `set_upload_dir`. RwLock, not a plain field: the state
    /// outlives every command and USB pull that reads it.
    pub upload_dir: parking_lot::RwLock<PathBuf>,
    cancels: parking_lot::Mutex<HashMap<String, Arc<AtomicBool>>>,
}

pub fn new_state(
    events: broadcast::Sender<TransferEvent>,
    upload_dir: PathBuf,
) -> std::io::Result<Arc<AppState>> {
    std::fs::create_dir_all(&upload_dir)?;
    Ok(Arc::new(AppState {
        events,
        upload_dir: parking_lot::RwLock::new(upload_dir.canonicalize()?),
        cancels: parking_lot::Mutex::new(HashMap::new()),
    }))
}

impl AppState {
    /// Current canonicalized upload destination.
    pub fn upload_dir(&self) -> PathBuf {
        self.upload_dir.read().clone()
    }

    pub fn set_upload_dir(&self, dir: PathBuf) {
        *self.upload_dir.write() = dir;
    }

    pub fn register_cancel(&self, key: &str) -> Arc<AtomicBool> {
        let token = Arc::new(AtomicBool::new(false));
        self.cancels.lock().insert(key.to_owned(), token.clone());
        token
    }

    pub fn cancel(&self, key: &str) {
        if let Some(token) = self.cancels.lock().get(key) {
            token.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn unregister_cancel(&self, key: &str, token: &Arc<AtomicBool>) {
        let mut cancels = self.cancels.lock();
        // Why: a retry can re-register the same key before the previous task
        // unwinds, so only remove the token this task registered
        // (cancel_registry_flags_only_registered_transfers in this file).
        if cancels.get(key).is_some_and(|t| Arc::ptr_eq(t, token)) {
            cancels.remove(key);
        }
    }
}

/// Bind `addr` on `start`, falling back to the next ports if busy. The
/// returned listener stays bound (so the port is reserved until served) and
/// is set non-blocking — tokio's `from_std` requires it but doesn't set it.
pub fn bind_with_fallback(addr: &str, start: u16) -> std::io::Result<std::net::TcpListener> {
    let mut last_err = None;
    for port in start..start + 10 {
        match std::net::TcpListener::bind((addr, port)) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                return Ok(listener);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::other(format!("no free port in {start}..{}", start + 10))
    }))
}

pub fn router(state: Arc<AppState>) -> Router {
    // Permissive CORS: the Tauri webview (http://tauri.localhost) subscribes
    // to /api/events cross-origin. No credentials, local-only personal app.
    Router::new()
        .route("/api/events", get(events))
        .layer(axum::middleware::from_fn(log_requests))
        .layer(tower_http::cors::CorsLayer::permissive())
        .with_state(state)
}

/// Request log for debugging from a console (`tauri dev`); invisible in the
/// windowed release build. Not telemetry — local stdout only.
async fn log_requests(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let resp = next.run(req).await;
    eprintln!("lan-drop: {method} {uri} -> {}", resp.status());
    resp
}

/// Canonical paths carry the Windows verbatim `\\?\` prefix; strip it so the
/// result still works as a real path. Internal code must keep the canonical form.
pub fn real(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r#"\\?\"#)
        .to_owned()
}

/// `real`, with the user's home folder shortened to `~` — for text the user
/// only reads; never pass the result back in as a path.
pub fn display(path: &std::path::Path) -> String {
    let plain = real(path);
    match std::env::home_dir().and_then(|home| std::path::Path::new(&plain).strip_prefix(home).ok())
    {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => plain,
    }
}

async fn events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(state.events.subscribe()).filter_map(|msg| {
        let ev = msg.ok()?;
        Some(Ok(Event::default().event(ev.name).data(ev.data)))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

pub fn emit(tx: &broadcast::Sender<TransferEvent>, name: &str, data: serde_json::Value) {
    // Send errors (no subscribers / lagged) are fine: SSE is best-effort.
    let _ = tx.send(TransferEvent {
        name: name.to_string(),
        data: data.to_string(),
    });
}

/// Keep only the file name, replace Windows-reserved characters, drop trailing
/// dots/spaces (invalid on NTFS).
pub fn sanitize_filename(raw: &str) -> String {
    let name = raw
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("file");
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed.to_string()
    }
}

/// `photo.jpg` → `photo (1).jpg` if the destination already exists.
pub async fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let base = dir.join(name);
    if !tokio::fs::try_exists(&base).await.unwrap_or(false) {
        return base;
    }
    let stem = std::path::Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..1000u32 {
        let candidate = dir.join(format!("{stem} ({n}){ext}"));
        if !tokio::fs::try_exists(&candidate).await.unwrap_or(false) {
            return candidate;
        }
    }
    dir.join(format!("{}-{name}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_paths_and_reserved_chars() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("a<b>c:d\"e|f?g*h"), "a_b_c_d_e_f_g_h");
        assert_eq!(sanitize_filename("trailing... "), "trailing");
        assert_eq!(sanitize_filename(""), "file");
        assert_eq!(sanitize_filename("dir/"), "file");
    }

    #[test]
    fn cancel_registry_flags_only_registered_transfers() {
        let (events, _keep) = broadcast::channel(4);
        let dir = std::env::temp_dir().join(format!("lan-drop-cancel-{}", std::process::id()));
        let state = new_state(events, dir.clone()).unwrap();
        let token = state.register_cancel("/a.jpg");
        state.cancel("/a.jpg");
        assert!(token.load(std::sync::atomic::Ordering::Relaxed));
        let second = state.register_cancel("/a.jpg");
        state.unregister_cancel("/a.jpg", &token);
        state.cancel("/a.jpg");
        assert!(second.load(std::sync::atomic::Ordering::Relaxed));
        state.unregister_cancel("/a.jpg", &second);
        assert!(state.cancels.lock().is_empty());
        state.cancel("/missing");
        let fresh = state.register_cancel("/a.jpg");
        assert!(!fresh.load(std::sync::atomic::Ordering::Relaxed));
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn display_shortens_home_and_real_keeps_path() {
        let sep = std::path::MAIN_SEPARATOR;
        let home = std::env::home_dir().expect("home dir");
        assert_eq!(real(&home), home.display().to_string());
        assert_eq!(real(std::path::Path::new(r#"\\?\C:\x"#)), r"C:\x");
        assert_eq!(display(&home), "~");
        assert_eq!(display(&home.join("Downloads")), format!("~{sep}Downloads"));
        let sibling = PathBuf::from(format!("{}x", home.display()));
        assert_eq!(display(&sibling), sibling.display().to_string());
        let verbatim = PathBuf::from(format!(r#"\\?\{}"#, home.display()));
        assert_eq!(display(&verbatim), "~");
        assert_eq!(
            display(&verbatim.join("Downloads")),
            format!("~{sep}Downloads")
        );
        assert_eq!(display(std::path::Path::new(r#"\\?\D:\x"#)), r"D:\x");
    }
}
