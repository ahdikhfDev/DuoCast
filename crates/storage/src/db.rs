//! SQLite schema, migrations and typed queries.
//!
//! The database is intentionally boring: local-only, single-writer, no media and
//! no secrets. WAL keeps reads responsive while the UI polls stats, and foreign
//! keys prevent orphaned scene items.

use rusqlite::{Connection, OptionalExtension, Row, params};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use duocast_core::layout::{CanvasSize, Fit, LayoutPreset};
use duocast_core::scene::{Rotation, Scene, SceneItem};

pub const LATEST_SCHEMA_VERSION: i64 = 1;

const MIGRATION_1: &str = r#"
CREATE TABLE IF NOT EXISTS profiles (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('host','agent')),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS scenes (
    id            TEXT PRIMARY KEY,
    profile_id    TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    layout_preset TEXT NOT NULL DEFAULT 'side-by-side',
    canvas_w      INTEGER NOT NULL DEFAULT 1920,
    canvas_h      INTEGER NOT NULL DEFAULT 1080,
    updated_at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_scenes_profile ON scenes(profile_id);

CREATE TABLE IF NOT EXISTS scene_items (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    scene_id  TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
    source_id TEXT NOT NULL,
    x         INTEGER NOT NULL,
    y         INTEGER NOT NULL,
    w         INTEGER NOT NULL,
    h         INTEGER NOT NULL,
    crop_l    REAL NOT NULL DEFAULT 0,
    crop_t    REAL NOT NULL DEFAULT 0,
    crop_r    REAL NOT NULL DEFAULT 0,
    crop_b    REAL NOT NULL DEFAULT 0,
    fit       TEXT NOT NULL DEFAULT 'contain',
    z         INTEGER NOT NULL DEFAULT 0,
    rotation  TEXT NOT NULL DEFAULT '0'
);
CREATE INDEX IF NOT EXISTS idx_scene_items_scene ON scene_items(scene_id, z);

CREATE TABLE IF NOT EXISTS sources (
    id              TEXT PRIMARY KEY,
    profile_id      TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL,
    name            TEXT NOT NULL,
    monitor_id      TEXT,
    audio_device_id TEXT,
    config_json     TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS destinations (
    id         TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    platform   TEXT NOT NULL,
    rtmp_url   TEXT NOT NULL,
    enabled    INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_destinations_profile ON destinations(profile_id);

CREATE TABLE IF NOT EXISTS devices (
    id          TEXT PRIMARY KEY,
    device_id   TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    platform    TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    trusted_at  INTEGER,
    last_seen_at INTEGER
);

CREATE TABLE IF NOT EXISTS sessions (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    profile_id     TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    started_at     INTEGER NOT NULL,
    ended_at       INTEGER,
    duration_s     INTEGER NOT NULL DEFAULT 0,
    avg_fps        REAL NOT NULL DEFAULT 0,
    avg_bitrate    INTEGER NOT NULL DEFAULT 0,
    dropped_frames INTEGER NOT NULL DEFAULT 0,
    output_errors  INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_sessions_profile ON sessions(profile_id, started_at DESC);

CREATE TABLE IF NOT EXISTS session_events (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    ts         INTEGER NOT NULL,
    level      TEXT NOT NULL,
    code       TEXT NOT NULL,
    message    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_session_events_session ON session_events(session_id, ts);

CREATE TABLE IF NOT EXISTS settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS schema_migrations (
    version    INTEGER PRIMARY KEY,
    applied_at INTEGER NOT NULL
);
"#;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("file: {0}")]
    Io(#[from] std::io::Error),
    #[error("data tidak valid: {0}")]
    InvalidData(String),
    #[error("tidak ditemukan: {0}")]
    NotFound(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub mode: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneSummary {
    pub id: String,
    pub name: String,
    pub preset: LayoutPreset,
    pub canvas: CanvasSize,
    pub item_count: usize,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub id: String,
    pub profile_id: String,
    pub name: String,
    pub platform: String,
    /// RTMP URL *without* the stream key. The key lives in the OS keychain.
    pub rtmp_url: String,
    pub enabled: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionRecord {
    pub id: i64,
    pub profile_id: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_s: i64,
    pub avg_fps: f32,
    pub avg_bitrate: u32,
    pub dropped_frames: u64,
    pub output_errors: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEvent {
    pub id: i64,
    pub ts: i64,
    pub level: String,
    pub code: String,
    pub message: String,
}

pub struct Database {
    conn: Connection,
    path: Option<PathBuf>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        backup_before_migration(path)?;

        let conn = Connection::open(path)?;
        configure(&conn)?;
        let mut db = Self {
            conn,
            path: Some(path.to_path_buf()),
        };
        db.migrate()?;
        db.ensure_default_profile()?;
        restrict_file(path)?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        configure(&conn)?;
        let mut db = Self { conn, path: None };
        db.migrate()?;
        db.ensure_default_profile()?;
        Ok(db)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn schema_version(&self) -> Result<i64, StorageError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }

    pub fn migrate(&mut self) -> Result<(), StorageError> {
        let current = self.schema_version()?;
        if current >= LATEST_SCHEMA_VERSION {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        if current < 1 {
            tx.execute_batch(MIGRATION_1)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) VALUES (1, ?1)",
                params![now()],
            )?;
        }
        tx.pragma_update(None, "user_version", LATEST_SCHEMA_VERSION)?;
        tx.commit()?;
        tracing::info!(
            from = current,
            to = LATEST_SCHEMA_VERSION,
            "database migrated"
        );
        Ok(())
    }

    pub fn ensure_default_profile(&mut self) -> Result<(), StorageError> {
        let timestamp = now();
        self.conn.execute(
            "INSERT OR IGNORE INTO profiles(id, name, mode, created_at, updated_at)
             VALUES ('default', 'Profil utama', 'host', ?1, ?1)",
            params![timestamp],
        )?;

        let scene_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM scenes WHERE profile_id = 'default'",
            [],
            |row| row.get(0),
        )?;
        if scene_count == 0 {
            let scene = Scene::default();
            self.save_scene("default", &scene)?;
        }
        Ok(())
    }

    pub fn list_profiles(&self) -> Result<Vec<Profile>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, mode, created_at, updated_at FROM profiles ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Profile {
                id: row.get(0)?,
                name: row.get(1)?,
                mode: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;
        collect(rows)
    }

    pub fn list_scenes(&self, profile_id: &str) -> Result<Vec<SceneSummary>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.name, s.layout_preset, s.canvas_w, s.canvas_h,
                    (SELECT COUNT(*) FROM scene_items i WHERE i.scene_id = s.id),
                    s.updated_at
             FROM scenes s WHERE s.profile_id = ?1 ORDER BY s.updated_at DESC, s.name",
        )?;
        let rows = stmt.query_map(params![profile_id], |row| {
            let preset: String = row.get(2)?;
            Ok(SceneSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                preset: LayoutPreset::from_slug(&preset).unwrap_or(LayoutPreset::Custom),
                canvas: CanvasSize::new(row.get(3)?, row.get(4)?),
                item_count: row.get::<_, i64>(5)? as usize,
                updated_at: row.get(6)?,
            })
        })?;
        collect(rows)
    }

    pub fn save_scene(&mut self, profile_id: &str, scene: &Scene) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO scenes(id, profile_id, name, layout_preset, canvas_w, canvas_h, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                profile_id = excluded.profile_id,
                name = excluded.name,
                layout_preset = excluded.layout_preset,
                canvas_w = excluded.canvas_w,
                canvas_h = excluded.canvas_h,
                updated_at = excluded.updated_at",
            params![
                scene.id,
                profile_id,
                scene.name,
                scene.preset.slug(),
                scene.canvas.width,
                scene.canvas.height,
                now()
            ],
        )?;
        tx.execute(
            "DELETE FROM scene_items WHERE scene_id = ?1",
            params![scene.id],
        )?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO scene_items(scene_id, source_id, x, y, w, h, crop_l, crop_t, crop_r, crop_b, fit, z, rotation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            for item in &scene.items {
                insert.execute(params![
                    scene.id,
                    item.source_id,
                    item.x,
                    item.y,
                    item.w,
                    item.h,
                    item.crop.left,
                    item.crop.top,
                    item.crop.right,
                    item.crop.bottom,
                    fit_slug(item.fit),
                    item.z,
                    item.rotation.degrees().to_string(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_scene(&self, scene_id: &str) -> Result<Option<Scene>, StorageError> {
        let scene = self
            .conn
            .query_row(
                "SELECT id, name, layout_preset, canvas_w, canvas_h FROM scenes WHERE id = ?1",
                params![scene_id],
                |row| {
                    let preset: String = row.get(2)?;
                    Ok(Scene {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        preset: LayoutPreset::from_slug(&preset).unwrap_or(LayoutPreset::Custom),
                        canvas: CanvasSize::new(row.get(3)?, row.get(4)?),
                        items: Vec::new(),
                    })
                },
            )
            .optional()?;

        let Some(mut scene) = scene else {
            return Ok(None);
        };

        let mut stmt = self.conn.prepare(
            "SELECT source_id, x, y, w, h, crop_l, crop_t, crop_r, crop_b, fit, z, rotation
             FROM scene_items WHERE scene_id = ?1 ORDER BY z, id",
        )?;
        let rows = stmt.query_map(params![scene_id], |row| {
            Ok(SceneItem {
                source_id: row.get(0)?,
                x: row.get(1)?,
                y: row.get(2)?,
                w: row.get(3)?,
                h: row.get(4)?,
                crop: duocast_core::layout::Crop {
                    left: row.get(5)?,
                    top: row.get(6)?,
                    right: row.get(7)?,
                    bottom: row.get(8)?,
                },
                fit: parse_fit(row.get::<_, String>(9)?),
                z: row.get(10)?,
                rotation: parse_rotation(row.get::<_, String>(11)?),
                opacity: 1.0,
            })
        })?;
        scene.items = collect(rows)?;
        Ok(Some(scene))
    }

    pub fn delete_scene(&mut self, scene_id: &str) -> Result<bool, StorageError> {
        Ok(self
            .conn
            .execute("DELETE FROM scenes WHERE id = ?1", params![scene_id])?
            > 0)
    }

    pub fn list_destinations(&self, profile_id: &str) -> Result<Vec<Destination>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, profile_id, name, platform, rtmp_url, enabled, created_at
             FROM destinations WHERE profile_id = ?1 ORDER BY created_at",
        )?;
        let rows = stmt.query_map(params![profile_id], |row| {
            Ok(Destination {
                id: row.get(0)?,
                profile_id: row.get(1)?,
                name: row.get(2)?,
                platform: row.get(3)?,
                rtmp_url: row.get(4)?,
                enabled: row.get::<_, i64>(5)? != 0,
                created_at: row.get(6)?,
            })
        })?;
        collect(rows)
    }

    pub fn upsert_destination(&mut self, destination: &Destination) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO destinations(id, profile_id, name, platform, rtmp_url, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                platform = excluded.platform,
                rtmp_url = excluded.rtmp_url,
                enabled = excluded.enabled",
            params![
                destination.id,
                destination.profile_id,
                destination.name,
                destination.platform,
                destination.rtmp_url,
                destination.enabled as i64,
                destination.created_at
            ],
        )?;
        Ok(())
    }

    pub fn delete_destination(&mut self, destination_id: &str) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM destinations WHERE id = ?1",
            params![destination_id],
        )? > 0)
    }

    /// Certificate fingerprint pinned for a Host address, if previously
    /// approved.
    pub fn trusted_fingerprint(&self, device_id: &str) -> Result<Option<String>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT fingerprint FROM devices WHERE device_id = ?1")?;
        let mut rows = stmt.query(params![device_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    /// Record or refresh a trusted Host certificate after approval.
    pub fn trust_device(
        &mut self,
        device_id: &str,
        name: &str,
        platform: &str,
        fingerprint: &str,
    ) -> Result<(), StorageError> {
        let timestamp = now();
        self.conn.execute(
            "INSERT INTO devices(id, device_id, name, platform, fingerprint, trusted_at, last_seen_at)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT(device_id) DO UPDATE SET
                name = excluded.name,
                platform = excluded.platform,
                fingerprint = excluded.fingerprint,
                trusted_at = excluded.trusted_at,
                last_seen_at = excluded.last_seen_at",
            params![device_id, name, platform, fingerprint, timestamp],
        )?;
        Ok(())
    }

    pub fn start_session(&mut self, profile_id: &str) -> Result<i64, StorageError> {
        let timestamp = now();
        self.conn.execute(
            "INSERT INTO sessions(profile_id, started_at) VALUES (?1, ?2)",
            params![profile_id, timestamp],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn finish_session(
        &mut self,
        session_id: i64,
        duration_s: i64,
        avg_fps: f32,
        avg_bitrate: u32,
        dropped_frames: u64,
        output_errors: u32,
    ) -> Result<(), StorageError> {
        let changed = self.conn.execute(
            "UPDATE sessions SET ended_at = ?2, duration_s = ?3, avg_fps = ?4,
                avg_bitrate = ?5, dropped_frames = ?6, output_errors = ?7
             WHERE id = ?1",
            params![
                session_id,
                now(),
                duration_s.max(0),
                avg_fps.max(0.0),
                avg_bitrate,
                dropped_frames as i64,
                output_errors
            ],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("session {session_id}")));
        }
        Ok(())
    }

    pub fn recent_sessions(&self, limit: usize) -> Result<Vec<SessionRecord>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, profile_id, started_at, ended_at, duration_s, avg_fps, avg_bitrate,
                    dropped_frames, output_errors
             FROM sessions ORDER BY started_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok(SessionRecord {
                id: row.get(0)?,
                profile_id: row.get(1)?,
                started_at: row.get(2)?,
                ended_at: row.get(3)?,
                duration_s: row.get(4)?,
                avg_fps: row.get(5)?,
                avg_bitrate: row.get(6)?,
                dropped_frames: row.get::<_, i64>(7)? as u64,
                output_errors: row.get::<_, i64>(8)? as u32,
            })
        })?;
        collect(rows)
    }

    pub fn log_event(
        &mut self,
        session_id: i64,
        level: &str,
        code: &str,
        message: &str,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO session_events(session_id, ts, level, code, message)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, now(), level, code, message],
        )?;
        Ok(())
    }

    pub fn recent_events(
        &self,
        session_id: i64,
        limit: usize,
    ) -> Result<Vec<SessionEvent>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ts, level, code, message FROM session_events
             WHERE session_id = ?1 ORDER BY ts DESC, id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![session_id, limit as i64], |row| {
            Ok(SessionEvent {
                id: row.get(0)?,
                ts: row.get(1)?,
                level: row.get(2)?,
                code: row.get(3)?,
                message: row.get(4)?,
            })
        })?;
        collect(rows)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO settings(key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now()],
        )?;
        Ok(())
    }

    pub fn count_scenes(&self) -> Result<usize, StorageError> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM scenes", [], |row| row.get(0))?;
        Ok(count as usize)
    }

    pub fn check_integrity(&self) -> Result<bool, StorageError> {
        let result: String = self
            .conn
            .query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        Ok(result == "ok")
    }
}

fn configure(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

fn backup_before_migration(path: &Path) -> Result<(), StorageError> {
    if !path.exists() {
        return Ok(());
    }
    let Ok(readonly) =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Ok(());
    };
    let version: i64 = readonly
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap_or(0);
    drop(readonly);
    if version > 0 && version < LATEST_SCHEMA_VERSION {
        let backup = path.with_extension(format!("backup-v{version}.db"));
        std::fs::copy(path, backup)?;
        tracing::warn!(
            from = version,
            to = LATEST_SCHEMA_VERSION,
            "database backup created before migration"
        );
    }
    Ok(())
}

fn restrict_file(path: &Path) -> Result<(), StorageError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn collect<T>(
    rows: rusqlite::MappedRows<'_, impl FnMut(&Row<'_>) -> rusqlite::Result<T>>,
) -> Result<Vec<T>, StorageError> {
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn fit_slug(fit: Fit) -> &'static str {
    match fit {
        Fit::Contain => "contain",
        Fit::Cover => "cover",
    }
}

fn parse_fit(value: String) -> Fit {
    if value == "cover" {
        Fit::Cover
    } else {
        Fit::Contain
    }
}

fn parse_rotation(value: String) -> Rotation {
    match value.as_str() {
        "90" => Rotation::Deg90,
        "180" => Rotation::Deg180,
        "270" => Rotation::Deg270,
        _ => Rotation::Deg0,
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use duocast_core::layout::{Crop, Fit};
    use duocast_core::scene::HOST_SOURCE_ID;

    #[test]
    fn fresh_database_has_schema_profile_and_scene() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
        assert!(db.check_integrity().unwrap());
        assert_eq!(db.list_profiles().unwrap().len(), 1);
        let scenes = db.list_scenes("default").unwrap();
        assert_eq!(scenes.len(), 1);
        assert_eq!(scenes[0].preset, LayoutPreset::SideBySide);
        assert_eq!(scenes[0].item_count, 2);
    }

    #[test]
    fn scene_round_trip_preserves_geometry_and_settings() {
        let mut db = Database::open_in_memory().unwrap();
        let mut scene = Scene {
            name: "Demo malam".into(),
            ..Scene::default()
        };
        scene.apply_preset(LayoutPreset::Pip);
        scene.items[0].crop = Crop {
            left: 0.1,
            top: 0.05,
            right: 0.1,
            bottom: 0.05,
        };
        scene.items[0].fit = Fit::Cover;
        scene.items[0].move_by(16, 8, scene.canvas, true);
        scene.items[1].rotation = Rotation::Deg90;
        scene.normalize_z();
        db.save_scene("default", &scene).unwrap();

        let loaded = db.load_scene(&scene.id).unwrap().expect("scene");
        assert_eq!(loaded, scene);
        assert_eq!(db.list_scenes("default").unwrap()[0].name, "Demo malam");
    }

    #[test]
    fn saving_a_scene_replaces_items_without_duplicates() {
        let mut db = Database::open_in_memory().unwrap();
        let mut scene = Scene::default();
        db.save_scene("default", &scene).unwrap();
        scene.items.pop();
        db.save_scene("default", &scene).unwrap();
        let loaded = db.load_scene(&scene.id).unwrap().unwrap();
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items[0].source_id, HOST_SOURCE_ID);
    }

    #[test]
    fn destinations_are_crud_and_never_include_a_secret_column() {
        let mut db = Database::open_in_memory().unwrap();
        let destination = Destination {
            id: "yt".into(),
            profile_id: "default".into(),
            name: "YouTube".into(),
            platform: "youtube".into(),
            rtmp_url: "rtmp://a.rtmp.youtube.com/live2".into(),
            enabled: true,
            created_at: now(),
        };
        db.upsert_destination(&destination).unwrap();
        let listed = db.list_destinations("default").unwrap();
        assert_eq!(listed, vec![destination.clone()]);

        let mut update = destination.clone();
        update.enabled = false;
        update.name = "YouTube utama".into();
        db.upsert_destination(&update).unwrap();
        assert_eq!(db.list_destinations("default").unwrap()[0], update);

        assert!(db.delete_destination("yt").unwrap());
        assert!(!db.delete_destination("yt").unwrap());
        assert!(db.list_destinations("default").unwrap().is_empty());

        let columns: Vec<String> = db
            .conn
            .prepare("PRAGMA table_info(destinations)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            !columns
                .iter()
                .any(|c| c.contains("key") || c.contains("secret"))
        );
    }

    #[test]
    fn trusted_device_fingerprint_round_trips() {
        let mut db = Database::open_in_memory().unwrap();
        assert_eq!(db.trusted_fingerprint("192.168.1.10:47800").unwrap(), None);
        db.trust_device("192.168.1.10:47800", "Studio-PC", "windows", "aaaa")
            .unwrap();
        assert_eq!(
            db.trusted_fingerprint("192.168.1.10:47800")
                .unwrap()
                .as_deref(),
            Some("aaaa")
        );
        db.trust_device("192.168.1.10:47800", "Studio-PC", "windows", "bbbb")
            .unwrap();
        assert_eq!(
            db.trusted_fingerprint("192.168.1.10:47800")
                .unwrap()
                .as_deref(),
            Some("bbbb")
        );
    }

    #[test]
    fn sessions_and_events_round_trip() {
        let mut db = Database::open_in_memory().unwrap();
        let id = db.start_session("default").unwrap();
        assert!(id > 0);
        db.log_event(id, "warn", "OUTPUT_DISCONNECTED", "Twitch putus")
            .unwrap();
        db.finish_session(id, 90, 59.8, 6_000, 3, 1).unwrap();
        let sessions = db.recent_sessions(5).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].duration_s, 90);
        assert_eq!(sessions[0].output_errors, 1);
        let events = db.recent_events(id, 5).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].code, "OUTPUT_DISCONNECTED");
    }

    #[test]
    fn settings_overwrite_and_survive() {
        let mut db = Database::open_in_memory().unwrap();
        assert_eq!(db.get_setting("onboarded").unwrap(), None);
        db.set_setting("onboarded", "true").unwrap();
        db.set_setting("onboarded", "false").unwrap();
        assert_eq!(
            db.get_setting("onboarded").unwrap().as_deref(),
            Some("false")
        );
    }

    #[test]
    fn migrations_are_idempotent() {
        let mut db = Database::open_in_memory().unwrap();
        db.migrate().unwrap();
        db.migrate().unwrap();
        assert_eq!(db.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn deleting_scene_cascades_items() {
        let mut db = Database::open_in_memory().unwrap();
        assert!(db.delete_scene("default").unwrap());
        let orphan: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM scene_items", [], |row| row.get(0))
            .unwrap();
        assert_eq!(orphan, 0);
    }

    #[test]
    fn file_database_reopens_with_same_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("duocast.db");
        {
            let mut db = Database::open(&path).unwrap();
            db.set_setting("persist", "yes").unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(db.get_setting("persist").unwrap().as_deref(), Some("yes"));
        assert_eq!(db.list_scenes("default").unwrap().len(), 1);
    }
}
