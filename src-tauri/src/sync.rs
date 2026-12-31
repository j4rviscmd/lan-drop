use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use idevice::services::afc::file::OwnedFileDescriptor;
use idevice::services::afc::opcode::{AfcFopenMode, AfcLockOp};
use idevice::services::afc::AfcClient;
use idevice::services::notification_proxy::NotificationProxyClient;
use idevice::IdeviceService;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::itunes::{content_key, Library, Pid, SyncTarget, Track, TrackKind};
use crate::medialib::{self, MediaItem};
use crate::usb;

const SYNC_WILL_START: &str = "com.apple.itunes-mobdev.syncWillStart";
const SYNC_LOCK_REQUEST: &str = "com.apple.itunes-mobdev.syncLockRequest";
const SYNC_DID_START: &str = "com.apple.itunes-mobdev.syncDidStart";
const SYNC_DID_FINISH: &str = "com.apple.itunes-mobdev.syncDidFinish";
const LOCK_PATH: &str = "/com.apple.itunes.lock_sync";
const APPLE_EPOCH_OFFSET: i64 = 978_307_200;

fn es(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Manifest {
    #[serde(default)]
    pub ios_version: Option<String>,
    #[serde(default)]
    pub last_sync: Option<LastSync>,
    #[serde(default)]
    pub items: BTreeMap<Pid, ManifestItem>,
    #[serde(default)]
    pub playlists: BTreeMap<Pid, ManifestPlaylist>,
    #[serde(default)]
    pub pending_cleanup: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct ManifestPlaylist {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub container_pid: Pid,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Progress {
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub current: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SyncSkip {
    #[serde(default)]
    pub adds: Vec<Pid>,
    #[serde(default)]
    pub updates: Vec<Pid>,
    #[serde(default)]
    pub removes: Vec<Pid>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RunSummary {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub cancelled: bool,
    pub backup_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ManifestItem {
    pub device_path: String,
    pub src: PathBuf,
    pub size: u64,
    pub modified: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub kind: TrackKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LastSync {
    pub time: String,
    pub backup_dir: PathBuf,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Diff {
    pub adds: Vec<DiffItem>,
    pub updates: Vec<DiffItem>,
    pub removes: Vec<DiffItem>,
    pub adopts: usize,
    pub first_sync_for_ios: bool,
    pub free_bytes: Option<u64>,
    pub ios_version: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DiffItem {
    pub pid: Pid,
    pub title: String,
    pub artist: String,
    pub kind: TrackKind,
    pub size: u64,
}

fn major(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

fn diff_item(t: &Track) -> DiffItem {
    DiffItem {
        pid: t.pid,
        title: t.name.clone(),
        artist: t.artist.clone(),
        kind: t.kind,
        size: t.size,
    }
}

pub fn plan(
    lib: &Library,
    target: &SyncTarget,
    device: &[MediaItem],
    manifest: &Manifest,
    ios_version: Option<&str>,
) -> Diff {
    let set = lib.targets(target);
    let target_keys: HashSet<(String, String, u64)> = set
        .tracks
        .iter()
        .map(|t| content_key(&t.name, &t.artist, t.size))
        .collect();
    let mut device_keys: HashSet<(String, String, u64)> = device
        .iter()
        .map(|i| content_key(&i.title, &i.artist, i.size))
        .collect();

    let mut adds = Vec::new();
    let mut updates = Vec::new();
    let mut adopts = 0;
    for t in &set.tracks {
        if let Some(m) = manifest.items.get(&t.pid) {
            if m.size != t.size || m.modified != t.date_modified {
                updates.push(diff_item(t));
            }
        } else if device_keys.remove(&content_key(&t.name, &t.artist, t.size)) {
            adopts += 1;
        } else {
            adds.push(diff_item(t));
        }
    }

    let mut removes = Vec::new();
    let mut seen_remove: HashSet<(String, String, u64)> = HashSet::new();
    for item in device {
        let key = content_key(&item.title, &item.artist, item.size);
        if target_keys.contains(&key) || !seen_remove.insert(key) {
            continue;
        }
        removes.push(DiffItem {
            pid: item.pid,
            title: item.title.clone(),
            artist: item.artist.clone(),
            kind: match item.kind {
                crate::medialib::ItemKind::Song => TrackKind::Song,
                crate::medialib::ItemKind::Video => TrackKind::Video,
                crate::medialib::ItemKind::Other => continue,
            },
            size: item.size,
        });
    }

    // Why: an iOS major upgrade can change MediaLibrary.sqlitedb's layout
    // (DESIGN.md, Known limitations), so the first sync on a new major is
    // flagged for a cautious small-selection trial.
    let first_sync_for_ios = match (ios_version, manifest.ios_version.as_deref()) {
        (Some(cur), Some(prev)) => major(cur) != major(prev),
        _ => true,
    };

    Diff {
        adds,
        updates,
        removes,
        adopts,
        first_sync_for_ios,
        free_bytes: None,
        ios_version: None,
    }
}

pub fn manifest_path(data_dir: &Path, udid: &str) -> PathBuf {
    data_dir.join("sync").join(format!("{udid}.json"))
}

pub fn load_manifest(path: &Path) -> Manifest {
    let parsed = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| match serde_json::from_str(&s) {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("lan-drop: sync manifest unreadable ({e}), starting fresh");
                None
            }
        });
    parsed.unwrap_or_default()
}

pub fn save_manifest(path: &Path, m: &Manifest) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(m).map_err(std::io::Error::other)?,
    )
}

pub struct Session {
    np: NotificationProxyClient,
    lock_fd: OwnedFileDescriptor,
    pub afc: AfcClient,
}

// Why: mirror iTunes' sync handshake — notify the device through
// notification_proxy and hold an exclusive AFC lock on the lock file — so a
// concurrent desktop iTunes sync cannot interleave with our MediaLibrary write.
pub async fn begin_session(udid: &str, timeout: Duration) -> Result<Session, String> {
    let (dev, addr) = usb::device(udid).await?;
    let provider = dev.to_provider(addr, usb::LABEL);
    let mut np = NotificationProxyClient::connect(&provider)
        .await
        .map_err(es)?;
    np.post_notification(SYNC_WILL_START).await.map_err(es)?;

    let lock_afc = AfcClient::connect(&provider).await.map_err(es)?;
    let mut lock_fd = lock_afc
        .open_owned(LOCK_PATH, AfcFopenMode::Rw)
        .await
        .map_err(|e| format!("open lock {LOCK_PATH}: {e}"))?;
    np.post_notification(SYNC_LOCK_REQUEST).await.map_err(es)?;
    match tokio::time::timeout(timeout, lock_fd.lock(AfcLockOp::ExclusiveLock)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(format!("sync lock failed: {e}")),
        Err(_) => {
            return Err(
                "sync lock busy: iTunes may be syncing this iPhone — close iTunes and retry"
                    .to_string(),
            );
        }
    }
    np.post_notification(SYNC_DID_START).await.map_err(es)?;
    let afc = AfcClient::connect(&provider).await.map_err(es)?;
    Ok(Session { np, lock_fd, afc })
}

pub async fn end_session(mut session: Session) -> Result<(), String> {
    let mut out = session
        .np
        .post_notification(SYNC_DID_FINISH)
        .await
        .map_err(es);
    if out.is_ok() {
        out = session.lock_fd.lock(AfcLockOp::Unlock).await.map_err(es);
    }
    let _ = session.lock_fd.close().await;
    out
}

fn unix_stamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

fn apple_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        - APPLE_EPOCH_OFFSET
}

pub async fn backup(afc: &mut AfcClient, backup_root: &Path) -> Result<PathBuf, String> {
    let dest = backup_root.join(unix_stamp());
    std::fs::create_dir_all(&dest).map_err(es)?;
    let db = format!("{}/{}", medialib::DB_DIR, medialib::DB_NAME);
    medialib::pull_file(afc, &db, &dest.join(medialib::DB_NAME))
        .await
        .map_err(|e| format!("backup {db}: {e}"))?;
    let wal = format!("{db}-wal");
    if afc.get_file_info(&wal).await.is_ok() {
        medialib::pull_file(afc, &wal, &dest.join(format!("{}-wal", medialib::DB_NAME)))
            .await
            .map_err(|e| format!("backup {wal}: {e}"))?;
    }
    Ok(dest)
}

pub async fn write_back(afc: &mut AfcClient, db: &Path, wal: Option<&Path>) -> Result<(), String> {
    let db_device = format!("{}/{}", medialib::DB_DIR, medialib::DB_NAME);
    let wal_device = format!("{db_device}-wal");
    let tmp_device = format!("{db_device}.lan-drop");

    let bytes = tokio::fs::read(db).await.map_err(es)?;
    let wal_bytes = match wal {
        Some(p) => tokio::fs::read(p).await.map_err(es)?,
        None => Vec::new(),
    };
    {
        let mut fd = afc
            .open(&wal_device, AfcFopenMode::WrOnly)
            .await
            .map_err(es)?;
        for chunk in wal_bytes.chunks(1024 * 1024) {
            fd.write_entire(chunk).await.map_err(es)?;
        }
        fd.close().await.map_err(es)?;
    }

    {
        let mut fd = afc
            .open(&tmp_device, AfcFopenMode::WrOnly)
            .await
            .map_err(es)?;
        for chunk in bytes.chunks(1024 * 1024) {
            fd.write_entire(chunk).await.map_err(es)?;
        }
        fd.close().await.map_err(es)?;
    }
    afc.rename(&tmp_device, &db_device).await.map_err(es)?;
    Ok(())
}

pub async fn push_wal(afc: &mut AfcClient, wal: &Path) -> Result<(), String> {
    let wal_device = format!("{}/{}-wal", medialib::DB_DIR, medialib::DB_NAME);
    let tmp_device = format!("{wal_device}.lan-drop");
    let bytes = tokio::fs::read(wal).await.map_err(es)?;
    let mut fd = afc
        .open(&tmp_device, AfcFopenMode::WrOnly)
        .await
        .map_err(es)?;
    for chunk in bytes.chunks(1024 * 1024) {
        fd.write_entire(chunk).await.map_err(es)?;
    }
    fd.close().await.map_err(es)?;
    afc.rename(&tmp_device, &wal_device).await.map_err(es)?;
    // Note: the device's -shm must be dropped so it rebuilds it from our WAL
    // instead of trusting stale shared-memory state.
    let shm_device = format!("{}/{}-shm", medialib::DB_DIR, medialib::DB_NAME);
    let _ = afc.remove(shm_device).await;
    Ok(())
}

pub fn normalize_wal(dir: &Path) -> Result<(), String> {
    let conn = medialib::open(dir)?;
    let (busy, _, _): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(es)?;
    if busy != 0 {
        return Err("media library database is busy; not checkpointed".to_string());
    }
    Ok(())
}

fn next_id(conn: &Connection, table: &str, id_col: &str) -> Result<i64, String> {
    let sql = format!(
        "SELECT COALESCE(MAX({}), 0) + 1 FROM {}",
        medialib::quote_ident(id_col),
        medialib::quote_ident(table)
    );
    conn.query_row(&sql, [], |r| r.get(0)).map_err(es)
}

// Why: clone the whole template row so columns this app does not know about
// keep device-valid values (the schema varies by iOS version, DESIGN.md);
// only the listed columns are overridden.
fn clone_with_overrides(
    conn: &Connection,
    table: &str,
    where_col: &str,
    where_val: i64,
    overrides: &[(String, Value)],
) -> Result<usize, String> {
    conn.execute_batch("DROP TABLE IF EXISTS temp.__lan_clone")
        .map_err(es)?;
    conn.execute(
        &format!(
            "CREATE TEMP TABLE __lan_clone AS SELECT * FROM {} WHERE {} = ?1",
            medialib::quote_ident(table),
            medialib::quote_ident(where_col)
        ),
        params![where_val],
    )
    .map_err(es)?;
    let n: i64 = conn
        .query_row("SELECT count(*) FROM temp.__lan_clone", [], |r| r.get(0))
        .map_err(es)?;
    if n == 0 {
        let _ = conn.execute_batch("DROP TABLE IF EXISTS temp.__lan_clone");
        return Ok(0);
    }
    let mut sets = Vec::new();
    let mut vals = Vec::new();
    for (col, v) in overrides {
        sets.push(format!("{} = ?", medialib::quote_ident(col)));
        vals.push(v.clone());
    }
    let sql = format!("UPDATE temp.__lan_clone SET {}", sets.join(", "));
    conn.execute(&sql, params_from_iter(vals.iter()))
        .map_err(es)?;
    conn.execute(
        &format!(
            "INSERT INTO {} SELECT * FROM temp.__lan_clone",
            medialib::quote_ident(table)
        ),
        [],
    )
    .map_err(es)?;
    let _ = conn.execute_batch("DROP TABLE IF EXISTS temp.__lan_clone");
    Ok(n as usize)
}

fn lookup_or_clone_named(
    conn: &Connection,
    table: &str,
    id_col: &str,
    name_col: &str,
    name: &str,
    template_id: Option<i64>,
) -> Result<Option<i64>, String> {
    if name.is_empty() || medialib::table_columns(conn, table).is_empty() {
        return Ok(None);
    }
    let existing: Option<i64> = conn
        .query_row(
            &format!(
                "SELECT {} FROM {} WHERE {} = ?1 LIMIT 1",
                medialib::quote_ident(id_col),
                medialib::quote_ident(table),
                medialib::quote_ident(name_col)
            ),
            params![name],
            |r| r.get(0),
        )
        .optional()
        .map_err(es)?;
    if existing.is_some() {
        return Ok(existing);
    }
    let Some(template_id) = template_id else {
        return Ok(None);
    };
    let new_id = next_id(conn, table, id_col)?;
    let n = clone_with_overrides(
        conn,
        table,
        id_col,
        template_id,
        &[
            (id_col.to_string(), Value::Integer(new_id)),
            (name_col.to_string(), Value::Text(name.to_string())),
        ],
    )?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(new_id))
}

fn template_value(
    conn: &Connection,
    item_cols: &HashSet<String>,
    template_item_id: i64,
    col: &str,
) -> Option<i64> {
    if !item_cols.contains(col) {
        return None;
    }
    conn.query_row(
        &format!(
            "SELECT {} FROM item WHERE item_pid = ?1",
            medialib::quote_ident(col)
        ),
        params![template_item_id],
        |r| r.get::<_, Option<i64>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
}

fn push_override(
    overrides: &mut Vec<(String, Value)>,
    cols: &HashSet<String>,
    col: &str,
    v: Value,
) {
    if cols.contains(col) {
        overrides.push((col.to_string(), v));
    }
}

pub fn clone_item_row(
    conn: &Connection,
    template_item_id: i64,
    track: &Track,
    file_name: &str,
    base_location_id: i64,
) -> Result<i64, String> {
    let item_cols = medialib::table_columns(conn, "item");
    let extra_cols = medialib::table_columns(conn, "item_extra");
    let playback_cols = medialib::table_columns(conn, "item_playback");
    let now = apple_now();
    let new_pid = next_id(conn, "item", "item_pid")?;
    let tx = conn.unchecked_transaction().map_err(es)?;

    let artist_pid = lookup_or_clone_named(
        conn,
        "item_artist",
        "item_artist_pid",
        "item_artist",
        &track.artist,
        template_value(conn, &item_cols, template_item_id, "item_artist_pid"),
    )?;
    let album_pid = lookup_or_clone_named(
        conn,
        "album",
        "album_pid",
        "album",
        &track.album,
        template_value(conn, &item_cols, template_item_id, "album_pid"),
    )?;
    let album_artist_pid = lookup_or_clone_named(
        conn,
        "album_artist",
        "album_artist_pid",
        "album_artist",
        &track.album_artist,
        template_value(conn, &item_cols, template_item_id, "album_artist_pid"),
    )?;
    let genre_pid = lookup_or_clone_named(
        conn,
        "genre",
        "genre_id",
        "genre",
        &track.genre,
        template_value(conn, &item_cols, template_item_id, "genre_id"),
    )?;

    let mut ov: Vec<(String, Value)> = vec![("item_pid".to_string(), Value::Integer(new_pid))];
    push_override(
        &mut ov,
        &item_cols,
        "item_artist_pid",
        Value::Integer(artist_pid.unwrap_or(0)),
    );
    push_override(
        &mut ov,
        &item_cols,
        "album_pid",
        Value::Integer(album_pid.unwrap_or(0)),
    );
    push_override(
        &mut ov,
        &item_cols,
        "album_artist_pid",
        Value::Integer(album_artist_pid.unwrap_or(0)),
    );
    push_override(
        &mut ov,
        &item_cols,
        "genre_id",
        Value::Integer(genre_pid.unwrap_or(0)),
    );
    push_override(
        &mut ov,
        &item_cols,
        "disc_number",
        Value::Integer(track.disc_number.unwrap_or(0) as i64),
    );
    push_override(
        &mut ov,
        &item_cols,
        "track_number",
        Value::Integer(track.track_number.unwrap_or(0) as i64),
    );
    push_override(&mut ov, &item_cols, "date_added", Value::Integer(now));
    push_override(
        &mut ov,
        &item_cols,
        "base_location_id",
        Value::Integer(base_location_id),
    );
    clone_with_overrides(conn, "item", "item_pid", template_item_id, &ov)?;

    if !extra_cols.is_empty() {
        let mut eov: Vec<(String, Value)> = vec![("item_pid".to_string(), Value::Integer(new_pid))];
        push_override(
            &mut eov,
            &extra_cols,
            "title",
            Value::Text(track.name.clone()),
        );
        push_override(
            &mut eov,
            &extra_cols,
            "sort_title",
            Value::Text(track.name.clone()),
        );
        push_override(
            &mut eov,
            &extra_cols,
            "total_time_ms",
            Value::Real(track.total_time_ms as f64),
        );
        push_override(
            &mut eov,
            &extra_cols,
            "location",
            Value::Text(file_name.to_string()),
        );
        push_override(
            &mut eov,
            &extra_cols,
            "file_size",
            Value::Integer(track.size as i64),
        );
        push_override(
            &mut eov,
            &extra_cols,
            "media_kind",
            Value::Integer(track.media_kind),
        );
        push_override(&mut eov, &extra_cols, "date_modified", Value::Integer(now));
        push_override(&mut eov, &extra_cols, "integrity", Value::Null);
        push_override(&mut eov, &extra_cols, "track_count", Value::Integer(0));
        push_override(&mut eov, &extra_cols, "disc_count", Value::Integer(0));
        push_override(
            &mut eov,
            &extra_cols,
            "year",
            Value::Integer(track.year.unwrap_or(0) as i64),
        );
        clone_with_overrides(conn, "item_extra", "item_pid", template_item_id, &eov)?;
    }

    if !playback_cols.is_empty() {
        let mut pov: Vec<(String, Value)> = vec![("item_pid".to_string(), Value::Integer(new_pid))];
        push_override(
            &mut pov,
            &playback_cols,
            "bit_rate",
            Value::Integer(track.bit_rate as i64),
        );
        push_override(
            &mut pov,
            &playback_cols,
            "sample_rate",
            Value::Real(track.sample_rate as f64),
        );
        push_override(
            &mut pov,
            &playback_cols,
            "has_video",
            Value::Integer(i64::from(track.kind == TrackKind::Video)),
        );
        let duration = if track.sample_rate == 0 {
            track.total_time_ms as i64
        } else {
            (track.total_time_ms as f64 * track.sample_rate as f64 / 1000.0).round() as i64
        };
        push_override(
            &mut pov,
            &playback_cols,
            "duration",
            Value::Integer(duration),
        );
        clone_with_overrides(conn, "item_playback", "item_pid", template_item_id, &pov)?;
    }

    if !medialib::table_columns(conn, "item_video").is_empty() {
        clone_with_overrides(
            conn,
            "item_video",
            "item_pid",
            template_item_id,
            &[("item_pid".to_string(), Value::Integer(new_pid))],
        )?;
    }
    let stats_cols = medialib::table_columns(conn, "item_stats");
    if !stats_cols.is_empty() {
        let mut st: Vec<(String, Value)> = vec![("item_pid".to_string(), Value::Integer(new_pid))];
        for col in [
            "user_rating",
            "needs_restore",
            "play_count_user",
            "play_count_recent",
            "has_been_played",
            "date_played",
            "date_skipped",
            "date_accessed",
            "is_alarm",
            "skip_count_user",
            "skip_count_recent",
            "remember_bookmark",
            "bookmark_time_ms",
            "hidden",
            "chosen_by_auto_fill",
            "liked_state",
            "liked_state_changed",
            "liked_state_changed_date",
            "user_rating_is_derived",
        ] {
            push_override(&mut st, &stats_cols, col, Value::Integer(0));
        }
        push_override(&mut st, &stats_cols, "download_identifier", Value::Null);
        clone_with_overrides(conn, "item_stats", "item_pid", template_item_id, &st)?;
    }
    let store_cols = medialib::table_columns(conn, "item_store");
    if !store_cols.is_empty() {
        let mut sov: Vec<(String, Value)> = vec![("item_pid".to_string(), Value::Integer(new_pid))];
        push_override(&mut sov, &store_cols, "store_item_id", Value::Integer(0));
        push_override(
            &mut sov,
            &store_cols,
            "purchase_history_id",
            Value::Integer(0),
        );
        push_override(&mut sov, &store_cols, "store_kind", Value::Integer(0));
        push_override(&mut sov, &store_cols, "sync_id", Value::Integer(new_pid));
        clone_with_overrides(conn, "item_store", "item_pid", template_item_id, &sov)?;
    }
    if !medialib::table_columns(conn, "item_search").is_empty() {
        clone_with_overrides(
            conn,
            "item_search",
            "item_pid",
            template_item_id,
            &[("item_pid".to_string(), Value::Integer(new_pid))],
        )?;
    }
    for table in ["lyrics", "chapter"] {
        if !medialib::table_columns(conn, table).is_empty() {
            conn.execute(
                &format!(
                    "INSERT INTO {} (item_pid) VALUES (?1)",
                    medialib::quote_ident(table)
                ),
                params![new_pid],
            )
            .map_err(es)?;
        }
    }
    let state_cols = medialib::table_columns(conn, "item_state");
    if !state_cols.is_empty() {
        let mut set = Vec::new();
        if state_cols.contains("sync_id") {
            set.push(format!("{} = {new_pid}", medialib::quote_ident("sync_id")));
        }
        if state_cols.contains("contained_persistent_id") {
            set.push(format!(
                "{} = NULL",
                medialib::quote_ident("contained_persistent_id")
            ));
        }
        if state_cols.contains("lyrics_adam_id") {
            set.push(format!(
                "{} = NULL",
                medialib::quote_ident("lyrics_adam_id")
            ));
        }
        if state_cols.contains("is_valid_content_type") {
            set.push(format!(
                "{} = 1",
                medialib::quote_ident("is_valid_content_type")
            ));
        }
        if !set.is_empty() {
            conn.execute(
                &format!(
                    "UPDATE item_state SET {} WHERE item_pid = ?1",
                    set.join(", ")
                ),
                params![new_pid],
            )
            .map_err(es)?;
        }
    }
    tx.commit().map_err(es)?;
    Ok(new_pid)
}

// Why: probe for every table carrying item_pid instead of a fixed list, so rows
// are removed wherever the iOS schema stores them without knowing all tables.
pub fn delete_item_rows(conn: &Connection, pid: Pid) -> Result<(), String> {
    let tables = tables_with_item_pid(conn)?;
    let tx = conn.unchecked_transaction().map_err(es)?;
    for table in tables {
        conn.execute(
            &format!(
                "DELETE FROM {} WHERE item_pid = ?1",
                medialib::quote_ident(&table)
            ),
            params![pid.0 as i64],
        )
        .map_err(es)?;
    }
    tx.commit().map_err(es)?;
    Ok(())
}

fn tables_with_item_pid(conn: &Connection) -> Result<Vec<String>, String> {
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .map_err(es)?
        .query_map([], |r| r.get(0))
        .map_err(es)?
        .filter_map(|r| r.ok())
        .collect();
    Ok(names
        .into_iter()
        .filter(|n| medialib::table_columns(conn, n).contains("item_pid"))
        .collect())
}

fn has_columns(conn: &Connection, table: &str, cols: &[&str]) -> bool {
    let have = medialib::table_columns(conn, table);
    cols.iter().all(|c| have.contains(*c))
}

pub fn create_playlist(conn: &Connection, name: &str) -> Result<Pid, String> {
    for col in ["container_pid", "name"] {
        if !medialib::table_columns(conn, "container").contains(col) {
            return Err(format!("unsupported media library schema: container.{col}"));
        }
    }
    let pid = next_id(conn, "container", "container_pid")?;
    let mut cols: Vec<&str> = vec!["container_pid", "name"];
    let mut vals: Vec<Value> = vec![Value::Integer(pid), Value::Text(name.to_string())];
    let all = medialib::table_columns(conn, "container");
    let now = apple_now();
    let name_order: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(name_order), 0) + 1 FROM container",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    for (col, v) in [
        ("distinguished_kind", Value::Integer(0)),
        ("name_order", Value::Integer(name_order)),
        ("date_created", Value::Integer(now)),
        ("date_modified", Value::Integer(now)),
        ("is_owner", Value::Integer(1)),
        ("is_editable", Value::Integer(1)),
        ("parent_pid", Value::Integer(0)),
        ("contained_media_type", Value::Integer(8)),
        ("is_hidden", Value::Integer(0)),
        ("is_ignorable_itunes_playlist", Value::Integer(0)),
        ("smart_is_folder", Value::Integer(0)),
        ("smart_is_dynamic", Value::Integer(0)),
        ("smart_is_genius", Value::Integer(0)),
        ("container_type", Value::Integer(0)),
        ("is_container_type_active_target", Value::Integer(0)),
    ] {
        if all.contains(col) {
            cols.push(col);
            vals.push(v);
        }
    }
    let placeholders: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
    conn.execute(
        &format!(
            "INSERT INTO container ({}) VALUES ({})",
            cols.iter()
                .map(|c| medialib::quote_ident(c))
                .collect::<Vec<_>>()
                .join(", "),
            placeholders.join(", ")
        ),
        params_from_iter(vals.iter()),
    )
    .map_err(es)?;
    Ok(Pid(pid as u64))
}

pub fn set_playlist_items(
    conn: &Connection,
    container_pid: Pid,
    item_pids: &[Pid],
) -> Result<(), String> {
    if !has_columns(
        conn,
        "container_item",
        &["container_item_pid", "container_pid", "item_pid"],
    ) {
        return Err("unsupported media library schema: container_item".to_string());
    }
    let all = medialib::table_columns(conn, "container_item");
    let tx = conn.unchecked_transaction().map_err(es)?;
    conn.execute(
        "DELETE FROM container_item WHERE container_pid = ?1",
        params![container_pid.0 as i64],
    )
    .map_err(es)?;
    let base: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(container_item_pid), 0) + 1 FROM container_item",
            [],
            |r| r.get(0),
        )
        .map_err(es)?;
    for (i, item_pid) in item_pids.iter().enumerate() {
        let mut cols: Vec<&str> = vec!["container_item_pid", "container_pid", "item_pid"];
        let mut vals: Vec<Value> = vec![
            Value::Integer(base + i as i64),
            Value::Integer(container_pid.0 as i64),
            Value::Integer(item_pid.0 as i64),
        ];
        for (col, v) in [
            ("position", Value::Integer(i as i64)),
            ("uuid", Value::Text(String::new())),
            ("position_uuid", Value::Text(String::new())),
            ("occurrence_id", Value::Text(String::new())),
        ] {
            if all.contains(col) {
                cols.push(col);
                vals.push(v);
            }
        }
        let placeholders: Vec<String> = (1..=cols.len()).map(|n| format!("?{n}")).collect();
        conn.execute(
            &format!(
                "INSERT INTO container_item ({}) VALUES ({})",
                cols.iter()
                    .map(|c| medialib::quote_ident(c))
                    .collect::<Vec<_>>()
                    .join(", "),
                placeholders.join(", ")
            ),
            params_from_iter(vals.iter()),
        )
        .map_err(es)?;
    }
    tx.commit().map_err(es)?;
    Ok(())
}

pub fn delete_playlist(conn: &Connection, container_pid: Pid) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(es)?;
    conn.execute(
        "DELETE FROM container_item WHERE container_pid = ?1",
        params![container_pid.0 as i64],
    )
    .map_err(es)?;
    conn.execute(
        "DELETE FROM container WHERE container_pid = ?1",
        params![container_pid.0 as i64],
    )
    .map_err(es)?;
    tx.commit().map_err(es)?;
    Ok(())
}

struct Template {
    item_pid: i64,
    base_location_id: i64,
    folder: String,
}

fn template_for(conn: &Connection, kind: TrackKind, ext: &str) -> Result<Template, String> {
    let mut stmt = conn
        .prepare(
            "SELECT i.item_pid, i.base_location_id, e.media_kind, COALESCE(b.path, ''), lower(COALESCE(e.location, '')) \
             FROM item i JOIN item_extra e ON e.item_pid = i.item_pid \
             LEFT JOIN base_location b ON b.base_location_id = i.base_location_id \
             ORDER BY i.item_pid",
        )
        .map_err(es)?;
    let rows: Vec<(i64, i64, i64, String, String)> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(es)?
        .filter_map(|r| r.ok())
        .collect();
    let want = match kind {
        TrackKind::Song => medialib::ItemKind::Song,
        TrackKind::Video => medialib::ItemKind::Video,
    };
    let suffix = format!(".{}", ext.to_ascii_lowercase());
    let playable = |mk: i64| medialib::media_kind(mk) != medialib::ItemKind::Other;
    let pick = |same_kind: bool, same_ext: bool| -> Option<&(i64, i64, i64, String, String)> {
        rows.iter().find(|(_, _, mk, p, loc)| {
            playable(*mk)
                && (!same_kind || medialib::media_kind(*mk) == want)
                && (!same_ext || loc.ends_with(&suffix))
                && p.starts_with("iTunes_Control/Music/")
        })
    };
    // Why: prefer a template of the same kind and extension (falling back to
    // looser matches) so the cloned row carries the closest format metadata.
    let row = pick(true, true)
        .or_else(|| pick(true, false))
        .or_else(|| pick(false, true))
        .or_else(|| pick(false, false))
        .ok_or_else(|| "no song or video to use as a template".to_string())?;
    Ok(Template {
        item_pid: row.0,
        base_location_id: row.1,
        folder: row.3.clone(),
    })
}

fn code4(mut v: u64) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut out = [b'A'; 4];
    for slot in &mut out {
        *slot = ALPHABET[(v % 36) as usize];
        v /= 36;
    }
    String::from_utf8(out.to_vec()).unwrap_or_else(|_| "AAAA".to_string())
}

// Why: Apple names music files as 4-char [A-Z0-9] codes inside base_location
// folders; derive the code from our PID and probe AFC for a free slot so
// existing device files are never overwritten.
async fn device_target(
    afc: &mut AfcClient,
    folder: &str,
    pid: Pid,
    ext: &str,
) -> Result<(String, String), String> {
    let folder = folder.trim_matches('/');
    let dir = format!("/{folder}");
    for bump in 0u64..100 {
        let code = code4(pid.0.wrapping_add(bump.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        let file_name = format!("{code}.{ext}");
        let candidate = format!("{dir}/{file_name}");
        if afc.get_file_info(&candidate).await.is_err() {
            return Ok((candidate, file_name));
        }
    }
    Err("no free file name on the device".to_string())
}

pub async fn push_file(afc: &mut AfcClient, src: &Path, target: &str) -> Result<(), String> {
    use tokio::io::AsyncReadExt;

    let mut fd = afc.open(target, AfcFopenMode::WrOnly).await.map_err(es)?;
    let mut file = tokio::fs::File::open(src).await.map_err(es)?;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf).await.map_err(es)?;
        if n == 0 {
            break;
        }
        fd.write_entire(&buf[..n]).await.map_err(es)?;
    }
    fd.close().await.map_err(es)?;
    Ok(())
}

fn track_ext(track: &Track) -> String {
    track
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

// Why: match by normalized (title, artist, size) so songs already on the iPhone
// are adopted instead of added again when the manifest does not know them.
fn adopted_items<'a>(
    tracks: &[Track],
    device: &'a [MediaItem],
    manifest: &Manifest,
) -> HashMap<Pid, &'a MediaItem> {
    let mut pool: HashMap<(String, String, u64), Vec<&MediaItem>> = HashMap::new();
    for d in device {
        pool.entry(content_key(&d.title, &d.artist, d.size))
            .or_default()
            .push(d);
    }
    let mut out = HashMap::new();
    for t in tracks {
        if manifest.items.contains_key(&t.pid) {
            continue;
        }
        if let Some(list) = pool.get_mut(&content_key(&t.name, &t.artist, t.size)) {
            if let Some(item) = list.pop() {
                out.insert(t.pid, item);
            }
        }
    }
    out
}

fn progress(
    cb: &(dyn Fn(Progress) + Send + Sync),
    phase: &str,
    done: usize,
    total: usize,
    current: &str,
) {
    cb(Progress {
        phase: phase.to_string(),
        done,
        total,
        current: current.to_string(),
    });
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    udid: &str,
    lib: &Library,
    target: &SyncTarget,
    skip: &SyncSkip,
    ios_version: Option<&str>,
    free_bytes: Option<u64>,
    work_dir: &Path,
    backup_root: &Path,
    manifest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<RunSummary, String> {
    let mut session = begin_session(udid, Duration::from_secs(30)).await?;
    let result = run_locked(
        &mut session.afc,
        lib,
        target,
        skip,
        ios_version,
        free_bytes,
        work_dir,
        backup_root,
        manifest_path,
        cancel,
        on_progress,
    )
    .await;
    let ended = end_session(session).await;
    let summary = result?;
    ended?;
    Ok(summary)
}

#[allow(clippy::too_many_arguments)]
async fn run_locked(
    afc: &mut AfcClient,
    lib: &Library,
    target: &SyncTarget,
    skip: &SyncSkip,
    ios_version: Option<&str>,
    free_bytes: Option<u64>,
    work_dir: &Path,
    backup_root: &Path,
    manifest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<RunSummary, String> {
    let set = lib.targets(target);
    let mut manifest = load_manifest(manifest_path);
    let backup_dir = backup(afc, backup_root).await?;
    let before_text = std::fs::read_to_string(manifest_path)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "{}".to_string());
    std::fs::write(backup_dir.join("manifest-before.json"), before_text).map_err(es)?;
    progress(on_progress, "backup", 1, 1, "");

    std::fs::create_dir_all(work_dir).map_err(es)?;
    let _ = std::fs::remove_file(work_dir.join("stamp.json"));
    medialib::fetch(afc, work_dir).await?;
    let db_path = work_dir.join(medialib::DB_NAME);
    let wal_path = work_dir.join(format!("{}-wal", medialib::DB_NAME));
    let db_before = std::fs::read(&db_path).map_err(es)?;
    let wal_before = std::fs::read(&wal_path).unwrap_or_default();

    let conn = medialib::open(work_dir)?;
    // Why: keep every edit in the WAL so only the WAL delta is uploaded to the
    // device; the main db file must stay byte-identical (checked before write).
    conn.execute_batch("PRAGMA wal_autocheckpoint = 0;")
        .map_err(es)?;
    let device_lib = medialib::list(&conn)?;
    let diff = plan(lib, target, &device_lib.items, &manifest, ios_version);
    let tracks_by_pid: HashMap<Pid, &Track> = set.tracks.iter().map(|t| (t.pid, t)).collect();
    let device_by_pid: HashMap<Pid, &MediaItem> =
        device_lib.items.iter().map(|d| (d.pid, d)).collect();
    let device_by_path: HashMap<String, Pid> = device_lib
        .items
        .iter()
        .map(|d| (d.path.clone(), d.pid))
        .collect();
    let adopted = adopted_items(&set.tracks, &device_lib.items, &manifest);

    let skip_adds: HashSet<Pid> = skip.adds.iter().copied().collect();
    let skip_updates: HashSet<Pid> = skip.updates.iter().copied().collect();
    let skip_removes: HashSet<Pid> = skip.removes.iter().copied().collect();
    let adds: Vec<&DiffItem> = diff
        .adds
        .iter()
        .filter(|d| !skip_adds.contains(&d.pid))
        .collect();
    let updates: Vec<&DiffItem> = diff
        .updates
        .iter()
        .filter(|d| !skip_updates.contains(&d.pid))
        .collect();
    let removes: Vec<&DiffItem> = diff
        .removes
        .iter()
        .filter(|d| !skip_removes.contains(&d.pid))
        .collect();
    let copy_total = adds.len() + updates.len();
    let copy_bytes: u64 = adds.iter().chain(updates.iter()).map(|d| d.size).sum();
    if let Some(free) = free_bytes {
        if copy_bytes > free {
            return Err(format!(
                "not enough free space on the device: need {copy_bytes} bytes, have {free}"
            ));
        }
    }

    let mut pushed_paths: Vec<String> = Vec::new();
    let mut new_device_paths: HashMap<Pid, String> = HashMap::new();
    let mut new_device_pids: HashMap<Pid, Pid> = HashMap::new();
    let mut cleanup_next: Vec<String> = Vec::new();
    let mut copy_done = 0usize;

    for d in &adds {
        if cancel.load(Ordering::SeqCst) {
            return cancel_copy(afc, &pushed_paths, backup_dir).await;
        }
        let track = tracks_by_pid[&d.pid];
        let ext = track_ext(track);
        let tpl = template_for(&conn, track.kind, &ext)?;
        let (device_path, file_name) = device_target(afc, &tpl.folder, track.pid, &ext).await?;
        let new_id = clone_item_row(&conn, tpl.item_pid, track, &file_name, tpl.base_location_id)?;
        if let Err(e) = push_file(afc, &track.path, &device_path).await {
            let _ = afc.remove(device_path.clone()).await;
            return Err(e);
        }
        pushed_paths.push(device_path.clone());
        new_device_paths.insert(track.pid, device_path);
        new_device_pids.insert(track.pid, Pid(new_id as u64));
        copy_done += 1;
        progress(on_progress, "copy", copy_done, copy_total, &track.name);
    }
    for d in &updates {
        if cancel.load(Ordering::SeqCst) {
            return cancel_copy(afc, &pushed_paths, backup_dir).await;
        }
        let track = tracks_by_pid[&d.pid];
        let old_path = manifest
            .items
            .get(&track.pid)
            .map(|m| m.device_path.clone())
            .unwrap_or_default();
        if let Some(old_pid) = device_by_path.get(&old_path) {
            delete_item_rows(&conn, *old_pid)?;
        }
        let ext = track_ext(track);
        let tpl = template_for(&conn, track.kind, &ext)?;
        let (device_path, file_name) = device_target(afc, &tpl.folder, track.pid, &ext).await?;
        let new_id = clone_item_row(&conn, tpl.item_pid, track, &file_name, tpl.base_location_id)?;
        if let Err(e) = push_file(afc, &track.path, &device_path).await {
            let _ = afc.remove(device_path.clone()).await;
            return Err(e);
        }
        pushed_paths.push(device_path.clone());
        if !old_path.is_empty() {
            cleanup_next.push(old_path);
        }
        new_device_paths.insert(track.pid, device_path);
        new_device_pids.insert(track.pid, Pid(new_id as u64));
        copy_done += 1;
        progress(on_progress, "copy", copy_done, copy_total, &track.name);
    }

    for d in &removes {
        delete_item_rows(&conn, d.pid)?;
        if let Some(item) = device_by_pid.get(&d.pid) {
            cleanup_next.push(item.path.clone());
        }
    }

    let mut track_to_device: HashMap<u64, Pid> = HashMap::new();
    for t in &set.tracks {
        if let Some(p) = new_device_pids.get(&t.pid) {
            track_to_device.insert(t.track_id, *p);
        } else if let Some(item) = adopted.get(&t.pid) {
            track_to_device.insert(t.track_id, item.pid);
        } else if let Some(m) = manifest.items.get(&t.pid) {
            if let Some(p) = device_by_path.get(&m.device_path) {
                track_to_device.insert(t.track_id, *p);
            }
        }
    }
    let prev_playlists = manifest.playlists.clone();
    let mut new_playlists: BTreeMap<Pid, ManifestPlaylist> = BTreeMap::new();
    for pl in &set.playlists {
        let item_pids: Vec<Pid> = pl
            .track_ids
            .iter()
            .filter_map(|tid| track_to_device.get(tid).copied())
            .collect();
        let container = match prev_playlists.get(&pl.pid) {
            Some(p) => {
                conn.execute(
                    "UPDATE container SET name = ?1, date_modified = ?2 WHERE container_pid = ?3",
                    params![pl.name, apple_now(), p.container_pid.0 as i64],
                )
                .map_err(es)?;
                p.container_pid
            }
            None => create_playlist(&conn, &pl.name)?,
        };
        set_playlist_items(&conn, container, &item_pids)?;
        new_playlists.insert(
            pl.pid,
            ManifestPlaylist {
                name: pl.name.clone(),
                container_pid: container,
            },
        );
    }
    for (pid, p) in &prev_playlists {
        if !new_playlists.contains_key(pid) {
            delete_playlist(&conn, p.container_pid)?;
        }
    }

    let db_changed = !adds.is_empty()
        || !updates.is_empty()
        || !removes.is_empty()
        || !new_playlists.is_empty()
        || !prev_playlists.is_empty();
    if db_changed {
        let db_after = std::fs::read(&db_path).map_err(es)?;
        let wal_after = std::fs::read(&wal_path).map_err(es)?;
        if db_after != db_before {
            return Err(
                "local database file changed; aborting before writing the device".to_string(),
            );
        }
        if wal_after == wal_before || wal_after.is_empty() {
            return Err("database was not modified in the WAL; aborting writing".to_string());
        }
        let upload = work_dir.join("upload.wal");
        std::fs::write(&upload, &wal_after).map_err(es)?;
        drop(conn);
        progress(on_progress, "write", 0, 1, "");
        push_wal(afc, &upload).await?;
        progress(on_progress, "write", 1, 1, "");
    } else {
        drop(conn);
    }

    // Why: old device files are deleted only after the WAL write succeeded and
    // are persisted in pending_cleanup, so a failed or cancelled write never
    // leaves DB rows pointing at missing files and cleanup resumes next run.
    let pending = manifest.pending_cleanup.clone();
    let cleanup_total = pending.len();
    let mut remaining_pending: Vec<String> = Vec::new();
    let mut cleanup_done = 0usize;
    let mut it = pending.into_iter();
    while let Some(path) = it.next() {
        if cancel.load(Ordering::SeqCst) {
            remaining_pending.push(path);
            remaining_pending.extend(it);
            break;
        }
        let _ = afc.remove(path.clone()).await;
        cleanup_done += 1;
        progress(on_progress, "cleanup", cleanup_done, cleanup_total, &path);
    }
    remaining_pending.extend(cleanup_next);

    let mut new_items: BTreeMap<Pid, ManifestItem> = BTreeMap::new();
    for t in &set.tracks {
        if let Some(path) = new_device_paths.get(&t.pid) {
            new_items.insert(
                t.pid,
                ManifestItem {
                    device_path: path.clone(),
                    src: t.path.clone(),
                    size: t.size,
                    modified: t.date_modified.clone(),
                    title: t.name.clone(),
                    artist: t.artist.clone(),
                    kind: t.kind,
                },
            );
        } else if let Some(item) = adopted.get(&t.pid) {
            new_items.insert(
                t.pid,
                ManifestItem {
                    device_path: item.path.clone(),
                    src: t.path.clone(),
                    size: t.size,
                    modified: t.date_modified.clone(),
                    title: t.name.clone(),
                    artist: t.artist.clone(),
                    kind: t.kind,
                },
            );
        } else if let Some(m) = manifest.items.get(&t.pid) {
            new_items.insert(t.pid, m.clone());
        }
    }
    manifest.ios_version = ios_version.map(str::to_string);
    manifest.items = new_items;
    manifest.playlists = new_playlists;
    manifest.pending_cleanup = remaining_pending;
    manifest.last_sync = Some(LastSync {
        time: unix_stamp(),
        backup_dir: backup_dir.clone(),
        added: adds.len(),
        updated: updates.len(),
        removed: removes.len(),
    });
    save_manifest(manifest_path, &manifest).map_err(es)?;
    Ok(RunSummary {
        added: adds.len(),
        updated: updates.len(),
        removed: removes.len(),
        cancelled: false,
        backup_dir: Some(backup_dir),
    })
}

async fn cancel_copy(
    afc: &mut AfcClient,
    pushed: &[String],
    backup_dir: PathBuf,
) -> Result<RunSummary, String> {
    for path in pushed {
        let _ = afc.remove(path.clone()).await;
    }
    Ok(RunSummary {
        added: 0,
        updated: 0,
        removed: 0,
        cancelled: true,
        backup_dir: Some(backup_dir),
    })
}

pub async fn restore(udid: &str, manifest_path: &Path) -> Result<(), String> {
    let manifest = load_manifest(manifest_path);
    let last = manifest
        .last_sync
        .clone()
        .ok_or_else(|| "no previous sync to undo".to_string())?;
    let db = last.backup_dir.join(medialib::DB_NAME);
    if !db.is_file() {
        return Err(format!("backup database missing: {}", db.display()));
    }
    let wal_path = last.backup_dir.join(format!("{}-wal", medialib::DB_NAME));
    let wal = wal_path.is_file().then_some(wal_path.as_path());
    let mut session = begin_session(udid, Duration::from_secs(30)).await?;
    let outcome = async {
        write_back(&mut session.afc, &db, wal).await?;
        let shm = format!("{}/{}-shm", medialib::DB_DIR, medialib::DB_NAME);
        let _ = session.afc.remove(shm).await;
        Ok::<(), String>(())
    }
    .await;
    let ended = end_session(session).await;
    outcome?;
    ended?;
    let before = last.backup_dir.join("manifest-before.json");
    let restored = std::fs::read_to_string(&before)
        .ok()
        .and_then(|s| serde_json::from_str::<Manifest>(&s).ok());
    match restored {
        Some(m) => save_manifest(manifest_path, &m).map_err(es)?,
        None => {
            let mut m = manifest;
            m.items.clear();
            m.playlists.clear();
            m.last_sync = None;
            m.pending_cleanup.clear();
            save_manifest(manifest_path, &m).map_err(es)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::itunes::{Playlist, Track};
    use std::fs;

    fn pid(n: u64) -> Pid {
        Pid(n)
    }

    fn track(id: u64, name: &str, kind: TrackKind) -> Track {
        Track {
            pid: pid(0x1000 + id),
            track_id: id,
            name: name.to_string(),
            artist: format!("Artist {id}"),
            album_artist: format!("AlbumArtist {id}"),
            album: format!("Album {id}"),
            genre: "Pop".into(),
            total_time_ms: 1000 * id,
            track_number: Some(id),
            disc_number: Some(1),
            date_added: Some("2020-01-01T00:00:00Z".into()),
            date_modified: Some("2020-01-01T00:00:00Z".into()),
            size: 1000 * id,
            bit_rate: 256,
            sample_rate: 48000,
            year: None,
            kind,
            media_kind: if kind == TrackKind::Song { 1 } else { 16 },
            path: PathBuf::from(format!("C:/music/{name}.m4a")),
        }
    }

    struct SharedBase {
        dir: PathBuf,
    }

    impl Drop for SharedBase {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn songs_only() -> SyncTarget {
        SyncTarget {
            songs: crate::itunes::KindTarget::All,
            videos: crate::itunes::KindTarget::Selected(Default::default()),
        }
    }

    fn videos_only() -> SyncTarget {
        SyncTarget {
            songs: crate::itunes::KindTarget::Selected(Default::default()),
            videos: crate::itunes::KindTarget::All,
        }
    }

    fn shared_base(tag: &str) -> SharedBase {
        let dir = std::env::temp_dir().join(format!("lan-drop-sync-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        SharedBase { dir }
    }

    fn library(base: &SharedBase) -> Library {
        let mut tracks = vec![
            track(1, "A", TrackKind::Song),
            track(2, "B", TrackKind::Song),
            track(3, "C", TrackKind::Video),
        ];
        for t in &mut tracks {
            let p = base.dir.join(format!("{}.m4a", t.name));
            fs::write(&p, b"x").unwrap();
            t.path = p;
        }
        Library {
            path: PathBuf::from("Library.xml"),
            version: "12.13".into(),
            playlists: vec![Playlist {
                pid: pid(0xAA),
                name: "Only B".into(),
                track_ids: vec![2],
            }],
            tracks,
        }
    }

    fn device_item(t: &Track) -> MediaItem {
        MediaItem {
            pid: pid(555),
            title: t.name.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            kind: match t.kind {
                TrackKind::Song => crate::medialib::ItemKind::Song,
                TrackKind::Video => crate::medialib::ItemKind::Video,
            },
            total_time_ms: t.total_time_ms,
            size: t.size,
            path: format!("/iTunes_Control/Music/F00/{}.m4a", t.name),
        }
    }

    fn manifest_for(lib: &Library) -> Manifest {
        let mut m = Manifest {
            ios_version: Some("26.0".into()),
            ..Default::default()
        };
        let b = &lib.tracks[1];
        m.items.insert(
            b.pid,
            ManifestItem {
                device_path: "/iTunes_Control/Music/F00/B.m4a".into(),
                src: b.path.clone(),
                size: b.size,
                modified: Some("2020-01-01T00:00:00Z".into()),
                title: b.name.clone(),
                artist: b.artist.clone(),
                kind: b.kind,
            },
        );
        let mut d = track(4, "D", TrackKind::Song);
        d.pid = pid(0xDEAD);
        m.items.insert(
            d.pid,
            ManifestItem {
                device_path: "/iTunes_Control/Music/F00/D.m4a".into(),
                src: d.path.clone(),
                size: d.size,
                modified: Some("2020-01-01T00:00:00Z".into()),
                title: d.name.clone(),
                artist: d.artist.clone(),
                kind: d.kind,
            },
        );
        m
    }

    #[test]
    fn plan_all_target_adds_updates_removes_adopts() {
        let base = shared_base("plan-all");
        let lib = library(&base);
        let mut manifest = manifest_for(&lib);
        manifest.items.get_mut(&lib.tracks[1].pid).unwrap().modified =
            Some("2019-01-01T00:00:00Z".into());
        let mut stray = device_item(&lib.tracks[0]);
        stray.pid = pid(777);
        stray.title = "Only On Phone".into();
        stray.artist = "Nobody".into();
        let device = vec![device_item(&lib.tracks[0]), stray.clone(), stray.clone()];
        let diff = plan(&lib, &songs_only(), &device, &manifest, Some("26.0"));
        assert!(diff.adds.is_empty());
        let upd_ids: Vec<Pid> = diff.updates.iter().map(|d| d.pid).collect();
        assert_eq!(upd_ids, vec![lib.tracks[1].pid]);
        let rem: Vec<&DiffItem> = diff.removes.iter().collect();
        assert_eq!(rem.len(), 1);
        assert_eq!(rem[0].pid, pid(777));
        assert_eq!(rem[0].title, "Only On Phone");
        assert_eq!(rem[0].kind, TrackKind::Song);
        assert_eq!(rem[0].size, stray.size);
        assert_eq!(diff.adopts, 1);
        assert!(!diff.first_sync_for_ios);

        let videos = plan(&lib, &videos_only(), &device, &manifest, Some("26.0"));
        let add_ids: Vec<Pid> = videos.adds.iter().map(|d| d.pid).collect();
        assert_eq!(add_ids, vec![lib.tracks[2].pid]);
        assert!(videos.updates.is_empty());
        let rem_ids: Vec<Pid> = videos.removes.iter().map(|d| d.pid).collect();
        assert_eq!(rem_ids, vec![pid(555), pid(777)]);
        assert_eq!(videos.adopts, 0);
    }

    #[test]
    fn plan_adopts_by_title_artist_size_not_by_pid() {
        let base = shared_base("plan-key");
        let lib = library(&base);
        let mut dev = device_item(&lib.tracks[0]);
        dev.pid = pid(999);
        dev.title = "  a ".into();
        dev.artist = "ARTIST 1".into();
        let diff = plan(
            &lib,
            &songs_only(),
            &[dev],
            &Manifest::default(),
            Some("27.0"),
        );
        let add_ids: Vec<Pid> = diff.adds.iter().map(|d| d.pid).collect();
        assert!(!add_ids.contains(&lib.tracks[0].pid));
        assert_eq!(diff.adopts, 1);
    }

    #[test]
    fn plan_replaced_file_shows_as_add_and_remove() {
        let base = shared_base("plan-replaced");
        let lib = library(&base);
        let mut dev = device_item(&lib.tracks[0]);
        dev.pid = pid(999);
        dev.size += 10_000;
        let manifest = manifest_for(&lib);
        let diff = plan(&lib, &songs_only(), &[dev], &manifest, Some("27.0"));
        let add_ids: Vec<Pid> = diff.adds.iter().map(|d| d.pid).collect();
        assert_eq!(add_ids, vec![lib.tracks[0].pid]);
        let rem_ids: Vec<Pid> = diff.removes.iter().map(|d| d.pid).collect();
        assert_eq!(rem_ids, vec![pid(999)]);
        assert_eq!(diff.adopts, 0);
    }

    #[test]
    fn plan_selected_playlists_removes_everything_else() {
        let base = shared_base("plan-sel");
        let lib = library(&base);
        let manifest = manifest_for(&lib);
        let device = vec![device_item(&lib.tracks[0])];
        let target = SyncTarget {
            songs: crate::itunes::KindTarget::Selected(crate::itunes::Selection {
                playlists: vec![pid(0xAA)],
                ..Default::default()
            }),
            videos: crate::itunes::KindTarget::Selected(Default::default()),
        };
        let diff = plan(&lib, &target, &device, &manifest, Some("26.0"));
        assert!(diff.adds.is_empty());
        assert!(diff.updates.is_empty());
        let rem_ids: Vec<Pid> = diff.removes.iter().map(|d| d.pid).collect();
        assert_eq!(rem_ids, vec![pid(555)]);
        assert_eq!(diff.removes[0].title, "A");
        assert_eq!(diff.adopts, 0);
    }

    #[test]
    fn plan_warns_when_ios_major_changes() {
        let base = shared_base("plan-ios");
        let lib = library(&base);
        let device: Vec<MediaItem> = Vec::new();
        let m27 = Manifest {
            ios_version: Some("27.0".into()),
            ..Default::default()
        };
        let d = plan(&lib, &songs_only(), &device, &m27, Some("27.2"));
        assert!(!d.first_sync_for_ios);
        let d = plan(&lib, &songs_only(), &device, &m27, Some("28.0"));
        assert!(d.first_sync_for_ios);
        let d = plan(
            &lib,
            &songs_only(),
            &device,
            &Manifest::default(),
            Some("27.0"),
        );
        assert!(d.first_sync_for_ios);
    }

    #[test]
    fn manifest_round_trips_large_pids_as_hex() {
        let base = shared_base("manifest");
        let mut m = Manifest::default();
        let big = Pid(0x889BB29DDF82383D);
        m.items.insert(
            big,
            ManifestItem {
                device_path: "/iTunes_Control/Music/F00/A.m4a".into(),
                src: PathBuf::from("C:/a.m4a"),
                size: 1,
                modified: None,
                title: "A".into(),
                artist: "X".into(),
                kind: TrackKind::Video,
            },
        );
        let path = manifest_path(&base.dir, "UDID-1");
        save_manifest(&path, &m).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"889BB29DDF82383D\""));
        let back = load_manifest(&path);
        assert_eq!(back, m);
        assert_eq!(
            load_manifest(&base.dir.join("missing.json")),
            Manifest::default()
        );
    }

    const CLONE_SCHEMA: &str = "
        CREATE TABLE base_location(base_location_id INTEGER PRIMARY KEY, path TEXT NOT NULL);
        CREATE TABLE item_artist(item_artist_pid INTEGER PRIMARY KEY, item_artist TEXT NOT NULL DEFAULT '');
        CREATE TABLE album_artist(album_artist_pid INTEGER PRIMARY KEY, album_artist TEXT NOT NULL DEFAULT '');
        CREATE TABLE album(album_pid INTEGER PRIMARY KEY, album TEXT NOT NULL DEFAULT '');
        CREATE TABLE genre(genre_id INTEGER PRIMARY KEY, genre TEXT NOT NULL DEFAULT '');
        CREATE TABLE item(item_pid INTEGER PRIMARY KEY, media_type INTEGER NOT NULL DEFAULT 0,
          title_order INTEGER NOT NULL DEFAULT 0, item_artist_pid INTEGER NOT NULL DEFAULT 0,
          album_pid INTEGER NOT NULL DEFAULT 0, album_artist_pid INTEGER NOT NULL DEFAULT 0,
          genre_id INTEGER NOT NULL DEFAULT 0, disc_number INTEGER NOT NULL DEFAULT 0,
          track_number INTEGER NOT NULL DEFAULT 0, date_added INTEGER NOT NULL DEFAULT 0,
          base_location_id INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_extra(item_pid INTEGER PRIMARY KEY, title TEXT NOT NULL DEFAULT '',
          sort_title TEXT, total_time_ms REAL NOT NULL DEFAULT 0, year INTEGER NOT NULL DEFAULT 0,
          location TEXT NOT NULL DEFAULT '', file_size INTEGER NOT NULL DEFAULT 0,
          integrity BLOB, date_modified INTEGER NOT NULL DEFAULT 0,
          media_kind INTEGER NOT NULL DEFAULT 0, track_count INTEGER NOT NULL DEFAULT 0,
          disc_count INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_playback(item_pid INTEGER PRIMARY KEY, bit_rate INTEGER NOT NULL DEFAULT 0,
          duration INTEGER NOT NULL DEFAULT 0, sample_rate REAL NOT NULL DEFAULT 0,
          has_video INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_video(item_pid INTEGER PRIMARY KEY, video_quality INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_stats(item_pid INTEGER PRIMARY KEY, user_rating INTEGER NOT NULL DEFAULT 0,
          play_count_user INTEGER NOT NULL DEFAULT 0, has_been_played INTEGER NOT NULL DEFAULT 0,
          liked_state INTEGER NOT NULL DEFAULT 0, date_played INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_store(item_pid INTEGER PRIMARY KEY, store_item_id INTEGER NOT NULL DEFAULT 0, store_kind INTEGER NOT NULL DEFAULT 0,
          sync_id INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_state(item_pid INTEGER PRIMARY KEY, persistent_id INTEGER NOT NULL DEFAULT 0,
          contained_persistent_id INTEGER DEFAULT 0, sync_id INTEGER DEFAULT 0, lyrics_adam_id INTEGER DEFAULT 0,
          is_valid_content_type INTEGER NOT NULL DEFAULT 0);
        CREATE TRIGGER item_state_insert_sync AFTER INSERT ON item FOR EACH ROW BEGIN
          INSERT INTO item_state(item_pid, persistent_id, contained_persistent_id) VALUES (NEW.item_pid, NEW.item_pid, 0);
        END;
        CREATE TABLE item_search(item_pid INTEGER PRIMARY KEY, search_title INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE lyrics(item_pid INTEGER PRIMARY KEY, lyrics TEXT NOT NULL DEFAULT '');
        CREATE TABLE container(container_pid INTEGER PRIMARY KEY, distinguished_kind INTEGER NOT NULL DEFAULT 0,
          name TEXT NOT NULL DEFAULT '', name_order INTEGER NOT NULL DEFAULT 0,
          is_owner INTEGER NOT NULL DEFAULT 1, is_editable INTEGER NOT NULL DEFAULT 1,
          parent_pid INTEGER NOT NULL DEFAULT 0, contained_media_type INTEGER NOT NULL DEFAULT 8,
          is_hidden INTEGER NOT NULL DEFAULT 0, is_ignorable_itunes_playlist INTEGER NOT NULL DEFAULT 0,
          smart_is_folder INTEGER NOT NULL DEFAULT 0, smart_is_dynamic INTEGER NOT NULL DEFAULT 0,
          smart_is_genius INTEGER NOT NULL DEFAULT 0, date_created INTEGER NOT NULL DEFAULT 0,
          date_modified INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE container_item(container_item_pid INTEGER PRIMARY KEY,
          container_pid INTEGER NOT NULL DEFAULT 0, item_pid INTEGER NOT NULL DEFAULT 0,
          position INTEGER NOT NULL DEFAULT 0, uuid TEXT NOT NULL DEFAULT '',
          position_uuid TEXT NOT NULL DEFAULT '', occurrence_id TEXT NOT NULL DEFAULT '');
        CREATE TABLE chapter(item_pid INTEGER PRIMARY KEY, chapter_num INTEGER NOT NULL DEFAULT 0);
        INSERT INTO base_location VALUES (3840, 'iTunes_Control/Music/F00');
        INSERT INTO item_artist VALUES (391, 'Artist Template');
        INSERT INTO album_artist VALUES (392, 'Album Artist Template');
        INSERT INTO album VALUES (393, 'Album Template');
        INSERT INTO genre VALUES (-485, 'Rock');
        INSERT INTO item VALUES (10, 8, 100, 391, 393, 392, -485, 1, 1, 800000000, 3840);
        INSERT INTO item_extra VALUES (10, 'Template', 'Template', 1000, 2019, 'TMPL.mp3', 7000, x'00', 800000001, 1, 12, 1);
        INSERT INTO item_playback VALUES (10, 128, 48000, 44100, 0);
        INSERT INTO item_video VALUES (10, 0);
        INSERT INTO item_stats VALUES (10, 80, 5, 1, 1, 800000000);
        INSERT INTO item_store VALUES (10, 12345, 2, 555);
        UPDATE item_state SET sync_id = 555, lyrics_adam_id = 0 WHERE item_pid = 10;
        INSERT INTO item_search VALUES (10, 100);
        INSERT INTO lyrics VALUES (10, 'la la');
        INSERT INTO chapter VALUES (10, 1);
    ";

    fn fixture_db(dir: &Path) -> Connection {
        let conn = Connection::open(dir.join("MediaLibrary.sqlitedb")).unwrap();
        conn.execute_batch(CLONE_SCHEMA).unwrap();
        conn
    }

    fn count(conn: &Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn delete_item_rows_clears_every_item_table() {
        let base = shared_base("delete");
        let conn = fixture_db(&base.dir);
        let mut t = track(7, "New Song", TrackKind::Song);
        t.pid = pid(0x2222222222222222);
        let new_id = clone_item_row(&conn, 10, &t, "NEW1.mp3", 3840).unwrap();
        delete_item_rows(&conn, pid(new_id as u64)).unwrap();
        for table in [
            "item",
            "item_extra",
            "item_playback",
            "item_video",
            "item_stats",
            "item_store",
            "item_search",
            "item_state",
            "lyrics",
            "chapter",
        ] {
            assert_eq!(count(&conn, table), 1, "{table}");
        }
    }

    #[test]
    fn clone_item_row_marks_videos() {
        let base = shared_base("clone-video");
        let conn = fixture_db(&base.dir);
        let mut t = track(9, "Clip", TrackKind::Video);
        t.media_kind = 16;
        t.sample_rate = 0;
        let new_id = clone_item_row(&conn, 10, &t, "CLIP.mp4", 3840).unwrap();
        let (mk, has_video, duration): (i64, i64, i64) = conn
            .query_row(
                "SELECT e.media_kind, p.has_video, p.duration FROM item_extra e \
                 JOIN item_playback p ON p.item_pid = e.item_pid WHERE e.item_pid = ?1",
                params![new_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(mk, 16);
        assert_eq!(has_video, 1);
        assert_eq!(duration, t.total_time_ms as i64);
    }

    #[test]
    fn playlist_create_update_delete() {
        let base = shared_base("playlist");
        let conn = fixture_db(&base.dir);
        let pl = create_playlist(&conn, "ドライブ").unwrap();
        let (name, editable, mother): (String, i64, i64) = conn
            .query_row(
                "SELECT name, is_editable, parent_pid FROM container WHERE container_pid = ?1",
                params![pl.0 as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((name.as_str(), editable, mother), ("ドライブ", 1, 0));

        set_playlist_items(&conn, pl, &[pid(1), pid(2)]).unwrap();
        let positions: Vec<(i64, i64)> = conn
            .prepare("SELECT item_pid, position FROM container_item WHERE container_pid = ?1 ORDER BY position")
            .unwrap()
            .query_map(params![pl.0 as i64], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        assert_eq!(positions, vec![(1, 0), (2, 1)]);

        set_playlist_items(&conn, pl, &[pid(2)]).unwrap();
        assert_eq!(count(&conn, "container_item"), 1);

        delete_playlist(&conn, pl).unwrap();
        assert_eq!(count(&conn, "container"), 0);
        assert_eq!(count(&conn, "container_item"), 0);
    }

    #[test]
    fn adopted_items_matches_by_content_key() {
        let base = shared_base("adopted");
        let lib = library(&base);
        let mut dev = device_item(&lib.tracks[0]);
        dev.pid = pid(999);
        dev.title = " A ".into();
        let device = [dev];
        let got = adopted_items(&lib.tracks, &device, &Manifest::default());
        assert_eq!(got.get(&lib.tracks[0].pid).map(|d| d.pid), Some(pid(999)));
        assert!(!got.contains_key(&lib.tracks[1].pid));
    }

    #[test]
    fn manifest_accepts_missing_new_fields() {
        let m: Manifest = serde_json::from_str(r#"{"items":{}}"#).unwrap();
        assert!(m.playlists.is_empty());
        assert!(m.pending_cleanup.is_empty());
    }

    #[test]
    fn clone_item_row_adds_rows_in_every_item_table() {
        let base = shared_base("clone");
        let conn = fixture_db(&base.dir);
        let mut t = track(7, "New Song", TrackKind::Song);
        t.pid = pid(0x2222222222222222);
        let new_id = clone_item_row(&conn, 10, &t, "NEW1.mp3", 3840).unwrap();
        assert_eq!(new_id, 11);
        for table in [
            "item",
            "item_extra",
            "item_playback",
            "item_video",
            "item_stats",
            "item_store",
            "item_search",
            "item_state",
            "lyrics",
            "chapter",
        ] {
            assert_eq!(count(&conn, table), 2, "{table}");
        }
        let store_sync: (i64, i64) = conn
            .query_row(
                "SELECT sync_id, store_item_id FROM item_store WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(store_sync, (11, 0));
        let state: (i64, Option<i64>, Option<i64>, i64) = conn
            .query_row(
                "SELECT sync_id, contained_persistent_id, lyrics_adam_id, is_valid_content_type FROM item_state WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(state, (11, None, None, 1));

        let row: (i64, i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT item_artist_pid, album_pid, album_artist_pid, genre_id, track_number, base_location_id FROM item WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .unwrap();
        let artist: String = conn
            .query_row(
                "SELECT item_artist FROM item_artist WHERE item_artist_pid = ?1",
                params![row.0],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(artist, "Artist 7");
        let album: String = conn
            .query_row(
                "SELECT album FROM album WHERE album_pid = ?1",
                params![row.1],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(album, "Album 7");
        let album_artist: String = conn
            .query_row(
                "SELECT album_artist FROM album_artist WHERE album_artist_pid = ?1",
                params![row.2],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(album_artist, "AlbumArtist 7");
        let genre: String = conn
            .query_row(
                "SELECT genre FROM genre WHERE genre_id = ?1",
                params![row.3],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(genre, "Pop");
        assert_eq!(row.4, 7);
        assert_eq!(row.5, 3840);
        let date_added: i64 = conn
            .query_row("SELECT date_added FROM item WHERE item_pid = 11", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(date_added > 800_000_000);

        let extra: (String, String, i64, i64, Option<Vec<u8>>) = conn
            .query_row(
                "SELECT title, location, file_size, media_kind, integrity FROM item_extra WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(extra.0, "New Song");
        assert_eq!(extra.1, "NEW1.mp3");
        assert_eq!(extra.2, 7000);
        assert_eq!(extra.3, 1);
        assert!(extra.4.is_none());

        let playback: (i64, f64, i64) = conn
            .query_row(
                "SELECT bit_rate, sample_rate, duration FROM item_playback WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(playback.0, 256);
        assert_eq!(playback.1, 48000.0);
        assert_eq!(playback.2, 336000);
        let year: i64 = conn
            .query_row("SELECT year FROM item_extra WHERE item_pid = 11", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(year, 0);
        let stats: (i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT user_rating, play_count_user, has_been_played, liked_state, date_played FROM item_stats WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(stats, (0, 0, 0, 0, 0));

        let store: (i64, i64) = conn
            .query_row(
                "SELECT store_item_id, store_kind FROM item_store WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(store, (0, 0));

        let lyrics: String = conn
            .query_row("SELECT lyrics FROM lyrics WHERE item_pid = 11", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(lyrics, "");
        let tpl_lyrics: String = conn
            .query_row("SELECT lyrics FROM lyrics WHERE item_pid = 10", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(tpl_lyrics, "la la");
    }

    #[test]
    fn clone_item_row_reuses_existing_album_and_artist() {
        let base = shared_base("clone-reuse");
        let conn = fixture_db(&base.dir);
        let mut t = track(8, "Reuse", TrackKind::Song);
        t.artist = "Artist Template".into();
        t.album = "Album Template".into();
        t.album_artist = "Album Artist Template".into();
        t.genre = "Rock".into();
        clone_item_row(&conn, 10, &t, "REUS.mp3", 3840).unwrap();
        assert_eq!(count(&conn, "item_artist"), 1);
        assert_eq!(count(&conn, "album"), 1);
        assert_eq!(count(&conn, "album_artist"), 1);
        assert_eq!(count(&conn, "genre"), 1);
        let pids: (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT item_artist_pid, album_pid, album_artist_pid, genre_id FROM item WHERE item_pid = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(pids, (391, 393, 392, -485));
    }

    #[test]
    fn clone_item_row_accepts_missing_optional_tables() {
        let base = shared_base("clone-min");
        let conn = Connection::open(base.dir.join("MediaLibrary.sqlitedb")).unwrap();
        conn.execute_batch(
            "CREATE TABLE base_location(base_location_id INTEGER PRIMARY KEY, path TEXT NOT NULL);
             CREATE TABLE item(item_pid INTEGER PRIMARY KEY, media_type INTEGER NOT NULL DEFAULT 0,
               item_artist_pid INTEGER NOT NULL DEFAULT 0, album_pid INTEGER NOT NULL DEFAULT 0,
               base_location_id INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE item_extra(item_pid INTEGER PRIMARY KEY, title TEXT NOT NULL DEFAULT '',
               location TEXT NOT NULL DEFAULT '', media_kind INTEGER NOT NULL DEFAULT 0);
             INSERT INTO base_location VALUES (1, 'iTunes_Control/Music/F00');
             INSERT INTO item VALUES (10, 8, 0, 0, 1);
             INSERT INTO item_extra VALUES (10, 'Template', 'TMPL.m4a', 1);",
        )
        .unwrap();
        let t = track(9, "Minimal", TrackKind::Song);
        let new_id = clone_item_row(&conn, 10, &t, "MIN.m4a", 2).unwrap();
        assert_eq!(new_id, 11);
        let title: String = conn
            .query_row(
                "SELECT title FROM item_extra WHERE item_pid = 11",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(title, "Minimal");
    }

    #[test]
    fn clone_item_row_uses_total_time_for_duration_without_sample_rate() {
        let base = shared_base("clone-rate0");
        let conn = fixture_db(&base.dir);
        let mut t = track(12, "No Rate", TrackKind::Song);
        t.sample_rate = 0;
        let new_id = clone_item_row(&conn, 10, &t, "RATE.m4a", 3840).unwrap();
        let duration: i64 = conn
            .query_row(
                "SELECT duration FROM item_playback WHERE item_pid = ?1",
                params![new_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(duration, t.total_time_ms as i64);
        let stats: i64 = conn
            .query_row(
                "SELECT play_count_user FROM item_stats WHERE item_pid = ?1",
                params![new_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stats, 0);
    }

    #[test]
    fn normalize_wal_leaves_no_frames() {
        let base = shared_base("wal");
        let conn = fixture_db(&base.dir);
        conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        conn.execute_batch("INSERT INTO item_stats (item_pid) VALUES (99);")
            .unwrap();
        drop(conn);
        normalize_wal(&base.dir).unwrap();
        let wal = base.dir.join("MediaLibrary.sqlitedb-wal");
        let size = fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
        assert_eq!(size, 0);
    }
}
