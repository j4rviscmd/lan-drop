//! USB mode: talk to the iPhone over Apple's own stack (usbmuxd → lockdown →
//! AFC), Filey-style. Requires Apple Mobile Device Service (iTunes or the
//! "Apple Devices" Microsoft Store app) to provide usbmuxd on Windows, and a
//! one-time USB pairing with the device unlocked. After that, file transfer
//! involves no browser, no certificates, and no iOS permissions.
//!
//! Scope: the media partition via `com.apple.afc` — full read access
//! (DCIM camera roll, Recordings, Books, …) and write access to the partition
//! root (PC↔PC "USB stick" usage). Writing into the Photos library is not
//! possible through AFC.

use idevice::{
    provider::IdeviceProvider,
    services::{
        afc::{opcode::AfcFopenMode, AfcClient},
        house_arrest::HouseArrestClient,
        installation_proxy::InstallationProxyClient,
        lockdown::LockdownClient,
    },
    usbmuxd::{UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice},
    IdeviceService,
};
use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::server;

pub const LABEL: &str = "lan-drop";
/// Chunk size for both directions; AFC packets carry it fine and it keeps
/// progress events at a sensible rate.
const CHUNK: usize = 1024 * 1024;

/// Error text returned by `usb_pull`/`usb_push` when `usb_cancel` stopped them.
pub const CANCELLED: &str = "cancelled";

fn is_cancelled(token: &std::sync::atomic::AtomicBool) -> bool {
    token.load(std::sync::atomic::Ordering::Relaxed)
}

struct CopyCtx<'a> {
    events: &'a tokio::sync::broadcast::Sender<server::TransferEvent>,
    token: &'a std::sync::atomic::AtomicBool,
}

fn es(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// usbmuxd lives at 127.0.0.1:27015 on Windows (Apple Mobile Device Service).
fn mux_addr() -> Result<UsbmuxdAddr, String> {
    if let Ok(addr) = UsbmuxdAddr::from_env_var() {
        return Ok(addr);
    }
    let addr: std::net::SocketAddr = "127.0.0.1:27015"
        .parse()
        .map_err(|e: std::net::AddrParseError| e.to_string())?;
    Ok(UsbmuxdAddr::TcpSocket(addr))
}

async fn mux() -> Result<UsbmuxdConnection, String> {
    mux_addr()?.connect(0).await.map_err(|e| {
        format!("cannot reach usbmuxd (is iTunes or the Apple Devices app installed?): {e}")
    })
}

pub async fn device(udid: &str) -> Result<(UsbmuxdDevice, UsbmuxdAddr), String> {
    let addr = mux_addr()?;
    let mut mux = addr.connect(0).await.map_err(es)?;
    let dev = mux
        .get_device(udid)
        .await
        .map_err(|e| format!("device {udid} not connected: {e}"))?;
    Ok((dev, addr))
}

/// Stable host identity for the pairing record, persisted in the app data dir.
fn host_id(app: &tauri::AppHandle) -> Result<String, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("host_id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        let id = id.trim().to_string();
        if !id.is_empty() {
            return Ok(id);
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    std::fs::write(&path, &id).map_err(es)?;
    Ok(id)
}

// Why: PartialEq lets watch_devices diff consecutive polls and emit only on change.
#[derive(Serialize, PartialEq)]
pub struct UsbDeviceEntry {
    pub udid: String,
    pub connection: String,
}

/// Event carrying the usbmuxd device set; emitted only when the set changes.
pub const DEVICES_EVENT: &str = "usb-devices";

/// The device set as usbmuxd sees it right now.
async fn list_devices() -> Result<Vec<UsbDeviceEntry>, String> {
    let mut mux = mux().await?;
    let devs = mux.get_devices().await.map_err(es)?;
    Ok(devs
        .into_iter()
        .map(|d| UsbDeviceEntry {
            udid: d.udid,
            connection: format!("{:?}", d.connection_type),
        })
        .collect())
}

#[tauri::command]
pub async fn usb_devices() -> Result<Vec<UsbDeviceEntry>, String> {
    list_devices().await
}

/// Watch usbmuxd and push the device set to the webview only when it
/// changes — the datasource layer owns polling, the frontend only reacts.
/// A failed poll keeps the last set: usbmuxd restarting must not read as
/// "device unplugged".
pub async fn watch_devices(app: tauri::AppHandle) {
    // First tick fires immediately, so the current set is pushed at startup.
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(3));
    let mut last: Option<Vec<UsbDeviceEntry>> = None;
    loop {
        interval.tick().await;
        let devs = match list_devices().await {
            Ok(d) => d,
            Err(e) => {
                eprintln!("lan-drop: device watch error: {e}");
                continue;
            }
        };
        if last.as_deref() != Some(devs.as_slice()) {
            if let Err(e) = app.emit(DEVICES_EVENT, &devs) {
                eprintln!("lan-drop: device event error: {e}");
            }
            last = Some(devs);
        }
    }
}

/// Pair with the device. The iPhone must be unlocked; the user taps "Trust"
/// while this runs (the call blocks on the dialog).
#[tauri::command]
pub async fn usb_pair(app: tauri::AppHandle, udid: String) -> Result<(), String> {
    let mut mux = mux().await?;
    let dev = mux.get_device(&udid).await.map_err(es)?;
    let addr = mux_addr()?;
    let provider = dev.to_provider(addr, LABEL);
    let mut lockdown = LockdownClient::connect(&provider).await.map_err(es)?;

    let buid = mux.get_buid().await.map_err(es)?;
    let record = lockdown
        .pair(host_id(&app)?, buid, Some("lan-drop"))
        .await
        .map_err(es)?;
    let bytes = record.serialize().map_err(es)?;
    mux.save_pair_record(&udid, bytes).await.map_err(es)?;
    Ok(())
}

#[derive(Serialize)]
pub struct UsbDeviceInfo {
    pub name: String,
    pub version: String,
}

#[tauri::command]
pub async fn usb_device_info(udid: String) -> Result<UsbDeviceInfo, String> {
    let (dev, addr) = device(&udid).await?;
    let provider = dev.to_provider(addr, LABEL);
    let mut lockdown = LockdownClient::connect(&provider).await.map_err(es)?;
    let pairing = provider.get_pairing_file().await.map_err(es)?;
    lockdown.start_session(&pairing).await.map_err(es)?;
    let name = lockdown
        .get_value(Some("DeviceName"), None)
        .await
        .ok()
        .and_then(|v| v.as_string().map(str::to_string))
        .unwrap_or_else(|| "iPhone".into());
    let version = lockdown
        .get_value(Some("ProductVersion"), None)
        .await
        .ok()
        .and_then(|v| v.as_string().map(str::to_string))
        .unwrap_or_default();
    Ok(UsbDeviceInfo { name, version })
}

#[derive(Serialize)]
pub struct UsbEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_path: Option<String>,
}

#[tauri::command]
pub async fn usb_list(
    udid: String,
    path: String,
    app: Option<String>,
) -> Result<Vec<UsbEntry>, String> {
    let mut afc = afc_client_for(&udid, app.as_deref()).await?;
    let names = afc.list_dir(&path).await.map_err(es)?;
    let mut out = Vec::new();
    for name in names {
        if name == "." || name == ".." {
            continue;
        }
        let full = format!("{}/{}", path.trim_end_matches('/'), name);
        match afc.get_file_info(&full).await {
            Ok(info) => out.push(UsbEntry {
                is_dir: info.st_ifmt == "S_IFDIR",
                size: info.size as u64,
                name,
                device_path: None,
            }),
            Err(_) => continue,
        }
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

pub async fn afc_client(udid: &str) -> Result<AfcClient, String> {
    let (dev, addr) = device(udid).await?;
    let provider = dev.to_provider(addr, LABEL);
    AfcClient::connect(&provider).await.map_err(es)
}

/// AFC for an app when `app` is a bundle_id, else the media partition.
/// VendDocuments (what iTunes file sharing shows) is the only flavor modern
/// iOS vends to third-party hosts — VendContainer answers
/// InstallationLookupFailed since iOS 8.3. The session still roots at the app
/// container: only the /Documents subtree is readable, so app-scope paths
/// from the UI must be prefixed /Documents.
async fn afc_client_for(udid: &str, app: Option<&str>) -> Result<AfcClient, String> {
    match app {
        None => afc_client(udid).await,
        Some(bundle_id) => {
            let (dev, addr) = device(udid).await?;
            let provider = dev.to_provider(addr, LABEL);
            HouseArrestClient::connect(&provider)
                .await
                .map_err(es)?
                .vend_documents(bundle_id)
                .await
                .map_err(|e| {
                    format!("app documents not accessible (the app must allow file access): {e}")
                })
        }
    }
}

#[derive(Serialize)]
pub struct UsbApp {
    pub bundle_id: String,
    pub name: String,
}

/// User-installed apps — the browser's initial view.
#[tauri::command]
pub async fn usb_apps(udid: String) -> Result<Vec<UsbApp>, String> {
    let (dev, addr) = device(&udid).await?;
    let provider = dev.to_provider(addr, LABEL);
    let mut proxy = InstallationProxyClient::connect(&provider)
        .await
        .map_err(es)?;
    let apps = proxy.get_apps(Some("User"), None).await.map_err(es)?;
    let mut out: Vec<UsbApp> = apps
        .into_iter()
        .map(|(bundle_id, info)| UsbApp {
            name: info
                .as_dictionary()
                .and_then(|d| {
                    d.get("CFBundleDisplayName")
                        .or_else(|| d.get("CFBundleName"))
                })
                .and_then(|v| v.as_string())
                .unwrap_or(&bundle_id)
                .to_string(),
            bundle_id,
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

// Note: serde_json::Value is untyped — these field names are the wire contract parsed by
// src/lib/sse.ts (UploadProgress/UploadDone); `dir` must stay "in"|"out"
// (TransferDirection in src/lib/types.ts).
fn progress_payload(
    path: &str,
    root: &str,
    dir: &str,
    file: &str,
    received: u64,
    total: u64,
) -> serde_json::Value {
    serde_json::json!({ "file": file, "path": path, "root": root, "dir": dir, "received": received, "total": total })
}

fn done_payload(path: &str, root: &str, dir: &str, file: &str, size: u64) -> serde_json::Value {
    serde_json::json!({ "file": file, "path": path, "root": root, "dir": dir, "size": size })
}

/// Stream one device file into `dest`, emitting per-file progress events.
async fn pull_file(
    afc: &mut AfcClient,
    ctx: &CopyCtx<'_>,
    path: &str,
    root: &str,
    name: &str,
    total: u64,
    dest: &std::path::Path,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let mut fd = afc.open(path, AfcFopenMode::RdOnly).await.map_err(es)?;
    let mut out = tokio::fs::File::create(dest).await.map_err(es)?;
    let mut got: u64 = 0;
    let mut last_emit: u64 = 0;
    while got < total {
        if is_cancelled(ctx.token) {
            // Why: drop the local write handle before removing — Windows refuses
            // to delete a file still open for writing, leaving the partial behind
            // (DESIGN.md, Transfers).
            drop(out);
            let _ = tokio::fs::remove_file(dest).await;
            let _ = fd.close().await;
            return Err(CANCELLED.to_string());
        }
        let want = CHUNK.min((total - got) as usize);
        let chunk = fd.read_n(want).await.map_err(es)?;
        if chunk.is_empty() {
            break;
        }
        out.write_all(&chunk).await.map_err(es)?;
        got += chunk.len() as u64;
        if got - last_emit >= server::PROGRESS_CHUNK {
            last_emit = got;
            server::emit(
                ctx.events,
                "upload-progress",
                progress_payload(path, root, "in", name, got, total),
            );
        }
    }
    out.flush().await.map_err(es)?;
    drop(out);
    fd.close().await.map_err(es)?;
    server::emit(
        ctx.events,
        "upload-done",
        done_payload(path, root, "in", name, got),
    );
    Ok(())
}

/// Recursively copy a device directory into local `dest` (created fresh, so
/// raw entry names never collide; sanitized collisions dedupe below).
/// Each file reports its own progress.
async fn pull_dir(
    afc: &mut AfcClient,
    ctx: &CopyCtx<'_>,
    path: &str,
    dest: &std::path::Path,
    root: &str,
) -> Result<(), String> {
    tokio::fs::create_dir_all(dest).await.map_err(es)?;
    for name in afc.list_dir(path).await.map_err(es)? {
        if name == "." || name == ".." {
            continue;
        }
        if is_cancelled(ctx.token) {
            return Err(CANCELLED.to_string());
        }
        let full = format!("{}/{}", path.trim_end_matches('/'), name);
        let info = afc.get_file_info(&full).await.map_err(es)?;
        // Distinct device names can sanitize to the same local name
        // (a:b vs a?b → a_b); unique_path dedupes instead of overwriting.
        let local = server::unique_path(dest, &server::sanitize_filename(&name)).await;
        if info.st_ifmt == "S_IFDIR" {
            // Why boxed: pull_dir recursing by value would need a future of
            // unbounded size; pinning breaks the cycle.
            Box::pin(pull_dir(afc, ctx, &full, &local, root)).await?;
        } else {
            pull_file(afc, ctx, &full, root, &name, info.size as u64, &local).await?;
        }
    }
    Ok(())
}

/// Copy a file — or a whole directory tree — from the device into `dest_dir`.
#[tauri::command]
pub async fn usb_pull(
    events: tauri::State<'_, tokio::sync::broadcast::Sender<server::TransferEvent>>,
    state: tauri::State<'_, std::sync::Arc<server::AppState>>,
    udid: String,
    path: String,
    app: Option<String>,
    dest_dir: String,
    save_as: Option<String>,
) -> Result<String, String> {
    let token = state.register_cancel(&path);
    let result: Result<String, String> = async {
        let name = save_name(&path, save_as);
        let mut afc = afc_client_for(&udid, app.as_deref()).await?;
        let info = afc.get_file_info(&path).await.map_err(es)?;
        let dest_dir = std::path::PathBuf::from(dest_dir);
        let dest = server::unique_path(&dest_dir, &server::sanitize_filename(&name)).await;

        let ctx = CopyCtx {
            events: events.inner(),
            token: &token,
        };
        if info.st_ifmt == "S_IFDIR" {
            pull_dir(&mut afc, &ctx, &path, &dest, &path).await?;
        } else {
            pull_file(&mut afc, &ctx, &path, &path, &name, info.size as u64, &dest).await?;
        }
        Ok(server::display(&dest))
    }
    .await;
    state.unregister_cancel(&path, &token);
    result
}

// Why: library items show a friendly `Artist - Title.ext` name that differs from
// the device file name, so save under that name (sanitized like any other).
fn save_name(path: &str, save_as: Option<String>) -> String {
    match save_as {
        Some(s) => server::sanitize_filename(&s),
        None => path.rsplit('/').next().unwrap_or("file").to_string(),
    }
}

/// Delete a file, or a directory with everything inside it, on the device.
#[tauri::command]
pub async fn usb_delete(udid: String, path: String, app: Option<String>) -> Result<(), String> {
    let mut afc = afc_client_for(&udid, app.as_deref()).await?;
    let info = afc.get_file_info(&path).await.map_err(es)?;
    if info.st_ifmt == "S_IFDIR" {
        afc.remove_all(&path).await.map_err(es)?;
    } else {
        afc.remove(&path).await.map_err(es)?;
    }
    Ok(())
}

/// Stream one local file to the device at `target`, emitting per-file
/// progress events.
async fn push_file(
    afc: &mut AfcClient,
    ctx: &CopyCtx<'_>,
    src: &std::path::Path,
    root_src: &str,
    name: &str,
    target: &str,
    total: u64,
) -> Result<(), String> {
    use tokio::io::AsyncReadExt;

    let mut fd = afc.open(target, AfcFopenMode::WrOnly).await.map_err(es)?;
    let mut file = tokio::fs::File::open(src).await.map_err(es)?;
    let mut buf = vec![0u8; CHUNK];
    let mut sent: u64 = 0;
    let mut last_emit: u64 = 0;
    loop {
        if is_cancelled(ctx.token) {
            let _ = fd.close().await;
            let _ = afc.remove(target).await;
            return Err(CANCELLED.to_string());
        }
        let n = file.read(&mut buf).await.map_err(es)?;
        if n == 0 {
            break;
        }
        fd.write_entire(&buf[..n]).await.map_err(es)?;
        sent += n as u64;
        if sent - last_emit >= server::PROGRESS_CHUNK {
            last_emit = sent;
            server::emit(
                ctx.events,
                "upload-progress",
                progress_payload(&src.to_string_lossy(), root_src, "out", name, sent, total),
            );
        }
    }
    fd.close().await.map_err(es)?;
    server::emit(
        ctx.events,
        "upload-done",
        done_payload(&src.to_string_lossy(), root_src, "out", name, sent),
    );
    Ok(())
}

/// Recursively copy a local directory onto the device under `afc_path`.
/// Each file reports its own progress under "dir/file" relative names.
async fn push_dir(
    afc: &mut AfcClient,
    ctx: &CopyCtx<'_>,
    src: &std::path::Path,
    afc_path: &str,
    rel: &str,
    root_src: &str,
) -> Result<(), String> {
    let _ = afc.mk_dir(afc_path).await; // exists is fine
    let mut rd = tokio::fs::read_dir(src).await.map_err(es)?;
    while let Some(entry) = rd.next_entry().await.map_err(es)? {
        if is_cancelled(ctx.token) {
            return Err(CANCELLED.to_string());
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        // Distinct local names can sanitize to the same device name
        // (a:b vs a?b → a_b); the second copy overwrites the first.
        let child_afc = format!(
            "{}/{}",
            afc_path.trim_end_matches('/'),
            server::sanitize_filename(&name)
        );
        let child_rel = format!("{}/{}", rel, name);
        let child_src = entry.path();
        if entry.file_type().await.map_err(es)?.is_dir() {
            // Why boxed: push_dir recursing by value would need a future of
            // unbounded size; pinning breaks the cycle.
            Box::pin(push_dir(
                afc, ctx, &child_src, &child_afc, &child_rel, root_src,
            ))
            .await?;
        } else {
            let total = entry.metadata().await.map_err(es)?.len();
            push_file(
                afc, ctx, &child_src, root_src, &child_rel, &child_afc, total,
            )
            .await?;
        }
    }
    Ok(())
}

/// Copy a PC file — or a whole directory tree — onto the device under
/// `afc_dir` (a dropped folder arrives here as a directory path, which
/// previously opened as an empty file).
#[tauri::command]
pub async fn usb_push(
    events: tauri::State<'_, tokio::sync::broadcast::Sender<server::TransferEvent>>,
    state: tauri::State<'_, std::sync::Arc<server::AppState>>,
    udid: String,
    src: String,
    afc_dir: String,
    app: Option<String>,
) -> Result<(), String> {
    let token = state.register_cancel(&src);
    let result: Result<(), String> = async {
        let meta = tokio::fs::metadata(&src).await.map_err(es)?;
        let name = server::sanitize_filename(
            std::path::Path::new(&src)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .as_deref()
                .unwrap_or("file"),
        );

        let mut afc = afc_client_for(&udid, app.as_deref()).await?;
        let _ = afc.mk_dir(&afc_dir).await; // exists is fine
        let target = format!("{}/{}", afc_dir.trim_end_matches('/'), name);
        let src_path = std::path::Path::new(&src);
        let ctx = CopyCtx {
            events: events.inner(),
            token: &token,
        };
        if meta.is_dir() {
            push_dir(&mut afc, &ctx, src_path, &target, &name, &src).await?;
        } else {
            push_file(&mut afc, &ctx, src_path, &src, &name, &target, meta.len()).await?;
        }
        Ok(())
    }
    .await;
    state.unregister_cancel(&src, &token);
    result
}

/// Stop the in-flight transfer registered under `key` (a pull path or a push source).
#[tauri::command]
pub fn usb_cancel(key: String, state: tauri::State<'_, std::sync::Arc<server::AppState>>) {
    state.cancel(&key);
}

/// How much of a file's head to read when looking for an EXIF thumbnail.
/// The APP1/Exif segment sits right after the JPEG SOI marker, so 128 KiB
/// is far more than any camera writes before the pixel data starts.
const THUMB_HEAD: usize = 128 * 1024;

/// Embedded EXIF thumbnail of a JPEG on the device, as a base64 data URL.
/// `Ok(None)` = no usable embedded thumbnail (caller shows a type icon).
// ponytail: JPEG EXIF only — HEIC thumbnails need a HEVC decode (Windows
// codec); UI falls back to type icons. Add HEIC if the camera roll is
// high-efficiency-first and icons feel lacking.
#[tauri::command]
pub async fn usb_thumbnail(
    udid: String,
    path: String,
    app: Option<String>,
) -> Result<Option<String>, String> {
    let mut afc = afc_client_for(&udid, app.as_deref()).await?;
    let mut fd = afc.open(&path, AfcFopenMode::RdOnly).await.map_err(es)?;
    let head = fd.read_n(THUMB_HEAD).await.map_err(es)?;
    fd.close().await.map_err(es)?;
    Ok(exif_thumbnail(&head).map(|j| format!("data:image/jpeg;base64,{}", b64_encode(j))))
}

/// Find the IFD1 (thumbnail) JPEG inside a JPEG blob's APP1/Exif segment.
fn exif_thumbnail(jpg: &[u8]) -> Option<&[u8]> {
    if jpg.get(0..2) != Some(&[0xff, 0xd8][..]) {
        return None; // not a JPEG
    }
    let mut i = 2;
    while i + 4 <= jpg.len() {
        if jpg[i] != 0xff {
            return None; // lost segment sync
        }
        let marker = jpg[i + 1];
        if matches!(marker, 0x01 | 0xd8 | 0xd9 | 0xda) {
            return None; // reached padding/SOI/EOI/SOS without an Exif APP1
        }
        let seg = u16::from_be_bytes([jpg[i + 2], jpg[i + 3]]) as usize;
        if seg < 2 || i + 2 + seg > jpg.len() {
            return None; // corrupt length
        }
        if marker == 0xe1 && jpg.get(i + 4..i + 10) == Some(&b"Exif\0\0"[..]) {
            // TIFF header starts 6 bytes into the Exif payload.
            return exif_ifd1_thumb(jpg, i + 10);
        }
        i += 2 + seg;
    }
    None
}

/// IFD1 thumbnail via JPEGInterchangeFormat (0x0201) / length (0x0202).
/// Offsets are relative to the TIFF header at `tiff` within the whole blob —
/// the thumbnail bytes may legally spill past the APP1 segment boundary.
fn exif_ifd1_thumb(buf: &[u8], tiff: usize) -> Option<&[u8]> {
    let le = match buf.get(tiff..tiff + 2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let rd16 = |o: usize| -> Option<u16> {
        let s = buf.get(o..o + 2)?;
        Some(if le {
            u16::from_le_bytes([s[0], s[1]])
        } else {
            u16::from_be_bytes([s[0], s[1]])
        })
    };
    let rd32 = |o: usize| -> Option<u32> {
        let s = buf.get(o..o + 4)?;
        Some(if le {
            u32::from_le_bytes([s[0], s[1], s[2], s[3]])
        } else {
            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        })
    };
    let ifd0 = tiff + rd32(tiff + 4)? as usize;
    let n0 = rd16(ifd0)? as usize;
    let ifd1 = tiff + rd32(ifd0.checked_add(2 + 12 * n0)?)? as usize;
    if ifd1 == tiff {
        return None; // no IFD1
    }
    let n1 = rd16(ifd1)? as usize;
    let (mut off, mut len) = (None, 0usize);
    for k in 0..n1 {
        let e = ifd1.checked_add(2 + 12 * k)?;
        match rd16(e)? {
            0x0201 => off = Some(tiff + rd32(e + 8)? as usize),
            0x0202 => len = rd32(e + 8)? as usize,
            _ => {}
        }
    }
    let off = off?;
    let t = buf.get(off..off.checked_add(len)?)?;
    (t.get(0..2) == Some(&[0xff, 0xd8][..])).then_some(t)
}

/// Standard base64 with padding — encode-only, too small to warrant a crate.
fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let mut b = [0u8; 4];
        b[1..1 + c.len()].copy_from_slice(c);
        let n = u32::from_be_bytes(b);
        out.push(T[n as usize >> 18 & 63] as char);
        out.push(T[n as usize >> 12 & 63] as char);
        out.push(if c.len() > 1 {
            T[n as usize >> 6 & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_name_prefers_save_as_and_sanitizes() {
        assert_eq!(
            save_name(
                "/iTunes_Control/Music/F00/ABCD.m4a",
                Some("Artist - Title.m4a".into())
            ),
            "Artist - Title.m4a"
        );
        assert_eq!(
            save_name("/iTunes_Control/Music/F00/ABCD.m4a", None),
            "ABCD.m4a"
        );
        assert_eq!(
            save_name("/x", Some("bad:name?.m4a".into())),
            server::sanitize_filename("bad:name?.m4a")
        );
        assert_ne!(
            save_name("/x", Some("bad:name?.m4a".into())),
            "bad:name?.m4a"
        );
    }

    /// Minimal JPEG: SOI + APP1(Exif, empty IFD0, IFD1 pointing at a tiny
    /// embedded thumb) + SOS + EOI, in either byte order.
    fn jpg_with_thumb(le: bool) -> Vec<u8> {
        let put16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let put32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let thumb = [0xff, 0xd8, 0x00, 0xff, 0xd9]; // tiny fake JPEG

        let mut tiff = Vec::new();
        tiff.extend_from_slice(if le { b"II" } else { b"MM" });
        tiff.extend_from_slice(&put16(42));
        tiff.extend_from_slice(&put32(8)); // IFD0 at offset 8
        tiff.extend_from_slice(&put16(0)); // IFD0: 0 entries
        let ifd1_off = 14; // 8 (IFD0) + 2 (count) + 0 entries * 12 + 4 (next-IFD field)
        tiff.extend_from_slice(&put32(ifd1_off as u32)); // next IFD = IFD1
        tiff.extend_from_slice(&put16(2)); // IFD1: 2 entries
        let thumb_off = ifd1_off + 2 + 12 * 2 + 4;
        for (tag, val) in [(0x0201u16, thumb_off as u32), (0x0202, thumb.len() as u32)] {
            tiff.extend_from_slice(&put16(tag));
            tiff.extend_from_slice(&put16(4)); // type LONG
            tiff.extend_from_slice(&put32(1)); // count 1
            tiff.extend_from_slice(&put32(val));
        }
        tiff.extend_from_slice(&put32(0)); // no IFD2
        tiff.extend_from_slice(&thumb);

        let mut jpg = vec![0xff, 0xd8];
        jpg.extend_from_slice(&[0xff, 0xe1]);
        jpg.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes()); // JPEG segments are always BE
        jpg.extend_from_slice(b"Exif\0\0");
        jpg.extend_from_slice(&tiff);
        jpg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02, 0x00, 0x00]); // SOS
        jpg.extend_from_slice(&[0xff, 0xd9]); // EOI
        jpg
    }

    #[test]
    fn finds_exif_thumb_both_endians() {
        for le in [true, false] {
            let jpg = jpg_with_thumb(le);
            assert_eq!(
                exif_thumbnail(&jpg),
                Some(&[0xff, 0xd8, 0x00, 0xff, 0xd9][..])
            );
        }
    }

    #[test]
    fn rejects_thumbless_inputs() {
        assert_eq!(exif_thumbnail(b"not a jpeg at all"), None);
        assert_eq!(exif_thumbnail(&[0xff, 0xd8, 0xff, 0xd9]), None);
        assert_eq!(exif_thumbnail(&[]), None);
    }

    #[test]
    fn b64_known_vectors() {
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_encode(b"f"), "Zg==");
        assert_eq!(b64_encode(b"fo"), "Zm8=");
        assert_eq!(b64_encode(b"foo"), "Zm9v");
        assert_eq!(b64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(b64_encode(&[0xfb, 0xff, 0xef]), "+//v");
    }

    #[test]
    fn transfer_payloads_carry_row_identity() {
        assert_eq!(
            progress_payload("/DCIM/a.jpg", "/DCIM", "in", "a.jpg", 10, 20),
            serde_json::json!({"file": "a.jpg", "path": "/DCIM/a.jpg", "root": "/DCIM", "dir": "in", "received": 10, "total": 20})
        );
        assert_eq!(
            done_payload("C:\\x\\a.txt", "C:\\x\\a.txt", "out", "a.txt", 5),
            serde_json::json!({"file": "a.txt", "path": "C:\\x\\a.txt", "root": "C:\\x\\a.txt", "dir": "out", "size": 5})
        );
    }
}
