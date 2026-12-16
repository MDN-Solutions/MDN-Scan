//! Backup export, import and reminder. Temporary databases only.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ext_data::{DataError, Database, SCHEMA_VERSION, now_ms};
use rusqlite::Connection;

const DAY: i64 = 86_400_000;

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
    /// Live database with one vehicle, different from the sample one.
    fn other(&self) -> Database {
        let mut db = Database::open(self.path("live.db")).unwrap();
        let mut input = common::vehicle_input("NEW0A00");
        input.vin = None;
        db.create_vehicle(&input).unwrap();
        db
    }
    fn sample_backup(&self) -> PathBuf {
        let mut db = Database::open_in_memory().unwrap();
        common::sample(&mut db, 3);
        let path = self.path("backup.db");
        db.export_backup(&path, now_ms()).unwrap();
        path
    }
}

fn only_has_new_vehicle(db: &Database) {
    let all = db.search_vehicles("", 10).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].plate, "NEW0A00");
}

#[test]
fn export_is_one_file_and_never_overwrites() {
    let env = Env::new();
    let mut db = Database::open_in_memory().unwrap();
    common::sample(&mut db, 3);
    let path = env.path("b.db");
    db.export_backup(&path, 1234).unwrap();
    assert_eq!(env.files(), ["b.db"]);
    assert_eq!(db.backup_status(1234).unwrap().last_backup_at, Some(1234));

    let before = std::fs::read(&path).unwrap();
    let e = db.export_backup(&path, 5678).unwrap_err();
    assert_eq!(e.code(), "backup");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // A failed export does not silence the reminder.
    assert_eq!(db.backup_status(1234).unwrap().last_backup_at, Some(1234));
    assert!(db.export_backup(env.path("missing/b.db"), 1).is_err());
    assert_eq!(env.files(), ["b.db"]);
}

#[test]
fn import_replaces_the_data_and_keeps_the_previous_one() {
    let env = Env::new();
    let backup = env.sample_backup();
    let before = std::fs::read(&backup).unwrap();
    let mut db = env.other();
    let previous = env.path("previous.db");
    let done = db.import_backup(&backup, &previous, now_ms()).unwrap();
    assert_eq!(done.source_version, SCHEMA_VERSION);
    assert_eq!((done.vehicles, done.inspections), (1, 1));
    assert!(db.vehicle_by_plate("NEW0A00").unwrap().is_none());
    assert_eq!(db.inspection_detail(1).unwrap().dtcs.len(), 3);
    assert_eq!(std::fs::read(&backup).unwrap(), before);

    // The connection is still usable, and the result survives reopening.
    let mut input = common::vehicle_input("AAA0A00");
    input.vin = None;
    db.create_vehicle(&input).unwrap();
    drop(db);
    let db = Database::open(env.path("live.db")).unwrap();
    assert_eq!(db.search_vehicles("", 10).unwrap().len(), 2);
    drop(db);
    assert_eq!(env.files(), ["backup.db", "live.db", "previous.db"]);

    // The safety copy is itself a backup that can be imported.
    let mut db = Database::open(env.path("live.db")).unwrap();
    db.import_backup(&previous, env.path("p2.db"), now_ms())
        .unwrap();
    only_has_new_vehicle(&db);
}

fn assert_refused(env: &Env, source: &Path, check: impl Fn(&DataError) -> bool) {
    let mut db = env.other();
    let e = db
        .import_backup(source, env.path("previous.db"), now_ms())
        .unwrap_err();
    assert!(check(&e), "{e:?}");
    only_has_new_vehicle(&db);
    drop(db);
    assert!(!env.path("previous.db").exists());
    assert!(
        env.files().iter().all(|f| !f.contains(".import")),
        "{:?}",
        env.files()
    );
}

fn invalid(source: &Path) -> impl Fn(&DataError) -> bool + '_ {
    move |e| matches!(e, DataError::InvalidDatabase { path, .. } if path == source)
}

#[test]
fn import_refuses_newer_schema() {
    let env = Env::new();
    let backup = env.sample_backup();
    Connection::open(&backup)
        .unwrap()
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert_refused(
        &env,
        &backup,
        |e| matches!(e, DataError::SchemaTooNew { found, .. } if *found == SCHEMA_VERSION + 1),
    );
}

#[test]
fn import_refuses_files_that_are_not_ours() {
    let env = Env::new();
    let text = env.path("text.db");
    std::fs::write(&text, "isto não é um banco de dados ".repeat(100)).unwrap();
    assert_refused(&env, &text, invalid(&text));
}

#[test]
fn import_refuses_an_empty_file_and_other_databases() {
    for version in [0, 1, SCHEMA_VERSION] {
        let env = Env::new();
        let other = env.path("other.db");
        let conn = Connection::open(&other).unwrap();
        conn.execute_batch("CREATE TABLE vehicles (x INTEGER);")
            .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        drop(conn);
        assert_refused(&env, &other, invalid(&other));
    }
    let env = Env::new();
    let empty = env.path("empty.db");
    std::fs::write(&empty, "").unwrap();
    assert_refused(&env, &empty, invalid(&empty));
}

#[test]
fn import_refuses_removed_protections_and_broken_references() {
    for sql in [
        "DROP TRIGGER remap_events_are_immutable",
        "CREATE TRIGGER extra AFTER INSERT ON vehicles BEGIN DELETE FROM vehicles; END",
        "PRAGMA foreign_keys = OFF; DELETE FROM vehicles",
    ] {
        let env = Env::new();
        let backup = env.sample_backup();
        Connection::open(&backup)
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        assert_refused(&env, &backup, invalid(&backup));
    }
}

#[test]
fn import_refuses_objects_hidden_behind_the_sqlite_prefix() {
    let env = Env::new();
    let backup = env.sample_backup();
    let conn = Connection::open(&backup).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER planted AFTER INSERT ON vehicles BEGIN DELETE FROM vehicles; END;
         PRAGMA writable_schema = ON;
         UPDATE sqlite_master SET name = 'sqlite_planted',
             sql = replace(sql, 'planted', 'sqlite_planted') WHERE name = 'planted';
         PRAGMA writable_schema = OFF;",
    )
    .unwrap();
    let planted: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'sqlite_planted'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(planted, 1);
    drop(conn);
    assert_refused(&env, &backup, invalid(&backup));
}

const OWNER: &str = "Fulano Apagado da Silva";

/// Whether the file holds the owner's name; false when it does not exist.
fn contains(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| bytes.windows(OWNER.len()).any(|w| w == OWNER.as_bytes()))
}

#[test]
fn deleting_a_vehicle_erases_it_from_the_open_files() {
    let env = Env::new();
    let (live, wal) = (env.path("live.db"), env.path("live.db-wal"));
    let mut db = Database::open(&live).unwrap();
    let mut input = common::vehicle_input("AAA0A00");
    input.owner_name = OWNER.into();
    let id = db.create_vehicle(&input).unwrap().id;
    assert!(contains(&live) || contains(&wal));
    db.delete_vehicle(id).unwrap();
    // The connection is still open: nothing relies on closing it.
    assert!(!contains(&live));
    assert!(!contains(&wal));
}

#[test]
fn old_files_are_cleaned_when_upgraded() {
    let env = Env::new();
    let live = env.path("live.db");
    drop(env.other());
    {
        let conn = Connection::open(&live).unwrap();
        conn.pragma_update_and_check(None, "secure_delete", false, |_| Ok(()))
            .unwrap();
        conn.execute("UPDATE vehicles SET owner_name = ?1", [OWNER])
            .unwrap();
        conn.execute("DELETE FROM vehicles", []).unwrap();
        // Back to the previous schema version.
        conn.execute_batch("DROP TABLE backup_state").unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION - 1)
            .unwrap();
    }
    assert!(contains(&live), "the test needs leftovers in the live file");
    let pending = |db: &Path| -> bool {
        Connection::open(db)
            .unwrap()
            .query_row("SELECT cleanup_pending FROM backup_state", [], |r| r.get(0))
            .unwrap()
    };

    // Another program reading the file: it opens, and the cleanup stays due.
    let reader = Connection::open(&live).unwrap();
    reader
        .execute_batch("BEGIN; SELECT COUNT(*) FROM vehicles;")
        .unwrap();
    let db = Database::open(&live).unwrap();
    assert!(pending(&live));
    drop(db);
    drop(reader);

    let _db = Database::open(&live).unwrap();
    assert!(!pending(&live));
    assert!(!contains(&live));
    assert!(!contains(&env.path("live.db-wal")));
}

#[test]
fn erased_records_are_not_in_the_backup() {
    let env = Env::new();
    let live = env.path("live.db");
    // Erased by a connection that does not zero the pages, like old versions.
    drop(env.other());
    {
        let conn = Connection::open(&live).unwrap();
        conn.pragma_update_and_check(None, "secure_delete", false, |_| Ok(()))
            .unwrap();
        conn.execute("UPDATE vehicles SET owner_name = ?1", [OWNER])
            .unwrap();
        conn.execute("DELETE FROM vehicles", []).unwrap();
    }
    assert!(contains(&live), "the test needs leftovers in the live file");
    let db = Database::open(&live).unwrap();
    db.export_backup(env.path("b.db"), 1).unwrap();
    assert!(!contains(&env.path("b.db")));
}

#[test]
fn import_refuses_a_truncated_backup() {
    let env = Env::new();
    let backup = env.sample_backup();
    let bytes = std::fs::read(&backup).unwrap();
    std::fs::write(&backup, &bytes[..bytes.len() / 2]).unwrap();
    assert_refused(&env, &backup, invalid(&backup));
}

#[test]
fn import_refuses_the_live_file_and_an_existing_safety_copy() {
    let env = Env::new();
    let live = env.path("live.db");
    assert_refused(&env, &live, |e| e.code() == "backup");
    let env = Env::new();
    assert_refused(&env, &env.path("missing.db"), |e| e.code() == "io");

    let env = Env::new();
    let backup = env.sample_backup();
    let mut db = env.other();
    std::fs::write(env.path("previous.db"), "keep").unwrap();
    let e = db
        .import_backup(&backup, env.path("previous.db"), now_ms())
        .unwrap_err();
    assert_eq!(e.code(), "backup");
    only_has_new_vehicle(&db);
    assert_eq!(std::fs::read(env.path("previous.db")).unwrap(), b"keep");
}

#[test]
fn reminder_follows_the_interval() {
    let env = Env::new();
    let mut db = Database::open_in_memory().unwrap();
    // Nothing to lose yet: no reminder, whatever the date.
    assert!(!db.backup_status(now_ms() + 900 * DAY).unwrap().due);
    common::sample(&mut db, 1);
    let start = now_ms();
    let due = |db: &Database, days: i64| db.backup_status(start + days * DAY).unwrap().due;
    assert!(!due(&db, 6));
    assert!(due(&db, 8));

    db.export_backup(env.path("b.db"), start + 8 * DAY).unwrap();
    assert!(!due(&db, 14));
    assert!(due(&db, 15));
    let text = db
        .backup_status(start + 15 * DAY)
        .unwrap()
        .reminder_pt(0)
        .unwrap();
    assert!(text.contains("o último backup foi feito em"), "{text}");

    db.set_backup_reminder_days(30).unwrap();
    assert!(!due(&db, 15));
    db.set_backup_reminder_days(0).unwrap();
    assert!(!due(&db, 900));
    assert_eq!(
        db.set_backup_reminder_days(366).unwrap_err().code(),
        "backup"
    );
}

fn km(db: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mdn-scan-km"))
        .args(args)
        .arg("--db")
        .arg(db)
        .env_remove("MDN_SCAN_DB")
        .output()
        .unwrap()
}

#[test]
fn command_line_flow() {
    let env = Env::new();
    drop(env.other());
    let live = env.path("live.db");
    let out = env.path("b.db");
    let out = out.to_str().unwrap();

    // An old database without backups reminds on stderr only.
    Connection::open(&live)
        .unwrap()
        .execute("UPDATE vehicles SET created_at = 0", [])
        .unwrap();
    let o = km(&live, &["vehicle", "list", "--json"]);
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("ainda não tem backup"));
    serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap();

    let o = km(&live, &["backup", "export", "--output", out]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(km(&live, &["vehicle", "list"]).stderr.is_empty());
    assert_eq!(
        km(&live, &["backup", "export", "--output", out])
            .status
            .code(),
        Some(1)
    );

    let o = km(&live, &["vehicle", "add", "--plate", "AAA0A00"]);
    assert!(o.status.success());
    // Without --yes nothing changes.
    let o = km(&live, &["backup", "import", "--input", out]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(
        Database::open(&live)
            .unwrap()
            .search_vehicles("", 10)
            .unwrap()
            .len(),
        2
    );
    let o = km(
        &live,
        &["backup", "import", "--input", out, "--yes", "--json"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["vehicles"], 1);
    let saved = Database::open(v["previous_data"].as_str().unwrap()).unwrap();
    assert_eq!(saved.search_vehicles("", 10).unwrap().len(), 2);

    let o = km(
        &live,
        &["backup", "status", "--remind-days", "30", "--json"],
    );
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["reminder_days"], 30);
    assert_eq!(v["due"], false);
    for args in [&["backup"][..], &["backup", "x"], &["backup", "export"]] {
        assert_eq!(km(&live, args).status.code(), Some(2), "{args:?}");
    }
}
