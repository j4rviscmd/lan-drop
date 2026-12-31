use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use plist::{Dictionary, Value};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const SUPPORTED_EXT: &[&str] = &[
    "mp3", "m4a", "m4p", "aac", "wav", "aif", "aiff", "aifc", "mp4", "m4v", "mov",
];

const SPECIAL_PLAYLIST_KEYS: &[&str] = &[
    "Master",
    "Music",
    "Movies",
    "TV Shows",
    "Podcasts",
    "Audiobooks",
    "Folder",
    "Smart Info",
    "Smart Criteria",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pid(pub u64);

impl fmt::Display for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016X}", self.0)
    }
}

impl From<u64> for Pid {
    fn from(v: u64) -> Self {
        Pid(v)
    }
}

impl FromStr for Pid {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        u64::from_str_radix(s, 16)
            .map(Pid)
            .map_err(|e| format!("invalid persistent id {s}: {e}"))
    }
}

impl Serialize for Pid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Pid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Pid::from_str(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    #[default]
    Song,
    Video,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Track {
    pub pid: Pid,
    pub track_id: u64,
    pub name: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub total_time_ms: u64,
    pub track_number: Option<u64>,
    pub disc_number: Option<u64>,
    pub date_added: Option<String>,
    pub date_modified: Option<String>,
    pub size: u64,
    pub bit_rate: u64,
    pub sample_rate: u64,
    pub year: Option<u64>,
    pub kind: TrackKind,
    pub media_kind: i64,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub pid: Pid,
    pub name: String,
    pub track_ids: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    #[serde(default)]
    pub playlists: Vec<Pid>,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub albums: Vec<AlbumKey>,
    #[serde(default)]
    pub genres: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AlbumKey {
    pub album: String,
    pub artist: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum KindTarget {
    #[default]
    All,
    Selected(Selection),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SyncTarget {
    pub songs: KindTarget,
    pub videos: KindTarget,
}

// Why: config.json may hold earlier target encodings (kind enum strings, or the
// single-selection / playlist-only objects); normalize them to {songs, videos}
// so settings saved by older builds still load.
impl<'de> Deserialize<'de> for SyncTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        match &value {
            serde_json::Value::Object(map)
                if map.contains_key("songs") || map.contains_key("videos") =>
            {
                let songs = match map.get("songs") {
                    Some(v) => {
                        serde_json::from_value(v.clone()).map_err(serde::de::Error::custom)?
                    }
                    None => KindTarget::default(),
                };
                let videos = match map.get("videos") {
                    Some(v) => {
                        serde_json::from_value(v.clone()).map_err(serde::de::Error::custom)?
                    }
                    None => KindTarget::default(),
                };
                Ok(SyncTarget { songs, videos })
            }
            serde_json::Value::String(s) => match s.as_str() {
                "All" => Ok(SyncTarget::default()),
                "AllSongs" => Ok(SyncTarget {
                    songs: KindTarget::All,
                    videos: KindTarget::Selected(Selection::default()),
                }),
                "AllVideos" => Ok(SyncTarget {
                    songs: KindTarget::Selected(Selection::default()),
                    videos: KindTarget::All,
                }),
                _ => Err(serde::de::Error::custom("unknown sync target")),
            },
            serde_json::Value::Object(map) => {
                if let Some(sel) = map.get("Selected") {
                    let songs: Selection =
                        serde_json::from_value(sel.clone()).map_err(serde::de::Error::custom)?;
                    let videos = Selection {
                        playlists: Vec::new(),
                        ..songs.clone()
                    };
                    return Ok(SyncTarget {
                        songs: KindTarget::Selected(songs),
                        videos: KindTarget::Selected(videos),
                    });
                }
                if let Some(legacy) = map.get("Playlists") {
                    let playlists: Vec<Pid> =
                        serde_json::from_value(legacy.clone()).map_err(serde::de::Error::custom)?;
                    return Ok(SyncTarget {
                        songs: KindTarget::Selected(Selection {
                            playlists,
                            ..Default::default()
                        }),
                        videos: KindTarget::Selected(Selection::default()),
                    });
                }
                Err(serde::de::Error::custom("unknown sync target"))
            }
            _ => Err(serde::de::Error::custom("unknown sync target")),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Library {
    pub path: PathBuf,
    pub version: String,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlaylistSummary {
    pub pid: Pid,
    pub name: String,
    pub track_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NameCount {
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AlbumSummary {
    pub album: String,
    pub artist: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Default)]
pub struct UnitLists {
    pub artists: Vec<NameCount>,
    pub albums: Vec<AlbumSummary>,
    pub genres: Vec<NameCount>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LibrarySummary {
    pub path: String,
    pub version: String,
    pub songs: usize,
    pub videos: usize,
    pub missing_files: usize,
    pub unsupported: usize,
    pub playlists: Vec<PlaylistSummary>,
    pub song_units: UnitLists,
    pub video_units: UnitLists,
}

fn album_artist_of(t: &Track) -> &str {
    if t.album_artist.is_empty() {
        &t.artist
    } else {
        &t.album_artist
    }
}

fn album_key_of(t: &Track) -> AlbumKey {
    AlbumKey {
        album: t.album.clone(),
        artist: album_artist_of(t).to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TargetSet {
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
}

fn str_key(d: &Dictionary, k: &str) -> String {
    d.get(k)
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string()
}

fn flag(d: &Dictionary, k: &str) -> bool {
    d.get(k).and_then(|v| v.as_boolean()).unwrap_or(false)
}

fn u64_key(d: &Dictionary, k: &str) -> Option<u64> {
    d.get(k).and_then(|v| {
        v.as_unsigned_integer()
            .or_else(|| v.as_signed_integer().and_then(|i| u64::try_from(i).ok()))
    })
}

fn date_key(d: &Dictionary, k: &str) -> Option<String> {
    d.get(k)
        .and_then(|v| v.as_date())
        .map(|dt| dt.to_xml_format())
}

fn ext_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUPPORTED_EXT.iter().any(|s| s.eq_ignore_ascii_case(ext)))
}

fn parse_track(d: &Dictionary) -> Option<Track> {
    if d.get("Track Type")
        .and_then(|v| v.as_string())
        .is_some_and(|t| t != "File")
    {
        return None;
    }
    // Why: podcasts, audiobooks, TV shows and Apple Music/cloud entries are out
    // of sync scope (DESIGN.md, Known limitations); cloud items have no local
    // file to copy.
    if flag(d, "Podcast")
        || flag(d, "Audiobook")
        || flag(d, "TV Show")
        || flag(d, "Apple Music")
        || flag(d, "Cloud")
    {
        return None;
    }
    let pid: Pid = d.get("Persistent ID")?.as_string()?.parse().ok()?;
    let track_id = u64_key(d, "Track ID")?;
    let location = d.get("Location").and_then(|v| v.as_string())?;
    let url = url::Url::parse(location).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    let path = url.to_file_path().ok()?;
    // Note: these values mirror the device item_extra.media_kind bits
    // (DESIGN.md, Architecture) so XML tracks and device items classify alike.
    let media_kind = if flag(d, "Movie") {
        16
    } else if flag(d, "Music Video") || flag(d, "Has Video") {
        8
    } else {
        1
    };
    let kind = if media_kind == 1 {
        TrackKind::Song
    } else {
        TrackKind::Video
    };
    Some(Track {
        pid,
        track_id,
        name: str_key(d, "Name"),
        artist: str_key(d, "Artist"),
        album_artist: str_key(d, "Album Artist"),
        album: str_key(d, "Album"),
        genre: str_key(d, "Genre"),
        total_time_ms: u64_key(d, "Total Time").unwrap_or(0),
        track_number: u64_key(d, "Track Number"),
        disc_number: u64_key(d, "Disc Number"),
        date_added: date_key(d, "Date Added"),
        date_modified: date_key(d, "Date Modified"),
        size: u64_key(d, "Size").unwrap_or(0),
        bit_rate: u64_key(d, "Bit Rate").unwrap_or(0),
        sample_rate: u64_key(d, "Sample Rate").unwrap_or(0),
        year: u64_key(d, "Year"),
        kind,
        media_kind,
        path,
    })
}

pub fn content_key(title: &str, artist: &str, size: u64) -> (String, String, u64) {
    (
        title.trim().to_lowercase(),
        artist.trim().to_lowercase(),
        size,
    )
}

fn parse_playlists(root: &Dictionary) -> Vec<Playlist> {
    let Some(items) = root.get("Playlists").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pl in items {
        let Some(d) = pl.as_dictionary() else {
            continue;
        };
        if SPECIAL_PLAYLIST_KEYS.iter().any(|k| d.contains_key(k)) {
            continue;
        }
        if u64_key(d, "Distinguished Kind").is_some_and(|v| v != 0) {
            continue;
        }
        let Some(pid) = d
            .get("Playlist Persistent ID")
            .and_then(|v| v.as_string())
            .and_then(|s| s.parse::<Pid>().ok())
        else {
            continue;
        };
        let track_ids = d
            .get("Playlist Items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|it| it.as_dictionary().and_then(|x| u64_key(x, "Track ID")))
                    .collect()
            })
            .unwrap_or_default();
        out.push(Playlist {
            pid,
            name: str_key(d, "Name"),
            track_ids,
        });
    }
    out
}

impl Library {
    pub fn load(path: &Path) -> Result<Library, String> {
        let value = Value::from_file(path)
            .map_err(|e| format!("can't read library {}: {e}", path.display()))?;
        let root = value
            .as_dictionary()
            .ok_or_else(|| format!("library {} is not a plist dictionary", path.display()))?;
        let version = str_key(root, "Application Version");
        let mut tracks = Vec::new();
        if let Some(dict) = root.get("Tracks").and_then(|v| v.as_dictionary()) {
            for (_, tv) in dict {
                if let Some(d) = tv.as_dictionary() {
                    if let Some(t) = parse_track(d) {
                        tracks.push(t);
                    }
                }
            }
        }
        Ok(Library {
            path: path.to_path_buf(),
            version,
            tracks,
            playlists: parse_playlists(root),
        })
    }

    fn playable(&self) -> Vec<&Track> {
        self.tracks
            .iter()
            .filter(|t| t.path.is_file() && ext_supported(&t.path))
            .collect()
    }

    pub fn summary(&self) -> LibrarySummary {
        let mut songs = 0;
        let mut videos = 0;
        let mut missing_files = 0;
        let mut unsupported = 0;
        for t in &self.tracks {
            if !t.path.is_file() {
                missing_files += 1;
                continue;
            }
            if !ext_supported(&t.path) {
                unsupported += 1;
                continue;
            }
            match t.kind {
                TrackKind::Song => songs += 1,
                TrackKind::Video => videos += 1,
            }
        }
        let playable = self.playable();
        let playable_ids: HashSet<u64> = playable.iter().map(|t| t.track_id).collect();
        let playlists = self
            .playlists
            .iter()
            .map(|p| PlaylistSummary {
                pid: p.pid,
                name: p.name.clone(),
                track_count: p
                    .track_ids
                    .iter()
                    .filter(|id| playable_ids.contains(id))
                    .count(),
            })
            .collect();
        let unit_lists = |tracks: Vec<&Track>| -> UnitLists {
            let mut artist_counts: HashMap<String, usize> = HashMap::new();
            let mut genre_counts: HashMap<String, usize> = HashMap::new();
            let mut album_counts: HashMap<AlbumKey, usize> = HashMap::new();
            for t in tracks {
                if !t.artist.is_empty() {
                    *artist_counts.entry(t.artist.clone()).or_default() += 1;
                }
                if !t.genre.is_empty() {
                    *genre_counts.entry(t.genre.clone()).or_default() += 1;
                }
                if !t.album.is_empty() {
                    *album_counts.entry(album_key_of(t)).or_default() += 1;
                }
            }
            let mut artists: Vec<NameCount> = artist_counts
                .into_iter()
                .map(|(name, count)| NameCount { name, count })
                .collect();
            artists.sort_by(|a, b| {
                a.name
                    .to_lowercase()
                    .cmp(&b.name.to_lowercase())
                    .then_with(|| a.name.cmp(&b.name))
            });
            let mut genres: Vec<NameCount> = genre_counts
                .into_iter()
                .map(|(name, count)| NameCount { name, count })
                .collect();
            genres.sort_by(|a, b| {
                a.name
                    .to_lowercase()
                    .cmp(&b.name.to_lowercase())
                    .then_with(|| a.name.cmp(&b.name))
            });
            let mut albums: Vec<AlbumSummary> = album_counts
                .into_iter()
                .map(|(k, count)| AlbumSummary {
                    album: k.album,
                    artist: k.artist,
                    count,
                })
                .collect();
            albums.sort_by(|a, b| {
                a.album
                    .to_lowercase()
                    .cmp(&b.album.to_lowercase())
                    .then_with(|| a.artist.to_lowercase().cmp(&b.artist.to_lowercase()))
                    .then_with(|| a.album.cmp(&b.album))
                    .then_with(|| a.artist.cmp(&b.artist))
            });
            UnitLists {
                artists,
                albums,
                genres,
            }
        };
        let song_units = unit_lists(
            playable
                .iter()
                .copied()
                .filter(|t| t.kind == TrackKind::Song)
                .collect(),
        );
        let video_units = unit_lists(
            playable
                .iter()
                .copied()
                .filter(|t| t.kind == TrackKind::Video)
                .collect(),
        );
        LibrarySummary {
            path: self.path.display().to_string(),
            version: self.version.clone(),
            songs,
            videos,
            missing_files,
            unsupported,
            playlists,
            song_units,
            video_units,
        }
    }

    fn selected_ids(&self, playable: &[&Track], kind: TrackKind, sel: &Selection) -> HashSet<u64> {
        let playlist_ids: HashSet<u64> = if kind == TrackKind::Song {
            self.playlists
                .iter()
                .filter(|p| sel.playlists.contains(&p.pid))
                .flat_map(|p| p.track_ids.iter().copied())
                .collect()
        } else {
            HashSet::new()
        };
        let artists: HashSet<&str> = sel.artists.iter().map(String::as_str).collect();
        let genres: HashSet<&str> = sel.genres.iter().map(String::as_str).collect();
        let albums: HashSet<(String, String)> = sel
            .albums
            .iter()
            .map(|a| (a.album.clone(), a.artist.clone()))
            .collect();
        playable
            .iter()
            .filter(|t| t.kind == kind)
            .filter(|t| {
                playlist_ids.contains(&t.track_id)
                    || artists.contains(t.artist.as_str())
                    || genres.contains(t.genre.as_str())
                    || albums.contains(&(t.album.clone(), album_artist_of(t).to_string()))
            })
            .map(|t| t.track_id)
            .collect()
    }

    pub fn targets(&self, target: &SyncTarget) -> TargetSet {
        let playable = self.playable();
        let pick = |kind: TrackKind, t: &KindTarget| -> HashSet<u64> {
            match t {
                KindTarget::All => playable
                    .iter()
                    .filter(|x| x.kind == kind)
                    .map(|x| x.track_id)
                    .collect(),
                KindTarget::Selected(sel) => self.selected_ids(&playable, kind, sel),
            }
        };
        let song_ids = pick(TrackKind::Song, &target.songs);
        let video_ids = pick(TrackKind::Video, &target.videos);
        let tracks: Vec<Track> = playable
            .iter()
            .filter(|t| song_ids.contains(&t.track_id) || video_ids.contains(&t.track_id))
            .map(|t| (*t).clone())
            .collect();
        let included: HashSet<u64> = tracks.iter().map(|t| t.track_id).collect();
        let chosen: Vec<&Playlist> = match &target.songs {
            KindTarget::All => self.playlists.iter().collect(),
            KindTarget::Selected(sel) => self
                .playlists
                .iter()
                .filter(|p| sel.playlists.contains(&p.pid))
                .collect(),
        };
        let playlists = chosen
            .into_iter()
            .filter_map(|p| {
                let track_ids: Vec<u64> = p
                    .track_ids
                    .iter()
                    .copied()
                    .filter(|id| included.contains(id))
                    .collect();
                if track_ids.is_empty() {
                    return None;
                }
                Some(Playlist {
                    pid: p.pid,
                    name: p.name.clone(),
                    track_ids,
                })
            })
            .collect();
        TargetSet { tracks, playlists }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture {
        dir: PathBuf,
        xml: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn file_url(p: &Path) -> String {
        url::Url::from_file_path(p).unwrap().to_string()
    }

    fn fixture(tag: &str) -> Fixture {
        let dir =
            std::env::temp_dir().join(format!("lan-drop-itunes-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("A")).unwrap();
        fs::create_dir_all(dir.join("C")).unwrap();
        fs::create_dir_all(dir.join("E")).unwrap();
        fs::create_dir_all(dir.join("G")).unwrap();
        let song1 = dir.join("A").join("B.m4a");
        let song2 = dir.join("C").join("D.flac");
        let video = dir.join("E").join("F.mp4");
        let podcast = dir.join("G").join("H.mp3");
        let missing = dir.join("I").join("J.mp3");
        for p in [&song1, &song2, &video, &podcast] {
            fs::write(p, b"x").unwrap();
        }
        let xml = dir.join("Library.xml");
        let body = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Application Version</key><string>12.13</string>
<key>Tracks</key><dict>
  <key>1136</key><dict>
    <key>Track ID</key><integer>1136</integer>
    <key>Persistent ID</key><string>889BB29DDF82383D</string>
    <key>Track Type</key><string>File</string>
    <key>Name</key><string>Song One</string>
    <key>Artist</key><string>Artist A</string>
    <key>Album Artist</key><string>Album Artist A</string>
    <key>Album</key><string>Album A</string>
    <key>Genre</key><string>J-Pop</string>
    <key>Total Time</key><integer>278987</integer>
    <key>Track Number</key><integer>2</integer>
    <key>Disc Number</key><integer>1</integer>
    <key>Size</key><integer>9242112</integer>
    <key>Bit Rate</key><integer>256</integer>
    <key>Date Added</key><date>2018-08-09T11:20:44Z</date>
    <key>Date Modified</key><date>2018-03-21T10:47:12Z</date>
    <key>Location</key><string>{}</string>
  </dict>
  <key>1138</key><dict>
    <key>Track ID</key><integer>1138</integer>
    <key>Persistent ID</key><string>1111111111111111</string>
    <key>Track Type</key><string>File</string>
    <key>Name</key><string>Song Two</string>
    <key>Location</key><string>{}</string>
  </dict>
  <key>1140</key><dict>
    <key>Track ID</key><integer>1140</integer>
    <key>Persistent ID</key><string>2222222222222222</string>
    <key>Track Type</key><string>File</string>
    <key>Name</key><string>Video One</string>
    <key>Artist</key><string>Video Artist</string>
    <key>Album Artist</key><string>Video Artist</string>
    <key>Album</key><string>Video Album</string>
    <key>Genre</key><string>Action</string>
    <key>Movie</key><true/>
    <key>Location</key><string>{}</string>
  </dict>
  <key>1142</key><dict>
    <key>Track ID</key><integer>1142</integer>
    <key>Persistent ID</key><string>3333333333333333</string>
    <key>Track Type</key><string>File</string>
    <key>Name</key><string>Podcast One</string>
    <key>Podcast</key><true/>
    <key>Location</key><string>{}</string>
  </dict>
  <key>1144</key><dict>
    <key>Track ID</key><integer>1144</integer>
    <key>Persistent ID</key><string>4444444444444444</string>
    <key>Track Type</key><string>URL</string>
    <key>Name</key><string>Stream One</string>
    <key>Location</key><string>http://example.com/stream.mp3</string>
  </dict>
  <key>1146</key><dict>
    <key>Track ID</key><integer>1146</integer>
    <key>Persistent ID</key><string>5555555555555555</string>
    <key>Track Type</key><string>File</string>
    <key>Name</key><string>Missing One</string>
    <key>Location</key><string>{}</string>
  </dict>
</dict>
<key>Playlists</key><array>
  <dict>
    <key>Master</key><true/>
    <key>Name</key><string>Library</string>
    <key>Playlist Persistent ID</key><string>AAAAAAAAAAAAAAAA</string>
    <key>Playlist Items</key><array><dict><key>Track ID</key><integer>1136</integer></dict></array>
  </dict>
  <dict>
    <key>Name</key><string>ドライブ</string>
    <key>Playlist Persistent ID</key><string>BBBBBBBBBBBBBBBB</string>
    <key>Playlist Items</key><array>
      <dict><key>Track ID</key><integer>1136</integer></dict>
      <dict><key>Track ID</key><integer>1140</integer></dict>
      <dict><key>Track ID</key><integer>1138</integer></dict>
    </array>
  </dict>
  <dict>
    <key>Name</key><string>お気に入り</string>
    <key>Playlist Persistent ID</key><string>CCCCCCCCCCCCCCCC</string>
    <key>Smart Info</key><data>AAAA</data>
    <key>Playlist Items</key><array><dict><key>Track ID</key><integer>1136</integer></dict></array>
  </dict>
  <dict>
    <key>Name</key><string>Special</string>
    <key>Playlist Persistent ID</key><string>DDDDDDDDDDDDDDDD</string>
    <key>Distinguished Kind</key><integer>5</integer>
    <key>Playlist Items</key><array/>
  </dict>
</array>
</dict></plist>"#,
            file_url(&song1),
            file_url(&song2),
            file_url(&video),
            file_url(&podcast),
            file_url(&missing),
        );
        fs::write(&xml, body).unwrap();
        Fixture { dir, xml }
    }

    fn songs_only() -> SyncTarget {
        SyncTarget {
            songs: KindTarget::All,
            videos: KindTarget::Selected(Selection::default()),
        }
    }

    fn videos_only() -> SyncTarget {
        SyncTarget {
            songs: KindTarget::Selected(Selection::default()),
            videos: KindTarget::All,
        }
    }

    #[test]
    fn loads_tracks_and_drops_non_playable_entries() {
        let f = fixture("loads");
        let lib = Library::load(&f.xml).unwrap();
        assert_eq!(lib.version, "12.13");
        assert_eq!(lib.tracks.len(), 4);
        let first = &lib.tracks[0];
        assert_eq!(first.pid, Pid(0x889BB29DDF82383D));
        assert_eq!(first.name, "Song One");
        assert_eq!(first.artist, "Artist A");
        assert_eq!(first.album_artist, "Album Artist A");
        assert_eq!(first.album, "Album A");
        assert_eq!(first.genre, "J-Pop");
        assert_eq!(first.total_time_ms, 278987);
        assert_eq!(first.track_number, Some(2));
        assert_eq!(first.disc_number, Some(1));
        assert_eq!(first.size, 9242112);
        assert_eq!(first.bit_rate, 256);
        assert_eq!(first.sample_rate, 0);
        assert_eq!(first.kind, TrackKind::Song);
        assert_eq!(first.date_added.as_deref(), Some("2018-08-09T11:20:44Z"));
        assert_eq!(first.date_modified.as_deref(), Some("2018-03-21T10:47:12Z"));
        assert_eq!(first.path, f.dir.join("A").join("B.m4a"));
        let video = lib.tracks.iter().find(|t| t.name == "Video One").unwrap();
        assert_eq!(video.kind, TrackKind::Video);
        assert!(lib
            .tracks
            .iter()
            .all(|t| t.name != "Podcast One" && t.name != "Stream One"));
    }

    #[test]
    fn decodes_localhost_file_urls_with_percent_escapes() {
        let url = url::Url::parse("file://localhost/Z:/Music/iTunes/iTunes%20Media/Music/A/B.m4a")
            .unwrap();
        assert_eq!(
            url.to_file_path().unwrap(),
            PathBuf::from(r"Z:\Music\iTunes\iTunes Media\Music\A\B.m4a")
        );
    }

    #[test]
    fn keeps_only_regular_playlists() {
        let f = fixture("playlists");
        let lib = Library::load(&f.xml).unwrap();
        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].name, "ドライブ");
        assert_eq!(lib.playlists[0].pid, Pid(0xBBBBBBBBBBBBBBBB));
        assert_eq!(lib.playlists[0].track_ids, vec![1136, 1140, 1138]);
    }

    #[test]
    fn summary_counts_existing_supported_tracks() {
        let f = fixture("summary");
        let lib = Library::load(&f.xml).unwrap();
        let s = lib.summary();
        assert_eq!(s.songs, 1);
        assert_eq!(s.videos, 1);
        assert_eq!(s.unsupported, 1);
        assert_eq!(s.missing_files, 1);
        assert_eq!(s.playlists.len(), 1);
        assert_eq!(s.playlists[0].name, "ドライブ");
        assert_eq!(s.playlists[0].track_count, 2);
        assert_eq!(
            s.song_units.artists,
            vec![NameCount {
                name: "Artist A".into(),
                count: 1
            }]
        );
        assert_eq!(
            s.song_units.albums,
            vec![AlbumSummary {
                album: "Album A".into(),
                artist: "Album Artist A".into(),
                count: 1
            }]
        );
        assert_eq!(
            s.song_units.genres,
            vec![NameCount {
                name: "J-Pop".into(),
                count: 1
            }]
        );
        assert_eq!(
            s.video_units.artists,
            vec![NameCount {
                name: "Video Artist".into(),
                count: 1
            }]
        );
        assert_eq!(
            s.video_units.albums,
            vec![AlbumSummary {
                album: "Video Album".into(),
                artist: "Video Artist".into(),
                count: 1
            }]
        );
        assert_eq!(
            s.video_units.genres,
            vec![NameCount {
                name: "Action".into(),
                count: 1
            }]
        );
    }

    #[test]
    fn has_video_without_movie_flag_counts_as_video() {
        let f = fixture("has-video");
        let xml = fs::read_to_string(&f.xml)
            .unwrap()
            .replace("<key>Movie</key><true/>", "<key>Has Video</key><true/>");
        let alt = f.xml.with_file_name("HasVideo.xml");
        fs::write(&alt, xml).unwrap();
        let lib = Library::load(&alt).unwrap();
        let video = lib.tracks.iter().find(|t| t.name == "Video One").unwrap();
        assert_eq!(video.kind, TrackKind::Video);
    }

    #[test]
    fn targets_all_songs_and_all_videos_exclude_unsupported_and_missing() {
        let f = fixture("all");
        let lib = Library::load(&f.xml).unwrap();
        let songs = lib.targets(&songs_only());
        let names: Vec<&str> = songs.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Song One"]);
        assert_eq!(songs.playlists.len(), 1);
        assert_eq!(songs.playlists[0].track_ids, vec![1136]);

        let videos = lib.targets(&videos_only());
        let names: Vec<&str> = videos.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Video One"]);
        assert!(videos.playlists.is_empty());
    }

    #[test]
    fn targets_selected_playlists_only() {
        let f = fixture("selected");
        let lib = Library::load(&f.xml).unwrap();
        let rows = Selection {
            playlists: vec![Pid(0xBBBBBBBBBBBBBBBB)],
            ..Default::default()
        };
        let set = lib.targets(&SyncTarget {
            songs: KindTarget::Selected(rows),
            videos: KindTarget::Selected(Selection::default()),
        });
        let names: Vec<&str> = set.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Song One"]);
        assert_eq!(set.playlists.len(), 1);

        let none = lib.targets(&SyncTarget {
            songs: KindTarget::Selected(Selection {
                playlists: vec![Pid(1)],
                ..Default::default()
            }),
            videos: KindTarget::Selected(Selection::default()),
        });
        assert!(none.tracks.is_empty());
        assert!(none.playlists.is_empty());
    }

    #[test]
    fn targets_selected_artists_albums_and_genres() {
        let f = fixture("selected-units");
        let lib = Library::load(&f.xml).unwrap();
        let names = |sel: Selection| -> Vec<String> {
            lib.targets(&SyncTarget {
                songs: KindTarget::Selected(sel),
                videos: KindTarget::Selected(Selection::default()),
            })
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect()
        };
        assert_eq!(
            names(Selection {
                artists: vec!["Artist A".into()],
                ..Default::default()
            }),
            vec!["Song One"]
        );
        assert_eq!(
            names(Selection {
                albums: vec![AlbumKey {
                    album: "Album A".into(),
                    artist: "Album Artist A".into()
                }],
                ..Default::default()
            }),
            vec!["Song One"]
        );
        assert_eq!(
            names(Selection {
                genres: vec!["J-Pop".into()],
                ..Default::default()
            }),
            vec!["Song One"]
        );
        assert!(names(Selection {
            albums: vec![AlbumKey {
                album: "Album A".into(),
                artist: "Other Artist".into()
            }],
            ..Default::default()
        })
        .is_empty());
        assert_eq!(
            names(Selection {
                artists: vec!["Artist A".into()],
                genres: vec!["Rock".into()],
                ..Default::default()
            }),
            vec!["Song One"]
        );
        let videos = lib.targets(&SyncTarget {
            songs: KindTarget::Selected(Selection::default()),
            videos: KindTarget::Selected(Selection {
                artists: vec!["Video Artist".into()],
                ..Default::default()
            }),
        });
        let video_names: Vec<&str> = videos.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(video_names, vec!["Video One"]);
    }

    #[test]
    fn targets_filters_playlist_items_to_playable_and_dedupes_selection() {
        let f = fixture("bounds");
        let mut lib = Library::load(&f.xml).unwrap();
        lib.playlists[0].track_ids.extend([1142, 1146, 9999]);
        let target = SyncTarget {
            songs: KindTarget::Selected(Selection {
                playlists: vec![Pid(0xBBBBBBBBBBBBBBBB)],
                ..Default::default()
            }),
            videos: KindTarget::Selected(Selection::default()),
        };
        let set = lib.targets(&target);
        let names: Vec<&str> = set.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Song One"]);
        assert_eq!(set.playlists.len(), 1);
        assert_eq!(set.playlists[0].track_ids, vec![1136]);

        let all = lib.targets(&songs_only());
        assert_eq!(all.playlists.len(), 1);
        assert_eq!(all.playlists[0].track_ids, vec![1136]);

        let videos = lib.targets(&videos_only());
        assert!(videos.playlists.is_empty());

        let dup = lib.targets(&SyncTarget {
            songs: KindTarget::Selected(Selection {
                playlists: vec![Pid(0xBBBBBBBBBBBBBBBB), Pid(0xBBBBBBBBBBBBBBBB)],
                ..Default::default()
            }),
            videos: KindTarget::Selected(Selection::default()),
        });
        assert_eq!(dup.playlists.len(), 1);
        assert_eq!(dup.tracks.len(), 1);

        let empty = lib.targets(&SyncTarget::default());
        assert_eq!(empty.tracks.len(), 2);
        let empty = lib.targets(&SyncTarget {
            songs: KindTarget::Selected(Selection::default()),
            videos: KindTarget::Selected(Selection::default()),
        });
        assert!(empty.tracks.is_empty());
        assert!(empty.playlists.is_empty());
    }

    #[test]
    fn pid_round_trips_through_json_as_hex() {
        let big = Pid(0x889BB29DDF82383D);
        let json = serde_json::to_string(&big).unwrap();
        assert_eq!(json, "\"889BB29DDF82383D\"");
        assert_eq!(serde_json::from_str::<Pid>(&json).unwrap(), big);
        let max = Pid(u64::MAX);
        let json = serde_json::to_string(&max).unwrap();
        assert_eq!(json, "\"FFFFFFFFFFFFFFFF\"");
        assert_eq!(serde_json::from_str::<Pid>(&json).unwrap(), max);
    }

    #[test]
    fn missing_library_file_is_an_error() {
        let err = Library::load(Path::new("Z:/no/such/Library.xml")).unwrap_err();
        assert!(err.contains("can't read library"));
    }

    #[test]
    fn sync_target_serde_shape() {
        let t = SyncTarget {
            songs: KindTarget::Selected(Selection {
                playlists: vec![Pid(0xBBBBBBBBBBBBBBBB)],
                artists: vec!["Artist A".into()],
                albums: vec![AlbumKey {
                    album: "Album A".into(),
                    artist: "Artist A".into(),
                }],
                genres: vec!["J-Pop".into()],
            }),
            videos: KindTarget::All,
        };
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.starts_with("{\"songs\":{\"Selected\":"));
        assert_eq!(serde_json::from_str::<SyncTarget>(&json).unwrap(), t);
        let default: SyncTarget =
            serde_json::from_str(r#"{"songs":"All","videos":"All"}"#).unwrap();
        assert_eq!(default, SyncTarget::default());
        assert_eq!(
            serde_json::from_str::<SyncTarget>("\"All\"").unwrap(),
            SyncTarget::default()
        );
        assert_eq!(
            serde_json::from_str::<SyncTarget>("\"AllSongs\"").unwrap(),
            songs_only()
        );
        assert_eq!(
            serde_json::from_str::<SyncTarget>("\"AllVideos\"").unwrap(),
            videos_only()
        );
        let legacy_sel: SyncTarget =
            serde_json::from_str(r#"{"Selected":{"artists":["A"]}}"#).unwrap();
        match &legacy_sel.videos {
            KindTarget::Selected(v) => {
                assert_eq!(v.artists, vec!["A".to_string()]);
                assert!(v.playlists.is_empty());
            }
            _ => panic!("videos should be selected"),
        }
        assert_eq!(
            serde_json::from_str::<SyncTarget>(r#"{"Playlists":["BBBBBBBBBBBBBBBB"]}"#).unwrap(),
            SyncTarget {
                songs: KindTarget::Selected(Selection {
                    playlists: vec![Pid(0xBBBBBBBBBBBBBBBB)],
                    ..Default::default()
                }),
                videos: KindTarget::Selected(Selection::default()),
            }
        );
    }
}
