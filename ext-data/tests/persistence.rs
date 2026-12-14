//! Integration tests: migrations, CRUD, search, history, cascade, backup.

// Test-only crate: helpers outside #[test] functions (fixtures, PDF parser)
// may panic like the tests themselves (see clippy.toml).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ext_data::{
    DataError, Database, DtcKind, DtcOrigin, InspectionStatus, InspectionUpdate, NewDtc,
    NewEcuInfo, NewInspection, NewReading, SCHEMA_VERSION, VehicleInput, VinComparison, Workshop,
};
use rusqlite::Connection;

fn new_inspection(vehicle_id: i64) -> NewInspection {
    NewInspection {
        vehicle_id,
        adapter_description: "ELM327 USB".into(),
        ..NewInspection::default()
    }
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

// ------------------------------------------------------------- migrations --

#[test]
fn migrates_new_file_and_enables_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mdn.db");
    let mut db = Database::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    db.create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    assert!(
        dir.path().join("mdn.db-wal").exists(),
        "WAL journal expected"
    );
    drop(db);

    let raw = Connection::open(&path).unwrap();
    let mode: String = raw
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    for table in [
        "workshop",
        "vehicles",
        "inspections",
        "inspection_dtcs",
        "inspection_readings",
        "ecu_info",
    ] {
        let exists: bool = raw
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert!(exists, "{table}");
    }
    drop(raw);

    // Reopening is idempotent and keeps the data.
    let db = Database::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(db.vehicle_by_plate("ABC-1234").unwrap().is_some());
}

#[test]
fn upgrades_existing_empty_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty.db");
    {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch("CREATE TABLE unrelated (x INTEGER);")
            .unwrap();
        let v: i64 = raw
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 0);
    }
    let db = Database::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
}

#[test]
fn failed_migration_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("conflict.db");
    {
        // A conflicting table makes migration 1 fail halfway.
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch("CREATE TABLE inspections (x INTEGER);")
            .unwrap();
    }
    assert!(matches!(Database::open(&path), Err(DataError::Sqlite(_))));
    let raw = Connection::open(&path).unwrap();
    let v: i64 = raw
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 0, "version must not advance");
    let partial: bool = raw
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'vehicles')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        !partial,
        "tables created before the failure must be rolled back"
    );
}

#[test]
fn refuses_newer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("future.db");
    {
        let raw = Connection::open(&path).unwrap();
        raw.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    assert!(matches!(
        Database::open(&path),
        Err(DataError::SchemaTooNew { found, supported })
            if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
    ));
}

// --------------------------------------------------------------- workshop --

#[test]
fn workshop_defaults_and_save() {
    let db = Database::open_in_memory().unwrap();
    assert_eq!(db.workshop().unwrap(), Workshop::default());
    db.save_workshop(&common::workshop()).unwrap();
    assert_eq!(db.workshop().unwrap(), common::workshop());
    let mut w = common::workshop();
    w.name = "Oficina Nova".into();
    db.save_workshop(&w).unwrap();
    assert_eq!(db.workshop().unwrap().name, "Oficina Nova");
    w.utc_offset_minutes = 900;
    assert!(matches!(
        db.save_workshop(&w),
        Err(DataError::InvalidUtcOffset(900))
    ));
}

// --------------------------------------------------------------- vehicles --

#[test]
fn vehicle_crud() {
    let mut db = Database::open_in_memory().unwrap();
    let mut input = common::vehicle_input(" abc-1234 ");
    input.vin = Some(" 9bwzzz377vt004251 ".into());
    let v = db.create_vehicle(&input).unwrap();
    assert_eq!(v.plate, "ABC1234");
    assert_eq!(v.vin.as_deref(), Some("9BWZZZ377VT004251"));
    assert_eq!(v.created_at, v.updated_at);
    assert_eq!(db.vehicle(v.id).unwrap(), v);

    input.plate = "ABC1D23".into(); // converted to Mercosul
    input.vin = None;
    input.color = "Vermelho".into();
    let u = db.update_vehicle(v.id, &input).unwrap();
    assert_eq!(u.plate, "ABC1D23");
    assert_eq!(u.vin, None);
    assert_eq!(u.color, "Vermelho");
    assert_eq!(u.created_at, v.created_at);
    assert!(db.vehicle_by_plate("ABC1234").unwrap().is_none());
    assert_eq!(db.vehicle_by_plate("abc1d23").unwrap().unwrap().id, v.id);

    db.delete_vehicle(v.id).unwrap();
    assert!(matches!(
        db.vehicle(v.id),
        Err(DataError::NotFound {
            entity: "vehicle",
            ..
        })
    ));
    assert!(matches!(
        db.delete_vehicle(v.id),
        Err(DataError::NotFound { .. })
    ));
    assert!(matches!(
        db.update_vehicle(v.id, &input),
        Err(DataError::NotFound { .. })
    ));
}

#[test]
fn vehicle_validation_and_uniqueness() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();

    assert!(matches!(
        db.create_vehicle(&common::vehicle_input("abc-1234")),
        Err(DataError::DuplicatePlate(p)) if p == "ABC1234"
    ));
    // Same VIN on another plate.
    assert!(matches!(
        db.create_vehicle(&common::vehicle_input("XYZ9876")),
        Err(DataError::DuplicateVin(_))
    ));
    // Several vehicles without VIN are fine.
    for plate in ["AAA1111", "BBB2222"] {
        let mut input = common::vehicle_input(plate);
        input.vin = Some("  ".into());
        assert_eq!(db.create_vehicle(&input).unwrap().vin, None);
    }
    // Updating a vehicle to its own plate/VIN is not a duplicate.
    db.update_vehicle(a.id, &common::vehicle_input("ABC1234"))
        .unwrap();

    let bad_plate = VehicleInput {
        plate: "AB12345".into(),
        ..VehicleInput::default()
    };
    assert!(matches!(
        db.create_vehicle(&bad_plate),
        Err(DataError::InvalidPlate(_))
    ));
    let mut bad_vin = common::vehicle_input("CCC3333");
    bad_vin.vin = Some("9BWZZZ377VTO04251".into());
    assert!(matches!(
        db.create_vehicle(&bad_vin),
        Err(DataError::InvalidVin(_))
    ));
    let mut bad_year = common::vehicle_input("CCC3333");
    bad_year.vin = None;
    bad_year.model_year = Some(1500);
    assert!(matches!(
        db.create_vehicle(&bad_year),
        Err(DataError::InvalidModelYear(1500))
    ));
}

#[test]
fn vehicle_search() {
    let mut db = Database::open_in_memory().unwrap();
    let gol = db
        .create_vehicle(&common::vehicle_input("ABC1D23"))
        .unwrap();
    let onix = db
        .create_vehicle(&VehicleInput {
            plate: "XYZ9876".into(),
            vin: Some("9BGKS48U0KG123456".into()),
            make: "Chevrolet".into(),
            model: "Onix LT".into(),
            owner_name: "MARIA DA CONCEIÇÃO".into(),
            ..VehicleInput::default()
        })
        .unwrap();

    let ids = |q: &str| -> Vec<i64> {
        db.search_vehicles(q, 50)
            .unwrap()
            .iter()
            .map(|v| v.id)
            .collect()
    };
    assert_eq!(ids("abc1d"), vec![gol.id]); // partial plate
    assert_eq!(ids("xyz-98"), vec![onix.id]); // plate with hyphen
    assert_eq!(ids("kg1234"), vec![onix.id]); // partial VIN
    assert_eq!(ids("joão"), vec![gol.id]); // owner, accents
    assert_eq!(ids("JOAO"), vec![gol.id]); // owner, no accents
    assert_eq!(ids("onix"), vec![onix.id]); // model
    assert_eq!(ids("chevro"), vec![onix.id]); // make
    let mut both = ids("conceicao");
    both.sort_unstable();
    assert_eq!(both, vec![gol.id, onix.id]);
    assert_eq!(ids("").len(), 2);
    assert!(ids("%").is_empty(), "LIKE wildcards are escaped");
    assert!(ids("qqq").is_empty());
    assert_eq!(db.search_vehicles("", 1).unwrap().len(), 1);
}

// ------------------------------------------------------------ inspections --

#[test]
fn inspection_lifecycle() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    let insp = db.start_inspection(&new_inspection(v.id)).unwrap();
    assert_eq!(insp.status, InspectionStatus::InProgress);
    assert_eq!(insp.finished_at, None);
    assert_eq!(insp.mil_on, None);

    let updated = db
        .update_inspection(
            insp.id,
            &InspectionUpdate {
                odometer_km_reported: Some(87_000),
                protocol: "ISO 15765-4 CAN".into(),
                vin_read_from_ecu: Some(" 9BWZZZ377VT004251 ".into()),
                mil_on: Some(false),
                notes: "ok".into(),
            },
        )
        .unwrap();
    assert_eq!(
        updated.vin_read_from_ecu.as_deref(),
        Some("9BWZZZ377VT004251")
    );
    assert_eq!(updated.mil_on, Some(false));
    assert_eq!(updated.odometer_km_reported, Some(87_000));

    let done = db.finish_inspection(insp.id).unwrap();
    assert_eq!(done.status, InspectionStatus::Completed);
    assert!(done.finished_at.is_some());

    // Closed sessions do not accept new evidence.
    assert!(matches!(
        db.finish_inspection(insp.id),
        Err(DataError::InspectionNotInProgress {
            status: "completed",
            ..
        })
    ));
    assert!(matches!(
        db.add_dtcs(
            insp.id,
            &[NewDtc {
                code: "P0300".into(),
                kind: DtcKind::Stored,
                ecu_address: "7E8".into(),
                description: None,
                origin: DtcOrigin::Generic,
            }]
        ),
        Err(DataError::InspectionNotInProgress { .. })
    ));
    assert!(
        db.update_inspection(insp.id, &InspectionUpdate::default())
            .is_err()
    );
    // Notes stay editable.
    db.set_inspection_notes(insp.id, "Retorno agendado")
        .unwrap();
    assert_eq!(db.inspection(insp.id).unwrap().notes, "Retorno agendado");

    let other = db.start_inspection(&new_inspection(v.id)).unwrap();
    let aborted = db.abort_inspection(other.id).unwrap();
    assert_eq!(aborted.status, InspectionStatus::Aborted);

    assert!(matches!(
        db.start_inspection(&new_inspection(9999)),
        Err(DataError::NotFound {
            entity: "vehicle",
            id: 9999
        })
    ));
    assert!(matches!(
        db.finish_inspection(9999),
        Err(DataError::NotFound {
            entity: "inspection",
            ..
        })
    ));
}

#[test]
fn batch_inserts_are_atomic_and_deduplicated() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    let insp = db.start_inspection(&new_inspection(v.id)).unwrap();
    let dtc = |code: &str, kind| NewDtc {
        code: code.into(),
        kind,
        ecu_address: "7e8".into(),
        description: None,
        origin: DtcOrigin::from_code(code),
    };

    // One invalid code: nothing is inserted.
    let err = db
        .add_dtcs(
            insp.id,
            &[dtc("P0300", DtcKind::Stored), dtc("X9999", DtcKind::Stored)],
        )
        .unwrap_err();
    assert!(matches!(err, DataError::InvalidDtcCode(_)));
    assert!(db.inspection_detail(insp.id).unwrap().dtcs.is_empty());

    let n = db
        .add_dtcs(
            insp.id,
            &[
                dtc("p0300", DtcKind::Stored),
                dtc("P0300", DtcKind::Stored),  // duplicate, skipped
                dtc("P0300", DtcKind::Pending), // other kind, kept
                dtc("P1100", DtcKind::Permanent),
            ],
        )
        .unwrap();
    assert_eq!(n, 3);

    let bad_reading = NewReading {
        captured_at: 1,
        ecu_address: "7E8".into(),
        service: 1,
        pid: 0x0C,
        name: "Rotação".into(),
        value: Some(800.0),
        text_value: None,
        unit: "rpm".into(),
        raw_hex: "41 0C 0".into(), // odd number of digits
    };
    let good_reading = NewReading {
        raw_hex: "41 0c 0c 80".into(),
        value: Some(f64::NAN),
        ..bad_reading.clone()
    };
    assert!(matches!(
        db.add_readings(insp.id, &[good_reading.clone(), bad_reading]),
        Err(DataError::InvalidHex {
            field: "raw_hex",
            ..
        })
    ));
    assert_eq!(db.add_readings(insp.id, &[good_reading]).unwrap(), 1);
    assert_eq!(
        db.add_ecu_info(
            insp.id,
            &[NewEcuInfo {
                ecu_address: "7e8".into(),
                key: "cvn".into(),
                value: "1A2B3C4D".into(),
                raw_hex: "49 06 01 1A 2B 3C 4D".into(),
            }]
        )
        .unwrap(),
        1
    );

    let d = db.inspection_detail(insp.id).unwrap();
    assert_eq!(d.vehicle.id, v.id);
    let dtcs: Vec<(&str, DtcKind, DtcOrigin)> = d
        .dtcs
        .iter()
        .map(|x| (x.code.as_str(), x.kind, x.origin))
        .collect();
    assert_eq!(
        dtcs,
        vec![
            ("P0300", DtcKind::Stored, DtcOrigin::Generic),
            ("P0300", DtcKind::Pending, DtcOrigin::Generic),
            ("P1100", DtcKind::Permanent, DtcOrigin::Manufacturer),
        ]
    );
    assert_eq!(d.dtcs[0].ecu_address, "7E8");
    assert_eq!(d.readings.len(), 1);
    assert_eq!(d.readings[0].raw_hex, "410C0C80");
    assert_eq!(d.readings[0].value, None, "NaN is stored as NULL");
    assert_eq!(d.ecu_info[0].raw_hex, "4906011A2B3C4D");
    assert_eq!(d.ecu_info[0].ecu_address, "7E8");
}

#[test]
fn vin_comparison_is_neutral() {
    let mut db = Database::open_in_memory().unwrap();
    let id = common::sample(&mut db, 2);
    let mut d = db.inspection_detail(id).unwrap();
    assert_eq!(d.vin_comparison(), VinComparison::Divergent);
    d.inspection.vin_read_from_ecu = Some("9bwzzz377vt004251".into());
    assert_eq!(d.vin_comparison(), VinComparison::Match);
    d.inspection.vin_read_from_ecu = None;
    assert_eq!(d.vin_comparison(), VinComparison::NotRead);
    d.inspection.vin_read_from_ecu = Some("X".into());
    d.vehicle.vin = None;
    assert_eq!(d.vin_comparison(), VinComparison::NotRegistered);
}

#[test]
fn history_is_newest_first() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    let other = db
        .create_vehicle(&{
            let mut i = common::vehicle_input("XYZ9876");
            i.vin = None;
            i
        })
        .unwrap();
    let t0 = 1_700_000_000_000;
    let old = db.start_inspection_at(&new_inspection(v.id), t0).unwrap();
    let newest = db
        .start_inspection_at(&new_inspection(v.id), t0 + 86_400_000)
        .unwrap();
    let middle = db
        .start_inspection_at(&new_inspection(v.id), t0 + 3_600_000)
        .unwrap();
    db.start_inspection_at(&new_inspection(other.id), t0 + 5)
        .unwrap();
    db.add_dtcs(
        middle.id,
        &[NewDtc {
            code: "P0171".into(),
            kind: DtcKind::Stored,
            ecu_address: "7E8".into(),
            description: None,
            origin: DtcOrigin::Generic,
        }],
    )
    .unwrap();

    let history = db.list_inspections(v.id).unwrap();
    let ids: Vec<i64> = history.iter().map(|s| s.inspection.id).collect();
    assert_eq!(ids, vec![newest.id, middle.id, old.id]);
    assert_eq!(history[1].dtc_count, 1);
    assert_eq!(history[0].dtc_count, 0);
    assert!(db.list_inspections(9999).unwrap().is_empty());
}

#[test]
fn deleting_cascades_and_foreign_keys_are_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cascade.db");
    let mut db = Database::open(&path).unwrap();
    let id = common::sample(&mut db, 4);
    let vehicle_id = db.inspection(id).unwrap().vehicle_id;
    let second = db.start_inspection(&new_inspection(vehicle_id)).unwrap();

    let raw = Connection::open(&path).unwrap();
    assert_eq!(count(&raw, "inspection_dtcs"), 3);
    assert_eq!(count(&raw, "inspection_readings"), 4);
    assert_eq!(count(&raw, "ecu_info"), 2);

    // Deleting one inspection removes only its evidence.
    db.delete_inspection(id).unwrap();
    assert_eq!(count(&raw, "inspections"), 1);
    assert_eq!(count(&raw, "inspection_dtcs"), 0);
    assert_eq!(count(&raw, "inspection_readings"), 0);
    assert_eq!(count(&raw, "ecu_info"), 0);
    assert!(matches!(
        db.delete_inspection(id),
        Err(DataError::NotFound { .. })
    ));

    // Deleting the vehicle removes its whole history.
    db.add_readings(
        second.id,
        &[NewReading {
            captured_at: 1,
            ecu_address: "7E8".into(),
            service: 1,
            pid: 0x0D,
            name: "Velocidade".into(),
            value: Some(0.0),
            text_value: None,
            unit: "km/h".into(),
            raw_hex: String::new(),
        }],
    )
    .unwrap();
    db.delete_vehicle(vehicle_id).unwrap();
    assert_eq!(count(&raw, "vehicles"), 0);
    assert_eq!(count(&raw, "inspections"), 0);
    assert_eq!(count(&raw, "inspection_readings"), 0);

    // ON DELETE CASCADE only runs with `PRAGMA foreign_keys = ON`, so the
    // checks above also prove Database enables foreign keys.
}

// ----------------------------------------------------------------- backup --

#[test]
fn backup_copies_everything() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(dir.path().join("main.db")).unwrap();
    let id = common::sample(&mut db, 3);
    let target = dir.path().join("backup-2026-12-13.db");
    db.backup_to(&target).unwrap();
    // The source stays usable after the backup.
    db.create_vehicle(&{
        let mut i = common::vehicle_input("NEW0A00");
        i.vin = None;
        i
    })
    .unwrap();
    drop(db);

    let copy = Database::open(&target).unwrap();
    assert_eq!(copy.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(copy.workshop().unwrap(), common::workshop());
    let d = copy.inspection_detail(id).unwrap();
    assert_eq!(d.dtcs.len(), 3);
    assert_eq!(d.readings.len(), 3);
    assert_eq!(d.ecu_info.len(), 2);
    assert!(copy.vehicle_by_plate("NEW0A00").unwrap().is_none());

    assert!(db_backup_to_missing_dir_fails(&dir));
}

fn db_backup_to_missing_dir_fails(dir: &tempfile::TempDir) -> bool {
    let db = Database::open_in_memory().unwrap();
    db.backup_to(dir.path().join("missing").join("x.db"))
        .is_err()
}

// ------------------------------------------------------------ scan import --

const SCAN_JSON: &str = include_str!("fixtures/scan_emulator.json");

#[test]
fn imports_scan_report_from_core() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    let insp = db
        .start_inspection(&NewInspection {
            vehicle_id: v.id,
            odometer_km_reported: Some(50_000),
            notes: "Antes da leitura".into(),
            ..NewInspection::default()
        })
        .unwrap();
    let scan = ext_data::parse_scan_json(SCAN_JSON, 0).unwrap();
    let summary = db.import_scan(insp.id, &scan).unwrap();
    assert_eq!(
        (
            summary.dtcs,
            summary.readings,
            summary.ecu_info,
            summary.warnings
        ),
        (0, 28, 5, 1)
    );

    let d = db.inspection_detail(insp.id).unwrap();
    let i = &d.inspection;
    assert_eq!(i.adapter_version, "ELM327 v1.5");
    assert_eq!(i.adapter_description, "OBDII to RS232 Interpreter");
    assert_eq!(i.transport, "127.0.0.1:35000");
    assert_eq!(i.protocol, "ISO 15765-4 CAN (11 bits, 500 kbaud)");
    assert_eq!(i.vin_read_from_ecu.as_deref(), Some("WP0ZZZ99ZTS390000"));
    assert_eq!(i.mil_on, Some(false));
    assert_eq!(i.battery_voltage, Some(13.1));
    assert_eq!(i.dtc_count_reported, Some(0));
    // Fields typed by the mechanic are kept.
    assert_eq!(i.odometer_km_reported, Some(50_000));
    assert_eq!(i.notes, "Antes da leitura");
    assert_eq!(d.vin_comparison(), VinComparison::Divergent);
    let rpm = d.readings.iter().find(|r| r.pid == 0x0C).unwrap();
    assert_eq!(rpm.value, Some(1303.75));
    assert_eq!(rpm.raw_hex, "145F");
    assert_eq!(rpm.name, "Rotação do motor");
    assert_eq!(
        rpm.captured_at,
        ext_data::parse_iso8601("2026-12-13T21:19:06Z").unwrap()
    );
    assert_eq!(
        d.warnings,
        vec!["PID A6: unexpected_response (no answer for this PID)"]
    );
    assert!(
        d.ecu_info
            .iter()
            .any(|e| e.key == "ecu_name" && e.value == "ECM-EngineControl")
    );

    // A second scan with DTCs: values update, repeated DTCs are skipped.
    let rescan = r#"{"mil_on":true,"dtc_count_reported":1,"protocol":"",
        "dtcs":[{"ecu":"7E8","code":"P0133","kind":"stored","origin":"generic","description":null},
                {"ecu":"7E8","code":"P0133","kind":"stored","origin":"generic","description":null}]}"#;
    let summary = db
        .import_scan(insp.id, &ext_data::parse_scan_json(rescan, 0).unwrap())
        .unwrap();
    assert_eq!(summary.dtcs, 1);
    let i = db.inspection(insp.id).unwrap();
    assert_eq!(i.mil_on, Some(true));
    assert_eq!(
        i.protocol, "ISO 15765-4 CAN (11 bits, 500 kbaud)",
        "empty keeps value"
    );
}

#[test]
fn scan_import_is_atomic() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    let insp = db.start_inspection(&new_inspection(v.id)).unwrap();
    // Last reading has invalid raw hex: nothing at all is stored.
    let bad = r#"{"protocol":"CAN","mil_on":true,"warnings":["w"],
        "dtcs":[{"ecu":"7E8","code":"P0300","kind":"stored"}],
        "readings":[{"ecu":"7E8","service":1,"pid":12,"name":"RPM","value":1,"raw_hex":"0C"},
                    {"ecu":"7E8","service":1,"pid":13,"name":"Vel","value":1,"raw_hex":"ZZ"}]}"#;
    let scan = ext_data::parse_scan_json(bad, 0).unwrap();
    assert!(matches!(
        db.import_scan(insp.id, &scan),
        Err(DataError::InvalidHex { .. })
    ));
    let d = db.inspection_detail(insp.id).unwrap();
    assert!(d.dtcs.is_empty() && d.readings.is_empty() && d.warnings.is_empty());
    assert_eq!(d.inspection.protocol, "");
    assert_eq!(d.inspection.mil_on, None);

    db.finish_inspection(insp.id).unwrap();
    let ok_scan = ext_data::parse_scan_json(SCAN_JSON, 0).unwrap();
    assert!(matches!(
        db.import_scan(insp.id, &ok_scan),
        Err(DataError::InspectionNotInProgress { .. })
    ));
}

#[test]
fn error_codes_and_messages() {
    let e = DataError::DuplicatePlate("ABC1234".into());
    assert_eq!(e.code(), "duplicate_plate");
    assert_eq!(e.message_pt(), "A placa ABC1234 já está cadastrada.");
    let e = DataError::NotFound {
        entity: "vehicle",
        id: 3,
    };
    assert_eq!(e.code(), "not_found");
    assert!(e.message_pt().starts_with("Veículo nº 3"));
}
