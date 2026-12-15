//! `mdn-scan km init`: explicit creation of the database, and the commands
//! that must keep refusing a database that does not exist. Temporary folders
//! only.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output};

use ext_data::mileage::{DistanceUnit, MileageQuantity, MileageSource, NewMileageObservation};
use ext_data::{Database, SCHEMA_VERSION, VehicleInput};

const KM: &str = env!("CARGO_BIN_EXE_mdn-scan-km");

fn km(args: &[&str], env_db: Option<&Path>) -> Output {
    let mut cmd = Command::new(KM);
    cmd.args(args).env_remove("MDN_SCAN_DB");
    if let Some(db) = env_db {
        cmd.env("MDN_SCAN_DB", db);
    }
    cmd.output().unwrap()
}

fn init(db: &Path) -> Output {
    km(&["init", "--db", db.to_str().unwrap()], None)
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn tables(db: &Path) -> BTreeSet<String> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn user_version(db: &Path) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

#[test]
fn creates_a_missing_database_and_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("novo").join("pasta").join("mdn.db");
    let o = init(&db);
    assert!(o.status.success(), "{}", text(&o));
    assert!(db.is_file());
    let out = text(&o);
    assert!(out.contains("Banco de dados criado"), "{out}");
    assert!(
        out.contains(&format!("Versão do esquema: {SCHEMA_VERSION}")),
        "{out}"
    );
    assert!(out.contains(db.to_str().unwrap()), "{out}");
}

#[test]
fn initialized_database_has_every_table_and_the_current_version() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mdn.db");
    assert!(init(&db).status.success());
    assert_eq!(user_version(&db), SCHEMA_VERSION);
    let found = tables(&db);
    for expected in [
        "workshop",
        "vehicles",
        "inspections",
        "inspection_dtcs",
        "inspection_readings",
        "ecu_info",
        "inspection_warnings",
        "mileage_observations",
        "mileage_analyses",
        "mileage_inconsistencies",
        "remap_projects",
        "remap_files",
        "remap_project_files",
        "remap_comparisons",
        "remap_events",
    ] {
        assert!(found.contains(expected), "{expected} missing: {found:?}");
    }
    // JSON output for scripts.
    let o = km(&["init", "--db", db.to_str().unwrap(), "--json"], None);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["created"], false);
    assert_eq!(v["schema_version"], SCHEMA_VERSION);
}

#[test]
fn running_init_again_keeps_vehicles_and_mileage_records() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mdn.db");
    assert!(init(&db).status.success());
    {
        let mut d = Database::open(&db).unwrap();
        let v = d
            .create_vehicle(&VehicleInput {
                plate: "ABC1D23".into(),
                ..Default::default()
            })
            .unwrap();
        d.add_mileage_observation(&NewMileageObservation {
            vehicle_id: v.id,
            inspection_id: None,
            source: MileageSource::Manual,
            quantity: MileageQuantity::Odometer,
            value: 123_456.0,
            unit: DistanceUnit::Km,
            observed_at: Some(1_700_000_000_000),
            module: String::new(),
            ecu_address: String::new(),
            service: None,
            pid: None,
            vin: None,
            protocol: String::new(),
            origin: "Painel".into(),
            raw_response: String::new(),
            reference: String::new(),
            notes: String::new(),
        })
        .unwrap();
    }
    for _ in 0..2 {
        let o = init(&db);
        assert!(o.status.success(), "{}", text(&o));
        assert!(text(&o).contains("nada foi alterado"), "{}", text(&o));
    }
    let d = Database::open(&db).unwrap();
    let history = d.mileage_history(1).unwrap();
    assert_eq!(history.vehicle.plate, "ABC1D23");
    assert_eq!(history.observations.len(), 1);
    assert!(history.observations[0].evidence_intact());
    assert_eq!(history.observations[0].km, 123_456);
    // And the normal commands see it.
    let o = km(
        &["history", "--vehicle-id", "1", "--db", db.to_str().unwrap()],
        None,
    );
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn respects_mdn_scan_db() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("via-ambiente.db");
    let o = km(&["init"], Some(&db));
    assert!(o.status.success(), "{}", text(&o));
    assert!(db.is_file());
    // Without --db nor MDN_SCAN_DB it is a usage error.
    let o = km(&["init"], None);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("MDN_SCAN_DB"));
}

#[test]
fn refuses_files_that_are_not_databases_and_leaves_them_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let not_db = dir.path().join("notas.db");
    let content = b"isto nao e um banco SQLite, e tem mais de cem bytes para que o SQLite \
                    leia o cabecalho inteiro e recuse o arquivo.............";
    std::fs::write(&not_db, content).unwrap();
    let o = init(&not_db);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("não é um banco de dados"), "{}", text(&o));
    assert_eq!(std::fs::read(&not_db).unwrap(), content);

    // A folder is not a database file.
    let o = init(dir.path());
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("pasta"), "{}", text(&o));
}

#[test]
fn refuses_a_database_from_a_newer_version_without_writing_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("futuro.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE x (y INTEGER);").unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let before = std::fs::read(&db).unwrap();
    let o = init(&db);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("versão mais nova"), "{}", text(&o));
    assert_eq!(std::fs::read(&db).unwrap(), before, "file left as it was");
    assert!(!dir.path().join("futuro.db-wal").exists());
}

#[test]
fn refuses_a_corrupted_database_without_writing_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("corrompido.db");
    assert!(init(&db).status.success());
    // Overwrite the second page (a table b-tree page) with garbage.
    let mut bytes = std::fs::read(&db).unwrap();
    let page = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    assert!(bytes.len() >= page * 3);
    bytes[page..page * 2].fill(0xA5);
    std::fs::write(&db, &bytes).unwrap();

    let o = init(&db);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(
        out.contains("corrompido") || out.contains("não é um banco de dados válido"),
        "{out}"
    );
    assert_eq!(std::fs::read(&db).unwrap(), bytes, "file left as it was");
}

#[test]
fn other_commands_still_refuse_a_missing_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("digitado-errado.db");
    let path = db.to_str().unwrap();
    for args in [
        vec!["history", "--vehicle-id", "1"],
        vec!["analyze", "--vehicle-id", "1"],
        vec!["report", "--vehicle-id", "1", "--output", "x.pdf"],
        vec!["import", "--inspection", "1"],
        vec![
            "add",
            "--vehicle-id",
            "1",
            "--km",
            "1",
            "--date",
            "2025-01-01",
        ],
    ] {
        let mut all = args.clone();
        all.extend(["--db", path]);
        let o = km(&all, None);
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        let out = text(&o);
        assert!(out.contains("banco de dados não encontrado"), "{out}");
        assert!(out.contains("km init"), "{out}");
        assert!(!db.exists(), "{args:?} must not create the database");
    }
}

#[cfg(unix)]
#[test]
fn clear_error_when_the_folder_is_not_writable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("somente-leitura");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    // root (e.g. the Docker test stage) writes anywhere: nothing to test.
    let probe = locked.join(".probe");
    if std::fs::write(&probe, b"").is_ok() {
        std::fs::remove_file(&probe).unwrap();
        eprintln!("running as a user that ignores permissions; skipped");
        return;
    }
    let o = init(&locked.join("mdn.db"));
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("permissão de escrita"), "{out}");
    assert!(!locked.join("mdn.db").exists());
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
}
