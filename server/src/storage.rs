//! SQLite storage. Timestamps are wall-clock epoch seconds.
//!
//! Every method is one short synchronous query. After `open`, a storage error is a bug and panics.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, Params, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::BoxErr;
use crate::wire::{PushSub, SetSettings, Settings, UpdateDevice, ViewName};

/// Applied in order; `PRAGMA user_version` counts the ones done. Append, never edit.
pub const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE kv (
        key TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL
    );
    CREATE TABLE gm_pin (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        hash TEXT NOT NULL
    );
    CREATE TABLE gm_sessions (
        id TEXT PRIMARY KEY NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        expires_at REAL NOT NULL,
        last_seen_at REAL NOT NULL,
        address TEXT NOT NULL,
        user_agent TEXT NOT NULL
    );
    CREATE TABLE devices (
        id TEXT PRIMARY KEY NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        name TEXT NOT NULL,
        view TEXT NOT NULL,
        max_fps INTEGER NOT NULL,
        low_motion INTEGER NOT NULL,
        created_at REAL NOT NULL,
        last_seen_at REAL NOT NULL,
        address TEXT,
        approved_address TEXT
    );
    CREATE TABLE phones (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL,
        manual INTEGER NOT NULL
    );
    CREATE TABLE slots (
        slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 1 AND 4),
        phone_id TEXT,
        room TEXT NOT NULL DEFAULT ''
    );
    INSERT INTO slots (slot) VALUES (1), (2), (3), (4);
    -- A row means the torch was left on. Apart from phones, so forgetting a phone keeps it.
    CREATE TABLE torches_on (
        phone_id TEXT PRIMARY KEY NOT NULL
    );
",
    "
    -- The sessions of the players. Everything else about them is in the game.
    CREATE TABLE players (
        id TEXT PRIMARY KEY NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        short_code TEXT NOT NULL UNIQUE
    );
    CREATE TABLE push_subs (
        player_id TEXT PRIMARY KEY NOT NULL,
        endpoint TEXT NOT NULL,
        p256dh TEXT NOT NULL,
        auth TEXT NOT NULL
    );
",
];

const SETTINGS_KEY: &str = "settings";

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceRow {
    pub id: String,
    pub token_hash: String,
    pub name: String,
    pub view: ViewName,
    pub max_fps: u8,
    pub low_motion: bool,
    pub created_at: f64,
    pub last_seen_at: f64,
    /// Where it last connected from.
    pub address: Option<String>,
    /// Where it was when the GM approved it.
    pub approved_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhoneRow {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub manual: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotRow {
    pub slot: u8,
    pub phone_id: Option<String>,
    pub room: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GmSessionRow {
    pub id: String,
    pub token_hash: String,
    pub expires_at: f64,
    pub last_seen_at: f64,
    pub address: String,
    pub user_agent: String,
}

pub struct Storage {
    db: Mutex<Connection>,
}

impl Storage {
    /// Opens or creates the database (its folder must exist) and applies missing migrations.
    pub fn open(path: &Path) -> Result<Storage, BoxErr> {
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // A save under the game's lock must not wait for the disk; WAL keeps the file intact.
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let done: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let missing = usize::try_from(done)
            .ok()
            .and_then(|done| MIGRATIONS.get(done..))
            .ok_or("the database was written by a newer version of aui-server")?;
        for (version, sql) in (done + 1..).zip(missing) {
            let tx = db.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
            tx.commit()?;
        }
        Ok(Storage { db: Mutex::new(db) })
    }

    // ------------------------------------------------------------ settings and JSON values

    pub fn get_settings(&self) -> Settings {
        read_settings(&self.db())
    }

    /// A `None` field keeps its value. Returns the settings after the change.
    pub fn update_settings(&self, patch: &SetSettings) -> Settings {
        let db = self.db();
        let settings = patched(read_settings(&db), patch);
        write_json(&db, SETTINGS_KEY, &settings);
        settings
    }

    pub fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        read_json(&self.db(), key)
    }

    /// Like `get_json`, for a value that may have been saved by an older build.
    pub fn try_get_json<T: DeserializeOwned>(&self, key: &str) -> serde_json::Result<Option<T>> {
        let text = read_text(&self.db(), key);
        text.map(|text| serde_json::from_str(&text)).transpose()
    }

    pub fn set_json<T: Serialize>(&self, key: &str, value: &T) {
        write_json(&self.db(), key, value);
    }

    /// The value as it is, also when it cannot be read.
    pub fn copy_json(&self, from: &str, to: &str) {
        let sql = "REPLACE INTO kv (key, value) SELECT ?2, value FROM kv WHERE key = ?1";
        self.run(sql, [from, to]);
    }

    // ------------------------------------------------------------ GM PIN and sessions

    pub fn get_pin_hash(&self) -> Option<String> {
        let sql = "SELECT hash FROM gm_pin";
        must(self.db().query_row(sql, [], |row| row.get(0)).optional())
    }

    /// False when a PIN exists already; that one stays.
    pub fn set_pin_hash_if_absent(&self, h: &str) -> bool {
        self.run(
            "INSERT OR IGNORE INTO gm_pin (id, hash) VALUES (1, ?1)",
            [h],
        ) == 1
    }

    pub fn set_pin_hash(&self, h: &str) {
        self.run("REPLACE INTO gm_pin (id, hash) VALUES (1, ?1)", [h]);
    }

    pub fn add_gm_session(&self, row: &GmSessionRow) {
        self.run(
            "INSERT INTO gm_sessions (id, token_hash, expires_at, last_seen_at, address, user_agent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                row.id,
                row.token_hash,
                row.expires_at,
                row.last_seen_at,
                row.address,
                row.user_agent
            ],
        );
    }

    /// `None` when unknown or expired.
    pub fn gm_session(&self, token_hash: &str, now: f64) -> Option<GmSessionRow> {
        let sql = "SELECT * FROM gm_sessions WHERE token_hash = ?1 AND expires_at > ?2";
        self.rows(sql, params![token_hash, now], gm_session_row)
            .pop()
    }

    pub fn touch_gm_session(&self, id: &str, now: f64) {
        self.run(
            "UPDATE gm_sessions SET last_seen_at = ?2 WHERE id = ?1",
            params![id, now],
        );
    }

    /// The sessions that have not expired, oldest first.
    pub fn list_gm_sessions(&self, now: f64) -> Vec<GmSessionRow> {
        let sql = "SELECT * FROM gm_sessions WHERE expires_at > ?1 ORDER BY rowid";
        self.rows(sql, [now], gm_session_row)
    }

    pub fn delete_gm_session(&self, id: &str) {
        self.run("DELETE FROM gm_sessions WHERE id = ?1", [id]);
    }

    pub fn delete_expired_gm_sessions(&self, now: f64) {
        self.run("DELETE FROM gm_sessions WHERE expires_at <= ?1", [now]);
    }

    /// Returns the ids of the deleted sessions.
    pub fn delete_gm_sessions_except(&self, id: &str) -> Vec<String> {
        let sql = "DELETE FROM gm_sessions WHERE id <> ?1 RETURNING id";
        self.rows(sql, [id], |row| row.get(0))
    }

    // ------------------------------------------------------------ devices

    pub fn add_device(&self, row: &DeviceRow) {
        self.run(
            "INSERT INTO devices (id, token_hash, name, view, max_fps, low_motion, created_at,
                                  last_seen_at, address, approved_address)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                row.id,
                row.token_hash,
                row.name,
                view_to_text(row.view),
                row.max_fps,
                row.low_motion,
                row.created_at,
                row.last_seen_at,
                row.address,
                row.approved_address
            ],
        );
    }

    pub fn device(&self, id: &str) -> Option<DeviceRow> {
        self.rows("SELECT * FROM devices WHERE id = ?1", [id], device_row)
            .pop()
    }

    pub fn device_by_token_hash(&self, h: &str) -> Option<DeviceRow> {
        let sql = "SELECT * FROM devices WHERE token_hash = ?1";
        self.rows(sql, [h], device_row).pop()
    }

    /// Changes device `id` (`patch.device_id` is not read); a `None` field keeps its value.
    /// Returns the device after the change, or `None` when it is unknown.
    pub fn update_device(&self, id: &str, patch: &UpdateDevice) -> Option<DeviceRow> {
        self.rows(
            "UPDATE devices SET name = COALESCE(?2, name), view = COALESCE(?3, view),
                 max_fps = COALESCE(?4, max_fps), low_motion = COALESCE(?5, low_motion)
             WHERE id = ?1 RETURNING *",
            params![
                id,
                patch.name,
                patch.view.map(view_to_text),
                patch.max_fps.map(u8::from),
                patch.low_motion
            ],
            device_row,
        )
        .pop()
    }

    pub fn touch_device(&self, id: &str, now: f64, address: &str) {
        self.run(
            "UPDATE devices SET last_seen_at = ?2, address = ?3 WHERE id = ?1",
            params![id, now, address],
        );
    }

    pub fn delete_device(&self, id: &str) {
        self.run("DELETE FROM devices WHERE id = ?1", [id]);
    }

    /// Oldest first.
    pub fn list_devices(&self) -> Vec<DeviceRow> {
        self.rows("SELECT * FROM devices ORDER BY rowid", [], device_row)
    }

    // ------------------------------------------------------------ player sessions

    /// False when another player has the same id, token or short code; then nothing changes.
    pub fn add_player(&self, id: &str, token_hash: &str, short_code: &str) -> bool {
        self.run(
            "INSERT OR IGNORE INTO players (id, token_hash, short_code) VALUES (?1, ?2, ?3)",
            [id, token_hash, short_code],
        ) == 1
    }

    /// The id of the player with this cookie.
    pub fn player_by_token_hash(&self, h: &str) -> Option<String> {
        let sql = "SELECT id FROM players WHERE token_hash = ?1";
        self.rows(sql, [h], |row| row.get(0)).pop()
    }

    /// The player with this short code gets a new token; the old one is dead. Returns their id.
    pub fn relink_player(&self, short_code: &str, token_hash: &str) -> Option<String> {
        let sql = "UPDATE players SET token_hash = ?2 WHERE short_code = ?1 RETURNING id";
        self.rows(sql, [short_code, token_hash], |row| row.get(0))
            .pop()
    }

    /// The session and the push subscription.
    pub fn delete_player(&self, id: &str) {
        // First, so that no subscription is ever left without a session.
        self.delete_push_sub(id);
        self.run("DELETE FROM players WHERE id = ?1", [id]);
    }

    /// The ids of all players who have a session.
    pub fn list_players(&self) -> Vec<String> {
        self.rows("SELECT id FROM players", [], |row| row.get(0))
    }

    /// The push subscription of a player, in place of the one before. False when `token_hash` is not
    /// the player's session any more; then nothing changes.
    pub fn save_push_sub(&self, player: &str, token_hash: &str, sub: &PushSub) -> bool {
        self.run(
            "REPLACE INTO push_subs (player_id, endpoint, p256dh, auth)
             SELECT id, ?3, ?4, ?5 FROM players WHERE id = ?1 AND token_hash = ?2",
            [player, token_hash, &sub.endpoint, &sub.p256dh, &sub.auth],
        ) == 1
    }

    pub fn push_sub(&self, player: &str) -> Option<PushSub> {
        let sql = "SELECT * FROM push_subs WHERE player_id = ?1";
        let sub = |row: &Row| {
            Ok(PushSub {
                endpoint: row.get("endpoint")?,
                p256dh: row.get("p256dh")?,
                auth: row.get("auth")?,
            })
        };
        self.rows(sql, [player], sub).pop()
    }

    pub fn delete_push_sub(&self, player: &str) {
        self.run("DELETE FROM push_subs WHERE player_id = ?1", [player]);
    }

    /// Whoever had it: a player may have another one by now, which stays.
    pub fn delete_push_endpoint(&self, endpoint: &str) {
        self.run("DELETE FROM push_subs WHERE endpoint = ?1", [endpoint]);
    }

    // ------------------------------------------------------------ camera slots, phones, torches

    /// Always slots 1 to 4, in order.
    pub fn list_slots(&self) -> Vec<SlotRow> {
        self.rows("SELECT * FROM slots ORDER BY slot", [], |row| {
            Ok(SlotRow {
                slot: row.get("slot")?,
                phone_id: row.get("phone_id")?,
                room: row.get("room")?,
            })
        })
    }

    pub fn save_slot(&self, slot: u8, phone_id: Option<&str>, room: &str) {
        let changed = self.run(
            "UPDATE slots SET phone_id = ?2, room = ?3 WHERE slot = ?1",
            params![slot, phone_id, room],
        );
        assert_eq!(changed, 1, "storage: there is no slot {slot}");
    }

    /// In the order they were first saved.
    pub fn list_phones(&self) -> Vec<PhoneRow> {
        self.rows("SELECT * FROM phones ORDER BY rowid", [], |row| {
            Ok(PhoneRow {
                id: row.get("id")?,
                name: row.get("name")?,
                host: row.get("host")?,
                port: row.get("port")?,
                manual: row.get("manual")?,
            })
        })
    }

    pub fn upsert_phone(&self, row: &PhoneRow) {
        self.run(
            "INSERT INTO phones (id, name, host, port, manual) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, host = excluded.host,
                 port = excluded.port, manual = excluded.manual",
            params![row.id, row.name, row.host, row.port, row.manual],
        );
    }

    /// Does not empty a slot that still holds the phone.
    pub fn delete_phone(&self, id: &str) {
        self.run("DELETE FROM phones WHERE id = ?1", [id]);
    }

    pub fn get_torch_on(&self, phone_id: &str) -> bool {
        let sql = "SELECT EXISTS (SELECT 1 FROM torches_on WHERE phone_id = ?1)";
        must(self.db().query_row(sql, [phone_id], |row| row.get(0)))
    }

    pub fn set_torch_on(&self, phone_id: &str, on: bool) {
        let sql = if on {
            "INSERT OR IGNORE INTO torches_on (phone_id) VALUES (?1)"
        } else {
            "DELETE FROM torches_on WHERE phone_id = ?1"
        };
        self.run(sql, [phone_id]);
    }

    // ------------------------------------------------------------ helpers

    fn db(&self) -> MutexGuard<'_, Connection> {
        // Each method changes the database in one statement, or in an order that may stop half way,
        // so a panic does no harm.
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs one statement and returns how many rows it changed.
    #[track_caller]
    fn run(&self, sql: &str, params: impl Params) -> usize {
        must(self.db().execute(sql, params))
    }

    #[track_caller]
    fn rows<T>(
        &self,
        sql: &str,
        params: impl Params,
        map: impl FnMut(&Row) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let db = self.db();
        let mut statement = must(db.prepare(sql));
        let rows = must(statement.query_map(params, map));
        must(rows.collect())
    }
}

#[track_caller]
fn must<T>(result: rusqlite::Result<T>) -> T {
    result.unwrap_or_else(|error| panic!("storage: {error}"))
}

fn read_text(db: &Connection, key: &str) -> Option<String> {
    let sql = "SELECT value FROM kv WHERE key = ?1";
    must(db.query_row(sql, [key], |row| row.get(0)).optional())
}

fn read_json<T: DeserializeOwned>(db: &Connection, key: &str) -> Option<T> {
    read_text(db, key).map(|text| {
        serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("storage: the value of \"{key}\" is not valid: {error}"))
    })
}

fn write_json(db: &Connection, key: &str, value: &impl Serialize) {
    let text = serde_json::to_string(value)
        .unwrap_or_else(|error| panic!("storage: \"{key}\" cannot be saved as JSON: {error}"));
    must(db.execute("REPLACE INTO kv (key, value) VALUES (?1, ?2)", [key, &text]));
}

/// Read as a patch over the defaults, so settings saved before a field existed still load.
fn read_settings(db: &Connection) -> Settings {
    match read_json(db, SETTINGS_KEY) {
        Some(saved) => patched(Settings::default(), &saved),
        None => Settings::default(),
    }
}

fn patched(settings: Settings, patch: &SetSettings) -> Settings {
    Settings {
        lang: patch.lang.unwrap_or(settings.lang),
        volume: patch.volume.unwrap_or(settings.volume),
        cams_enabled: patch.cams_enabled.unwrap_or(settings.cams_enabled),
        torch_blink: patch.torch_blink.unwrap_or(settings.torch_blink),
    }
}

fn gm_session_row(row: &Row) -> rusqlite::Result<GmSessionRow> {
    Ok(GmSessionRow {
        id: row.get("id")?,
        token_hash: row.get("token_hash")?,
        expires_at: row.get("expires_at")?,
        last_seen_at: row.get("last_seen_at")?,
        address: row.get("address")?,
        user_agent: row.get("user_agent")?,
    })
}

fn device_row(row: &Row) -> rusqlite::Result<DeviceRow> {
    Ok(DeviceRow {
        id: row.get("id")?,
        token_hash: row.get("token_hash")?,
        name: row.get("name")?,
        view: view_from_text(row.get("view")?),
        max_fps: row.get("max_fps")?,
        low_motion: row.get("low_motion")?,
        created_at: row.get("created_at")?,
        last_seen_at: row.get("last_seen_at")?,
        address: row.get("address")?,
        approved_address: row.get("approved_address")?,
    })
}

/// The wire name of a view, so the names live in one place.
fn view_to_text(view: ViewName) -> String {
    match serde_json::to_value(view) {
        Ok(Value::String(text)) => text,
        other => panic!("storage: a view is not a string: {other:?}"),
    }
}

fn view_from_text(text: String) -> ViewName {
    serde_json::from_value(Value::String(text))
        .unwrap_or_else(|error| panic!("storage: unknown view: {error}"))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::wire::{Lang, MaxFps};

    fn memory() -> Storage {
        Storage::open(Path::new(":memory:")).unwrap()
    }

    /// A folder for one test, removed at the end.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(test: &str) -> TestDir {
            let dir = std::env::temp_dir().join(format!("aui-{test}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }

        fn db(&self) -> PathBuf {
            self.0.join("test.sqlite3")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn no_settings() -> SetSettings {
        SetSettings {
            lang: None,
            volume: None,
            cams_enabled: None,
            torch_blink: None,
        }
    }

    fn device(id: &str) -> DeviceRow {
        DeviceRow {
            id: id.into(),
            token_hash: format!("hash-{id}"),
            name: "Security 1".into(),
            view: ViewName::Security,
            max_fps: 15,
            low_motion: false,
            created_at: 100.25,
            last_seen_at: 100.25,
            address: Some("192.168.1.20".into()),
            approved_address: Some("192.168.1.20".into()),
        }
    }

    fn session(id: &str, expires_at: f64) -> GmSessionRow {
        GmSessionRow {
            id: id.into(),
            token_hash: format!("hash-{id}"),
            expires_at,
            last_seen_at: 1.0,
            address: "192.168.1.30".into(),
            user_agent: "Browser".into(),
        }
    }

    fn phone(id: &str) -> PhoneRow {
        PhoneRow {
            id: id.into(),
            name: "Hall phone".into(),
            host: "192.168.1.50".into(),
            port: 4747,
            manual: true,
        }
    }

    #[test]
    fn settings_defaults() {
        let settings = memory().get_settings();
        assert_eq!(settings.lang, Lang::En);
        assert_eq!(settings.volume, 70);
        assert!(settings.cams_enabled);
        assert!(settings.torch_blink);
    }

    #[test]
    fn settings_patch_keeps_the_rest() {
        let storage = memory();
        storage.update_settings(&SetSettings {
            volume: Some(0),
            ..no_settings()
        });
        let updated = storage.update_settings(&SetSettings {
            lang: Some(Lang::Hu),
            cams_enabled: Some(false),
            ..no_settings()
        });
        let expected = Settings {
            lang: Lang::Hu,
            volume: 0,
            cams_enabled: false,
            torch_blink: true,
        };
        assert_eq!(updated, expected);
        assert_eq!(storage.get_settings(), expected);
    }

    #[test]
    fn pin_set_once() {
        let storage = memory();
        assert_eq!(storage.get_pin_hash(), None);
        assert!(storage.set_pin_hash_if_absent("first"));
        assert!(!storage.set_pin_hash_if_absent("second"));
        assert_eq!(storage.get_pin_hash().as_deref(), Some("first"));
        storage.set_pin_hash("third");
        assert_eq!(storage.get_pin_hash().as_deref(), Some("third"));
    }

    #[test]
    fn set_pin_hash_without_a_pin() {
        let storage = memory();
        storage.set_pin_hash("first");
        assert_eq!(storage.get_pin_hash().as_deref(), Some("first"));
    }

    #[test]
    fn slots_always_four() {
        let storage = memory();
        let empty = |slot| SlotRow {
            slot,
            phone_id: None,
            room: String::new(),
        };
        assert_eq!(storage.list_slots(), [1, 2, 3, 4].map(empty));

        storage.save_slot(3, Some("mdns:x"), "Kitchen");
        let slots = storage.list_slots();
        assert_eq!(slots.len(), 4);
        assert_eq!(slots[2].phone_id.as_deref(), Some("mdns:x"));
        assert_eq!(slots[2].room, "Kitchen");

        storage.save_slot(3, None, "");
        assert_eq!(storage.list_slots(), [1, 2, 3, 4].map(empty));
    }

    #[test]
    fn device_roundtrip() {
        let storage = memory();
        let row = device("d1");
        storage.add_device(&row);
        storage.add_device(&device("d0"));
        assert_eq!(storage.device("d1"), Some(row.clone()));
        assert_eq!(storage.device_by_token_hash("hash-d1"), Some(row.clone()));
        assert_eq!(storage.device("nope"), None);
        assert_eq!(storage.device_by_token_hash("nope"), None);

        let mut patch = UpdateDevice {
            device_id: "d1".into(),
            name: None,
            view: None,
            max_fps: None,
            low_motion: None,
        };
        assert_eq!(storage.update_device("d1", &patch), Some(row.clone()));
        assert_eq!(storage.update_device("nope", &patch), None);
        patch.name = Some("Hall TV".into());
        patch.view = Some(ViewName::Spectator);
        patch.max_fps = Some(MaxFps::Fps30);
        patch.low_motion = Some(true);
        storage.touch_device("d1", 200.5, "192.168.1.21");
        let expected = DeviceRow {
            name: "Hall TV".into(),
            view: ViewName::Spectator,
            max_fps: 30,
            low_motion: true,
            last_seen_at: 200.5,
            address: Some("192.168.1.21".into()),
            ..row
        };
        assert_eq!(storage.update_device("d1", &patch), Some(expected.clone()));
        assert_eq!(storage.list_devices(), [expected, device("d0")]);

        storage.delete_device("d1");
        assert_eq!(storage.list_devices(), [device("d0")]);
    }

    #[test]
    fn phone_upsert() {
        let storage = memory();
        storage.upsert_phone(&phone("p1"));
        storage.upsert_phone(&phone("p2"));
        let moved = PhoneRow {
            name: "Renamed".into(),
            host: "192.168.1.51".into(),
            port: 4748,
            manual: false,
            ..phone("p1")
        };
        storage.upsert_phone(&moved);
        assert_eq!(storage.list_phones(), [moved, phone("p2")]);
        storage.delete_phone("p1");
        assert_eq!(storage.list_phones(), [phone("p2")]);
    }

    #[test]
    fn torch_flag() {
        let storage = memory();
        assert!(!storage.get_torch_on("p1"));
        storage.set_torch_on("p1", true);
        storage.set_torch_on("p1", true);
        assert!(storage.get_torch_on("p1"));
        assert!(!storage.get_torch_on("p2"));
        storage.set_torch_on("p1", false);
        assert!(!storage.get_torch_on("p1"));
    }

    #[test]
    fn json_roundtrip() {
        let storage = memory();
        assert_eq!(storage.get_json::<Vec<u32>>("numbers"), None);
        storage.set_json("numbers", &vec![1, 2]);
        storage.set_json("numbers", &vec![3, 4, 5]);
        assert_eq!(storage.get_json("numbers"), Some(vec![3, 4, 5]));
    }

    #[test]
    fn unreadable_json_is_an_error() {
        let storage = memory();
        assert_eq!(storage.try_get_json::<Vec<u32>>("numbers").unwrap(), None);
        storage.set_json("numbers", &vec![1, 2]);
        let numbers = storage.try_get_json::<Vec<u32>>("numbers");
        assert_eq!(numbers.unwrap(), Some(vec![1, 2]));
        assert!(storage.try_get_json::<Settings>("numbers").is_err());
    }

    #[test]
    fn player_sessions() {
        let storage = memory();
        let by_hash = |h: &str| storage.player_by_token_hash(h);
        assert!(storage.add_player("p1", "hash-1", "AAAAAA"));
        assert!(storage.add_player("p2", "hash-2", "CCCCCC"));
        for (id, hash, code) in [
            ("p1", "hash-3", "DDDDDD"),
            ("p3", "hash-1", "DDDDDD"),
            ("p3", "hash-3", "AAAAAA"),
        ] {
            assert!(!storage.add_player(id, hash, code), "{id} {hash} {code}");
        }
        assert_eq!(storage.list_players(), ["p1", "p2"]);
        assert_eq!(by_hash("hash-1").as_deref(), Some("p1"));

        let moved = storage.relink_player("AAAAAA", "hash-4");
        assert_eq!(moved.as_deref(), Some("p1"));
        assert_eq!(by_hash("hash-1"), None);
        assert_eq!(by_hash("hash-4").as_deref(), Some("p1"));
        assert_eq!(by_hash("hash-2").as_deref(), Some("p2"));
        assert_eq!(storage.relink_player("DDDDDD", "hash-5"), None);

        storage.delete_player("p1");
        assert_eq!(by_hash("hash-4"), None);
        assert_eq!(storage.relink_player("AAAAAA", "hash-5"), None);
        assert_eq!(storage.list_players(), ["p2"]);
    }

    fn push_sub(name: &str) -> PushSub {
        PushSub {
            endpoint: format!("https://fcm.googleapis.com/fcm/send/{name}"),
            p256dh: "key".into(),
            auth: "auth".into(),
        }
    }

    #[test]
    fn push_sub_needs_the_current_session() {
        let storage = memory();
        let sub = push_sub("x");
        assert!(storage.add_player("p1", "hash-1", "AAAAAA"));
        assert!(storage.add_player("p2", "hash-2", "CCCCCC"));
        storage.relink_player("AAAAAA", "hash-3").unwrap();
        for hash in ["hash-1", "hash-2", ""] {
            assert!(!storage.save_push_sub("p1", hash, &sub), "{hash}");
            assert_eq!(storage.push_sub("p1"), None);
        }
        assert!(storage.save_push_sub("p1", "hash-3", &sub));
        assert_eq!(storage.push_sub("p1"), Some(sub));
    }

    /// The answer "gone" to a message can come after the player has subscribed again.
    #[test]
    fn a_newer_push_sub_stays() {
        let storage = memory();
        let (old, new) = (push_sub("old"), push_sub("new"));
        assert!(storage.add_player("p1", "hash-1", "AAAAAA"));
        assert!(storage.save_push_sub("p1", "hash-1", &old));
        assert!(storage.save_push_sub("p1", "hash-1", &new));
        storage.delete_push_endpoint(&old.endpoint);
        assert_eq!(storage.push_sub("p1"), Some(new.clone()));
        storage.delete_push_endpoint(&new.endpoint);
        assert_eq!(storage.push_sub("p1"), None);
    }

    #[test]
    fn gm_session_expiry() {
        let storage = memory();
        let row = session("s1", 50.0);
        storage.add_gm_session(&row);
        storage.add_gm_session(&session("s2", 90.0));
        assert_eq!(storage.gm_session("hash-s1", 49.9), Some(row.clone()));
        assert_eq!(storage.gm_session("hash-s1", 50.0), None);
        assert_eq!(storage.gm_session("nope", 0.0), None);
        assert_eq!(storage.list_gm_sessions(49.9).len(), 2);
        assert_eq!(storage.list_gm_sessions(50.0), [session("s2", 90.0)]);

        storage.touch_gm_session("s1", 7.5);
        let touched = GmSessionRow {
            last_seen_at: 7.5,
            ..row
        };
        assert_eq!(storage.gm_session("hash-s1", 8.0), Some(touched));
        storage.delete_gm_session("s1");
        assert_eq!(storage.gm_session("hash-s1", 8.0), None);
    }

    #[test]
    fn delete_expired_sessions() {
        let storage = memory();
        for (id, expires_at) in [("s1", 49.0), ("s2", 50.0), ("s3", 50.1)] {
            storage.add_gm_session(&session(id, expires_at));
        }
        storage.delete_expired_gm_sessions(50.0);
        assert_eq!(storage.list_gm_sessions(0.0), [session("s3", 50.1)]);
    }

    #[test]
    fn delete_sessions_except() {
        let storage = memory();
        for id in ["s1", "s2", "s3"] {
            storage.add_gm_session(&session(id, 50.0));
        }
        let mut ended = storage.delete_gm_sessions_except("s2");
        ended.sort();
        assert_eq!(ended, ["s1", "s3"]);
        assert_eq!(storage.list_gm_sessions(0.0), [session("s2", 50.0)]);
    }

    #[test]
    fn reopen_keeps_data() {
        let dir = TestDir::new("reopen");
        let storage = Storage::open(&dir.db()).unwrap();
        storage.update_settings(&SetSettings {
            volume: Some(12),
            ..no_settings()
        });
        storage.set_pin_hash("pin");
        storage.add_device(&device("d1"));
        storage.add_gm_session(&session("s1", 50.0));
        storage.upsert_phone(&phone("p1"));
        storage.save_slot(1, Some("p1"), "Hall");
        storage.set_torch_on("p1", true);
        drop(storage);

        let storage = Storage::open(&dir.db()).unwrap();
        assert_eq!(storage.get_settings().volume, 12);
        assert_eq!(storage.get_pin_hash().as_deref(), Some("pin"));
        assert_eq!(storage.list_devices(), [device("d1")]);
        assert_eq!(storage.list_gm_sessions(0.0), [session("s1", 50.0)]);
        assert_eq!(storage.list_phones(), [phone("p1")]);
        assert_eq!(storage.list_slots()[0].room, "Hall");
        assert!(storage.get_torch_on("p1"));
    }

    #[test]
    fn migrations_idempotent() {
        let dir = TestDir::new("migrations");
        drop(Storage::open(&dir.db()).unwrap());
        let storage = Storage::open(&dir.db()).unwrap();
        let pragma = |name: &str| -> String {
            let sql = format!("SELECT CAST({name} AS TEXT) FROM pragma_{name}");
            storage.db().query_row(&sql, [], |row| row.get(0)).unwrap()
        };
        assert_eq!(pragma("user_version"), MIGRATIONS.len().to_string());
        assert_eq!(pragma("journal_mode"), "wal");
        // NORMAL.
        assert_eq!(pragma("synchronous"), "1");
    }

    #[test]
    fn first_version_gets_the_player_tables() {
        let dir = TestDir::new("first-version");
        let old = Connection::open(dir.db()).unwrap();
        old.execute_batch(MIGRATIONS[0]).unwrap();
        old.execute_batch("UPDATE slots SET room = 'Hall' WHERE slot = 1; PRAGMA user_version = 1")
            .unwrap();
        drop(old);
        let storage = Storage::open(&dir.db()).unwrap();
        assert_eq!(storage.list_slots()[0].room, "Hall");
        assert!(storage.add_player("p1", "hash-1", "AAAAAA"));
    }

    #[test]
    fn newer_database_is_refused() {
        let dir = TestDir::new("newer");
        let storage = Storage::open(&dir.db()).unwrap();
        let newer = MIGRATIONS.len() as i64 + 1;
        storage
            .db()
            .pragma_update(None, "user_version", newer)
            .unwrap();
        drop(storage);
        assert!(Storage::open(&dir.db()).is_err());
    }
}
