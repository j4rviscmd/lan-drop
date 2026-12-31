use std::collections::HashSet;
use std::path::Path;

use idevice::services::afc::{opcode::AfcFopenMode, AfcClient};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::itunes::{content_key, Library, Pid};

pub const DB_DIR: &str = "/iTunes_Control/iTunes";
pub const DB_NAME: &str = "MediaLibrary.sqlitedb";

const CHUNK: usize = 1024 * 1024;

const SONG_BITS: i64 = 1;
const VIDEO_BITS: i64 = 8 | 16;
const EXCLUDED_BITS: i64 = 2 | 4 | 32;

fn es(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Song,
    Video,
    Other,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct MediaItem {
    pub pid: Pid,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub kind: ItemKind,
    pub total_time_ms: u64,
    pub size: u64,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct MediaPlaylist {
    pub pid: Pid,
    pub name: String,
    pub item_pids: Vec<Pid>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct MediaLibrary {
    pub items: Vec<MediaItem>,
    pub playlists: Vec<MediaPlaylist>,
    pub other_count: usize,
}

#[derive(Serialize, Deserialize, Debug, Default, PartialEq)]
struct Stamp {
    db: Option<FileStamp>,
    wal: Option<FileStamp>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct FileStamp {
    size: usize,
    modified: String,
}

async fn file_stamp(afc: &mut AfcClient, path: &str) -> Option<FileStamp> {
    let info = afc.get_file_info(path).await.ok()?;
    Some(FileStamp {
        size: info.size,
        modified: info.modified.to_string(),
    })
}

pub async fn pull_file(afc: &mut AfcClient, path: &str, dest: &Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let mut fd = afc.open(path, AfcFopenMode::RdOnly).await.map_err(es)?;
    let mut out = tokio::fs::File::create(dest).await.map_err(es)?;
    loop {
        let chunk = fd.read_n(CHUNK).await.map_err(es)?;
        if chunk.is_empty() {
            break;
        }
        out.write_all(&chunk).await.map_err(es)?;
    }
    out.flush().await.map_err(es)?;
    drop(out);
    fd.close().await.map_err(es)?;
    Ok(())
}

pub async fn fetch(afc: &mut AfcClient, dir: &Path) -> Result<bool, String> {
    let db_path = format!("{DB_DIR}/{DB_NAME}");
    let wal_path = format!("{DB_DIR}/{DB_NAME}-wal");
    let stamp = Stamp {
        db: file_stamp(afc, &db_path).await,
        wal: file_stamp(afc, &wal_path).await,
    };
    if stamp.db.is_none() {
        return Err(format!("media library not found: {db_path}"));
    }
    let stamp_file = dir.join("stamp.json");
    let prev: Option<Stamp> = std::fs::read_to_string(&stamp_file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    if prev.as_ref() == Some(&stamp) && dir.join(DB_NAME).is_file() {
        return Ok(false);
    }
    std::fs::create_dir_all(dir).map_err(es)?;
    pull_file(afc, &db_path, &dir.join(DB_NAME)).await?;
    let local_wal = dir.join(format!("{DB_NAME}-wal"));
    let local_shm = dir.join(format!("{DB_NAME}-shm"));
    // Why: a stale local -shm left by a previous pull would be read against the
    // new db/wal; drop it so SQLite rebuilds it from the WAL.
    let _ = std::fs::remove_file(&local_shm);
    if stamp.wal.is_some() {
        pull_file(afc, &wal_path, &local_wal).await?;
    } else {
        let _ = std::fs::remove_file(&local_wal);
    }
    std::fs::write(&stamp_file, serde_json::to_string(&stamp).map_err(es)?).map_err(es)?;
    Ok(true)
}

pub fn open(dir: &Path) -> Result<Connection, String> {
    let db = dir.join(DB_NAME);
    if !db.is_file() {
        return Err(format!("media library not found: {}", db.display()));
    }
    Connection::open(&db).map_err(es)
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({})", quote_ident(table))) else {
        return HashSet::new();
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
        return HashSet::new();
    };
    rows.filter_map(|r| r.ok()).collect()
}

pub fn schema(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY name",
    ) else {
        return out;
    };
    let names: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .map(|rows| rows.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();
    for name in names {
        let mut cols = Vec::new();
        if let Ok(mut p) = conn.prepare(&format!("PRAGMA table_info({})", quote_ident(&name))) {
            if let Ok(rows) = p.query_map([], |r| r.get::<_, String>(1)) {
                cols = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out.push((name, cols));
    }
    out
}

/// `item_extra.media_kind` bit flags (1 music, 2 podcast, 4 audiobook,
/// 8 music video, 16 movie, 32 TV show).
pub fn media_kind(media_kind: i64) -> ItemKind {
    if media_kind & EXCLUDED_BITS != 0 {
        return ItemKind::Other;
    }
    if media_kind & VIDEO_BITS != 0 {
        return ItemKind::Video;
    }
    if media_kind & SONG_BITS != 0 {
        return ItemKind::Song;
    }
    ItemKind::Other
}

pub fn media_type_counts(conn: &Connection) -> Vec<(i64, usize, Vec<String>)> {
    let extra = table_columns(conn, "item_extra");
    let (table, kind_col, title_col) = if extra.contains("media_kind") && extra.contains("title") {
        ("item_extra", "media_kind", "title")
    } else {
        let item = table_columns(conn, "item");
        if !item.contains("media_type") {
            return Vec::new();
        }
        let title = if item.contains("title") {
            "title"
        } else {
            "''"
        };
        ("item", "media_type", title)
    };
    let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT {kind_col}, count(*) FROM {table} WHERE {kind_col} IS NOT NULL GROUP BY {kind_col} ORDER BY {kind_col}"
    )) else {
        return Vec::new();
    };
    let groups: Vec<(i64, usize)> = stmt
        .query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as usize))
        })
        .map(|rows| rows.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    for (mt, count) in groups {
        let titles: Vec<String> = conn
            .prepare(&format!(
                "SELECT {title_col} FROM {table} WHERE {kind_col} = ?1 LIMIT 3"
            ))
            .and_then(|mut p| {
                p.query_map(params![mt], |r| r.get::<_, Option<String>>(0))
                    .map(|rows| rows.filter_map(|r| r.ok()).flatten().collect())
            })
            .unwrap_or_default();
        out.push((mt, count, titles));
    }
    out
}

fn format_value(v: rusqlite::types::ValueRef<'_>) -> String {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => "NULL".to_string(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).replace(['\t', '\n', '\r'], " "),
        ValueRef::Blob(b) => format!("<blob {} bytes>", b.len()),
    }
}

fn write_rows(conn: &Connection, table: &str, limit: usize) -> String {
    let mut out = String::new();
    let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT * FROM {} LIMIT {limit}",
        quote_ident(table)
    )) else {
        return out;
    };
    let header: String = stmt
        .column_names()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join("\t");
    out.push_str(&header);
    out.push('\n');
    let Ok(rows) = stmt.query([]) else {
        return out;
    };
    let ncols = header.split('\t').count();
    let mut rows = rows;
    while let Ok(Some(row)) = rows.next() {
        let mut cells = Vec::with_capacity(ncols);
        for i in 0..ncols {
            cells.push(format_value(
                row.get_ref(i).unwrap_or(rusqlite::types::ValueRef::Null),
            ));
        }
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    out
}

pub fn write_dump(conn: &Connection, out_dir: &Path, xml: Option<&Library>) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(es)?;
    let mut schema_txt = String::new();
    for (t, cols) in schema(conn) {
        schema_txt.push_str(&format!("== {t}\n"));
        for c in cols {
            schema_txt.push_str(&format!("  {c}\n"));
        }
    }
    schema_txt.push_str("\n== sqlite_master\n");
    if let Ok(mut stmt) =
        conn.prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
    {
        if let Ok(rows) =
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        {
            for (name, sql) in rows.filter_map(|r| r.ok()) {
                schema_txt.push_str(&format!("\n-- {name}\n{sql}\n"));
            }
        }
    }
    std::fs::write(out_dir.join("schema.txt"), schema_txt).map_err(es)?;

    let mut mt_txt = String::new();
    for (mt, count, titles) in media_type_counts(conn) {
        mt_txt.push_str(&format!(
            "media_type={mt} count={count} kind={:?}\n  titles: {}\n",
            media_kind(mt),
            titles.join(" | ")
        ));
    }
    std::fs::write(out_dir.join("media_types.txt"), mt_txt).map_err(es)?;

    let mut sample = String::new();
    for (table, limit) in [
        ("item", 10),
        ("item_extra", 10),
        ("container", 10),
        ("container_item", 10),
    ] {
        sample.push_str(&format!("==== {table}\n"));
        sample.push_str(&write_rows(conn, table, limit));
        sample.push('\n');
    }
    std::fs::write(out_dir.join("items_sample.txt"), sample).map_err(es)?;

    if let Some(lib) = xml {
        let mut device: HashSet<(String, String, u64)> = HashSet::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT e.title, COALESCE(ia.item_artist, ''), e.file_size \
             FROM item i JOIN item_extra e ON e.item_pid = i.item_pid \
             LEFT JOIN item_artist ia ON ia.item_artist_pid = i.item_artist_pid",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<i64>>(2)?.unwrap_or(0) as u64,
                ))
            }) {
                for (title, artist, size) in rows.filter_map(|r| r.ok()) {
                    device.insert(content_key(&title, &artist, size));
                }
            }
        }
        let xml_keys: HashSet<(String, String, u64)> = lib
            .tracks
            .iter()
            .map(|t| content_key(&t.name, &t.artist, t.size))
            .collect();
        let both = device.intersection(&xml_keys).count();
        let device_only = device.difference(&xml_keys).count();
        let xml_only = xml_keys.difference(&device).count();
        std::fs::write(
            out_dir.join("pid_match.txt"),
            format!(
                "device items: {}\nxml tracks: {}\nmatch (title|artist|size): {both}\ndevice only: {device_only}\nxml only: {xml_only}\n",
                device.len(),
                xml_keys.len()
            ),
        )
        .map_err(es)?;
    }
    Ok(())
}

struct RawItem {
    pid: Pid,
    title: String,
    artist: String,
    album: String,
    media_kind: i64,
    total_time_ms: f64,
    size: i64,
    base_path: String,
    location: String,
}

fn pick(cols: &HashSet<String>, candidates: &[&str]) -> Option<String> {
    candidates
        .iter()
        .find(|c| cols.contains(**c))
        .map(|c| c.to_string())
}

// Why: MediaLibrary.sqlitedb's layout varies by iOS version and only the iOS 27
// layout is supported; fail loudly on a missing column instead of guessing
// (DESIGN.md, Known limitations).
fn required(cols: &HashSet<String>, table: &str, candidates: &[&str]) -> Result<String, String> {
    pick(cols, candidates).ok_or_else(|| {
        format!(
            "unsupported media library schema: {table}.{}",
            candidates.join("|")
        )
    })
}

pub fn device_path(base: &str, file: &str) -> String {
    let base = base.trim_matches('/');
    let file = file.trim_start_matches('/');
    if base.is_empty() {
        format!("/{file}")
    } else {
        format!("/{base}/{file}")
    }
}

fn list_playlists(
    conn: &Connection,
    included: &HashSet<Pid>,
) -> Result<Vec<MediaPlaylist>, String> {
    let container = table_columns(conn, "container");
    let ci = table_columns(conn, "container_item");
    let c_pid = required(&container, "container", &["container_pid"])?;
    let c_name = required(&container, "container", &["name"])?;
    let c_dk = required(&container, "container", &["distinguished_kind"])?;
    let c_dyn = required(&container, "container", &["smart_is_dynamic"])?;
    let c_genius = required(&container, "container", &["smart_is_genius"])?;
    let c_folder = required(&container, "container", &["smart_is_folder"])?;
    let c_ign = required(&container, "container", &["is_ignorable_itunes_playlist"])?;
    let c_parent = required(&container, "container", &["parent_pid"])?;
    let ci_container = required(&ci, "container_item", &["container_pid"])?;
    let ci_item = required(&ci, "container_item", &["item_pid"])?;
    let ci_order = if ci.contains("position") {
        " ORDER BY position"
    } else {
        ""
    };
    let c_order = if container.contains("name_order") {
        " ORDER BY name_order, name"
    } else {
        " ORDER BY name"
    };
    // Why: smart playlists, folders, genius mixes and built-in playlists are out
    // of sync scope (DESIGN.md, Known limitations); only plain user playlists
    // are listed.
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {c_pid}, {c_name} FROM container WHERE {c_dk} = 0 AND {c_dyn} = 0 AND {c_genius} = 0 AND {c_folder} = 0 AND {c_ign} = 0 AND {c_parent} = 0{c_order}"
        ))
        .map_err(es)?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })
        .map_err(es)?
        .filter_map(|r| r.ok())
        .collect();
    let mut out = Vec::new();
    for (cid, name) in rows {
        let mut istmt = conn
            .prepare(&format!(
                "SELECT {ci_item} FROM container_item WHERE {ci_container} = ?1{ci_order}"
            ))
            .map_err(es)?;
        let item_pids: Vec<Pid> = istmt
            .query_map(params![cid], |r| r.get::<_, i64>(0))
            .map_err(es)?
            .filter_map(|r| r.ok())
            .map(|v| Pid(v as u64))
            .filter(|p| included.contains(p))
            .collect();
        if item_pids.is_empty() {
            continue;
        }
        out.push(MediaPlaylist {
            pid: Pid(cid as u64),
            name,
            item_pids,
        });
    }
    Ok(out)
}

pub fn list(conn: &Connection) -> Result<MediaLibrary, String> {
    let item = table_columns(conn, "item");
    let extra = table_columns(conn, "item_extra");
    let artist = table_columns(conn, "item_artist");
    let album = table_columns(conn, "album");
    let base = table_columns(conn, "base_location");

    let _ = required(&item, "item", &["item_pid"])?;
    let i_artist_pid = required(&item, "item", &["item_artist_pid"])?;
    let i_album_pid = required(&item, "item", &["album_pid"])?;
    let i_base_id = required(&item, "item", &["base_location_id"])?;
    let e_title = required(&extra, "item_extra", &["title"])?;
    let e_kind = required(&extra, "item_extra", &["media_kind"])?;
    let e_time = required(&extra, "item_extra", &["total_time_ms"])?;
    let e_size = required(&extra, "item_extra", &["file_size"])?;
    let e_loc = required(&extra, "item_extra", &["location"])?;
    let a_pid = required(&artist, "item_artist", &["item_artist_pid"])?;
    let a_name = required(&artist, "item_artist", &["item_artist"])?;
    let al_pid = required(&album, "album", &["album_pid"])?;
    let al_name = required(&album, "album", &["album"])?;
    let b_id = required(&base, "base_location", &["base_location_id"])?;
    let b_path = required(&base, "base_location", &["path"])?;
    let order = if item.contains("title_order") {
        " ORDER BY i.title_order, i.item_pid"
    } else {
        " ORDER BY i.item_pid"
    };

    let sql = format!(
        "SELECT i.item_pid, e.{e_title}, COALESCE(ia.{a_name}, ''), COALESCE(al.{al_name}, ''), e.{e_kind}, e.{e_time}, e.{e_size}, COALESCE(b.{b_path}, ''), e.{e_loc} \
         FROM item i \
         JOIN item_extra e ON e.item_pid = i.item_pid \
         LEFT JOIN item_artist ia ON ia.{a_pid} = i.{i_artist_pid} \
         LEFT JOIN album al ON al.{al_pid} = i.{i_album_pid} \
         LEFT JOIN base_location b ON b.{b_id} = i.{i_base_id}{order}",
        e_title = quote_ident(&e_title),
        a_name = quote_ident(&a_name),
        al_name = quote_ident(&al_name),
        e_kind = quote_ident(&e_kind),
        e_time = quote_ident(&e_time),
        e_size = quote_ident(&e_size),
        b_path = quote_ident(&b_path),
        e_loc = quote_ident(&e_loc),
        a_pid = quote_ident(&a_pid),
        i_artist_pid = quote_ident(&i_artist_pid),
        al_pid = quote_ident(&al_pid),
        i_album_pid = quote_ident(&i_album_pid),
        b_id = quote_ident(&b_id),
        i_base_id = quote_ident(&i_base_id),
    );
    let mut stmt = conn.prepare(&sql).map_err(es)?;
    let raw: Vec<RawItem> = stmt
        .query_map([], |r| {
            Ok(RawItem {
                pid: Pid(r.get::<_, i64>(0)? as u64),
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                artist: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                album: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                media_kind: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                total_time_ms: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
                size: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                base_path: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                location: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
            })
        })
        .map_err(es)?
        .filter_map(|r| r.ok())
        .collect();

    let mut seen: HashSet<Pid> = HashSet::new();
    let mut items = Vec::new();
    let mut other_count = 0;
    for raw in raw {
        if !seen.insert(raw.pid) {
            continue;
        }
        let kind = media_kind(raw.media_kind);
        if kind == ItemKind::Other {
            other_count += 1;
            continue;
        }
        items.push(MediaItem {
            pid: raw.pid,
            title: raw.title,
            artist: raw.artist,
            album: raw.album,
            kind,
            total_time_ms: raw.total_time_ms.max(0.0) as u64,
            size: raw.size.max(0) as u64,
            path: device_path(&raw.base_path, &raw.location),
        });
    }

    let included: HashSet<Pid> = items.iter().map(|i| i.pid).collect();
    let playlists = list_playlists(conn, &included).unwrap_or_else(|e| {
        eprintln!("lan-drop: media library playlists skipped: {e}");
        Vec::new()
    });

    Ok(MediaLibrary {
        items,
        playlists,
        other_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("lan-drop-medialib-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SCHEMA: &str = "
        CREATE TABLE base_location(base_location_id INTEGER PRIMARY KEY, path TEXT NOT NULL);
        CREATE TABLE item_artist(item_artist_pid INTEGER PRIMARY KEY, item_artist TEXT NOT NULL DEFAULT '');
        CREATE TABLE album(album_pid INTEGER PRIMARY KEY, album TEXT NOT NULL DEFAULT '');
        CREATE TABLE item(item_pid INTEGER PRIMARY KEY, media_type INTEGER NOT NULL DEFAULT 0,
          title_order INTEGER NOT NULL DEFAULT 0, item_artist_pid INTEGER NOT NULL DEFAULT 0,
          album_pid INTEGER NOT NULL DEFAULT 0, base_location_id INTEGER NOT NULL DEFAULT 0,
          disc_number INTEGER NOT NULL DEFAULT 0, track_number INTEGER NOT NULL DEFAULT 0,
          date_added INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE item_extra(item_pid INTEGER PRIMARY KEY, title TEXT NOT NULL DEFAULT '',
          total_time_ms REAL NOT NULL DEFAULT 0, location TEXT NOT NULL DEFAULT '',
          file_size INTEGER NOT NULL DEFAULT 0, media_kind INTEGER NOT NULL DEFAULT 0,
          date_modified INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE container(container_pid INTEGER PRIMARY KEY,
          distinguished_kind INTEGER NOT NULL DEFAULT 0, name TEXT NOT NULL DEFAULT '',
          name_order INTEGER NOT NULL DEFAULT 0, smart_is_dynamic INTEGER NOT NULL DEFAULT 0,
          smart_is_genius INTEGER NOT NULL DEFAULT 0, smart_is_folder INTEGER NOT NULL DEFAULT 0,
          is_ignorable_itunes_playlist INTEGER NOT NULL DEFAULT 0,
          parent_pid INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE container_item(container_item_pid INTEGER PRIMARY KEY,
          container_pid INTEGER NOT NULL DEFAULT 0, item_pid INTEGER NOT NULL DEFAULT 0,
          position INTEGER NOT NULL DEFAULT 0);
    ";

    fn build_db(dir: &Path) -> Connection {
        let conn = Connection::open(dir.join(DB_NAME)).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute_batch(
            "INSERT INTO base_location VALUES (3840, 'iTunes_Control/Music/F00');
             INSERT INTO item_artist VALUES (1, 'Artist A');
             INSERT INTO album VALUES (1, 'Album A');
             INSERT INTO item VALUES (101, 8, 100, 1, 1, 3840, 0, 1, 820248512);
             INSERT INTO item VALUES (102, 8, 200, 1, 1, 3840, 0, 2, 820248513);
             INSERT INTO item VALUES (103, 2048, 300, 1, 1, 3840, 0, 3, 820248514);
             INSERT INTO item_extra VALUES (101, 'Song One', 278987, 'AAAA.mp3', 9242112, 1, 820248498);
             INSERT INTO item_extra VALUES (102, 'Video One', 1000, 'BBBB.mp4', 5000, 8, 820248498);
             INSERT INTO item_extra VALUES (103, 'Podcast One', 100, 'CCCC.mp3', 1, 2, 820248498);
             INSERT INTO container VALUES (900, 0, 'ドライブ', 1, 0, 0, 0, 0, 0);
             INSERT INTO container VALUES (901, 0, 'iPhone', 0, 0, 0, 0, 1, 0);
             INSERT INTO container VALUES (902, 10000, '再生履歴', 0, 0, 0, 0, 0, 0);
             INSERT INTO container VALUES (903, 0, 'Folder', 0, 0, 0, 1, 0, 0);
             INSERT INTO container_item VALUES (1, 900, 101, 0);
             INSERT INTO container_item VALUES (2, 900, 102, 1);
             INSERT INTO container_item VALUES (3, 900, 103, 2);
             INSERT INTO container_item VALUES (4, 901, 101, 0);
             INSERT INTO container_item VALUES (5, 902, 101, 0);
             INSERT INTO container_item VALUES (6, 903, 101, 0);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn lists_songs_videos_and_playlists() {
        let dir = temp_dir("list");
        let conn = build_db(&dir);
        let lib = list(&conn).unwrap();
        assert_eq!(lib.items.len(), 2);
        assert_eq!(lib.other_count, 1);
        let song = &lib.items[0];
        assert_eq!(song.pid, Pid(101));
        assert_eq!(song.title, "Song One");
        assert_eq!(song.artist, "Artist A");
        assert_eq!(song.album, "Album A");
        assert_eq!(song.kind, ItemKind::Song);
        assert_eq!(song.total_time_ms, 278987);
        assert_eq!(song.size, 9242112);
        assert_eq!(song.path, "/iTunes_Control/Music/F00/AAAA.mp3");
        let video = &lib.items[1];
        assert_eq!(video.pid, Pid(102));
        assert_eq!(video.kind, ItemKind::Video);
        assert_eq!(video.path, "/iTunes_Control/Music/F00/BBBB.mp4");
        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].name, "ドライブ");
        assert_eq!(lib.playlists[0].pid, Pid(900));
        assert_eq!(lib.playlists[0].item_pids, vec![Pid(101), Pid(102)]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_kind_maps_bits() {
        assert_eq!(media_kind(1), ItemKind::Song);
        assert_eq!(media_kind(8), ItemKind::Video);
        assert_eq!(media_kind(16), ItemKind::Video);
        assert_eq!(media_kind(2), ItemKind::Other);
        assert_eq!(media_kind(4), ItemKind::Other);
        assert_eq!(media_kind(32), ItemKind::Other);
        assert_eq!(media_kind(0), ItemKind::Other);
    }

    #[test]
    fn joins_base_location_and_file_name() {
        assert_eq!(
            device_path("iTunes_Control/Music/F00", "AAAA.mp3"),
            "/iTunes_Control/Music/F00/AAAA.mp3"
        );
        assert_eq!(
            device_path("/iTunes_Control/Music/F00/", "/AAAA.mp3"),
            "/iTunes_Control/Music/F00/AAAA.mp3"
        );
        assert_eq!(device_path("", "/Music/A.m4a"), "/Music/A.m4a");
    }

    #[test]
    fn schema_lists_tables_and_columns() {
        let dir = temp_dir("schema");
        let conn = build_db(&dir);
        let s = schema(&conn);
        let item = s.iter().find(|(t, _)| t == "item").unwrap();
        assert!(item.1.contains(&"item_pid".to_string()));
        assert!(item.1.contains(&"base_location_id".to_string()));
        let counts = media_type_counts(&conn);
        assert_eq!(counts.len(), 3);
        assert_eq!(counts[0], (1, 1, vec!["Song One".into()]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_reports_missing_file() {
        let dir = temp_dir("missing");
        let err = open(&dir).err().unwrap();
        assert!(err.contains("not found"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_in_uncheckpointed_wal_are_visible() {
        let src = temp_dir("wal-src");
        let conn = Connection::open(src.join(DB_NAME)).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        conn.execute_batch(
            "CREATE TABLE item(item_pid INTEGER PRIMARY KEY, media_type INTEGER);
             INSERT INTO item VALUES (1, 8);",
        )
        .unwrap();
        assert!(src.join(format!("{DB_NAME}-wal")).is_file());

        let dst = temp_dir("wal-dst");
        fs::copy(src.join(DB_NAME), dst.join(DB_NAME)).unwrap();
        fs::copy(
            src.join(format!("{DB_NAME}-wal")),
            dst.join(format!("{DB_NAME}-wal")),
        )
        .unwrap();
        drop(conn);

        let copy = open(&dst).unwrap();
        let n: i64 = copy
            .query_row("SELECT count(*) FROM item WHERE item_pid = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn list_reports_missing_required_columns() {
        let dir = temp_dir("missing-cols");
        let conn = Connection::open(dir.join(DB_NAME)).unwrap();
        conn.execute_batch("CREATE TABLE item(item_pid INTEGER PRIMARY KEY);")
            .unwrap();
        let err = list(&conn).err().unwrap();
        assert!(err.contains("unsupported media library schema: item.item_artist_pid"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dump_writes_schema_and_content_match() {
        let dir = temp_dir("dump");
        let conn = build_db(&dir);
        let out = dir.join("out");
        let xml = Library {
            path: PathBuf::from("Library.xml"),
            version: "12.13".into(),
            tracks: vec![crate::itunes::Track {
                pid: Pid(0x889BB29DDF82383D),
                track_id: 1,
                name: "song one".into(),
                artist: "ARTIST A".into(),
                album_artist: String::new(),
                album: String::new(),
                genre: String::new(),
                total_time_ms: 0,
                track_number: None,
                disc_number: None,
                date_added: None,
                date_modified: None,
                size: 9242112,
                bit_rate: 0,
                sample_rate: 0,
                year: None,
                kind: crate::itunes::TrackKind::Song,
                media_kind: 1,
                path: PathBuf::from("x.m4a"),
            }],
            playlists: Vec::new(),
        };
        write_dump(&conn, &out, Some(&xml)).unwrap();
        let schema_txt = fs::read_to_string(out.join("schema.txt")).unwrap();
        assert!(schema_txt.contains("== item_extra"));
        assert!(schema_txt.contains("CREATE TABLE item_extra"));
        let mt = fs::read_to_string(out.join("media_types.txt")).unwrap();
        assert!(mt.contains("media_type=1"));
        let pm = fs::read_to_string(out.join("pid_match.txt")).unwrap();
        assert!(pm.contains("match (title|artist|size): 1"));
        assert!(pm.contains("device only: 2"));
        assert!(pm.contains("xml only: 0"));
        let _ = fs::remove_dir_all(&dir);
    }
}
