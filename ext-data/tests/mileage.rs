//! Vehicle integrity (mileage): persistence, imports and analysis rules.
//!
//! Every value here is a fixture built by the test; none of these tests is a
//! validation on a real vehicle.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ext_data::mileage::{
    DEFAULT_TOLERANCE_KM, DistanceUnit, InconsistencyKind, MileageClassification,
    MileageConfidence, MileageQuantity, MileageSource, NewMileageObservation,
    parse_obd_mileage_json,
};
use ext_data::{DataError, Database, NewInspection, NewReading, TimestampMs};
use rusqlite::Connection;

const DAY: TimestampMs = 86_400_000;
/// 01/01/2026 00:00 UTC.
const T0: TimestampMs = 1_767_225_600_000;
const NOW: TimestampMs = T0 + 400 * DAY;
const VIN: &str = "9BWZZZ377VT004251";
const OTHER_VIN: &str = "9BGRD08X04G117974";

fn db_with_vehicle() -> (Database, i64) {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap();
    (db, v.id)
}

fn manual(vehicle_id: i64, km: f64, day: i64) -> NewMileageObservation {
    NewMileageObservation {
        vehicle_id,
        inspection_id: None,
        source: MileageSource::Manual,
        quantity: MileageQuantity::Odometer,
        value: km,
        unit: DistanceUnit::Km,
        observed_at: Some(T0 + day * DAY),
        module: String::new(),
        ecu_address: String::new(),
        service: None,
        pid: None,
        vin: None,
        protocol: String::new(),
        origin: "Cliente".into(),
        raw_response: String::new(),
        reference: String::new(),
        notes: String::new(),
    }
}

/// A historical record with a document reference (confidence Medium).
fn record(vehicle_id: i64, km: f64, day: i64) -> NewMileageObservation {
    NewMileageObservation {
        source: MileageSource::HistoricalRecord,
        reference: format!("NF {day}"),
        ..manual(vehicle_id, km, day)
    }
}

/// Raw bytes of PID 0xA6 for `km` (0.1 km resolution).
fn a6_raw(km: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let tenths = (km * 10.0).round() as u32;
    format!("{tenths:08X}")
}

fn electronic(vehicle_id: i64, km: f64, day: i64, ecu: &str) -> NewMileageObservation {
    NewMileageObservation {
        source: MileageSource::Electronic,
        ecu_address: ecu.into(),
        module: format!("ECU {ecu}"),
        service: Some(1),
        pid: Some(0xA6),
        vin: Some(VIN.into()),
        protocol: "ISO 15765-4 CAN".into(),
        origin: "teste".into(),
        raw_response: a6_raw(km),
        ..manual(vehicle_id, km, day)
    }
}

fn add(db: &mut Database, new: &NewMileageObservation) -> i64 {
    db.add_mileage_observation(new).unwrap().id
}

fn kinds(analysis: &ext_data::mileage::MileageAnalysis) -> Vec<InconsistencyKind> {
    analysis.inconsistencies.iter().map(|i| i.kind).collect()
}

// ------------------------------------------------------------ persistence --

#[test]
fn manual_entry_is_stored_with_fingerprint_and_origin() {
    let (mut db, v) = db_with_vehicle();
    let mut new = manual(v, 10_000.0, 0);
    new.notes = "  revisão  ".into();
    let o = db.add_mileage_observation(&new).unwrap();
    assert_eq!(o.km, 10_000);
    assert_eq!(o.source, MileageSource::Manual);
    assert_eq!(o.observed_at, Some(T0));
    assert!(o.recorded_at > 0);
    assert_eq!(o.notes, "revisão");
    assert_eq!(o.origin, "Cliente");
    assert_eq!(o.evidence_sha256.len(), 64);
    assert!(o.evidence_intact());
    assert_eq!(o.confidence(), MileageConfidence::Low);
    assert_eq!(db.mileage_observation(o.id).unwrap(), o);
}

#[test]
fn miles_are_kept_as_given_and_converted() {
    let (mut db, v) = db_with_vehicle();
    let o = db
        .add_mileage_observation(&NewMileageObservation {
            unit: DistanceUnit::Mi,
            ..manual(v, 1_000.0, 0)
        })
        .unwrap();
    assert_eq!(o.unit, DistanceUnit::Mi);
    assert!((o.value - 1_000.0).abs() < f64::EPSILON);
    assert_eq!(o.km, 1_609);
}

#[test]
fn history_is_chronological_with_undated_values_last() {
    let (mut db, v) = db_with_vehicle();
    let late = add(&mut db, &manual(v, 30_000.0, 30));
    let undated = add(
        &mut db,
        &NewMileageObservation {
            observed_at: None,
            ..manual(v, 5.0, 0)
        },
    );
    let early = add(&mut db, &manual(v, 10_000.0, 1));
    let history = db.mileage_history(v).unwrap();
    let ids: Vec<i64> = history.observations.iter().map(|o| o.id).collect();
    assert_eq!(ids, vec![early, late, undated]);
    assert_eq!(history.vehicle.id, v);
}

#[test]
fn invalid_values_are_rejected_before_storage() {
    let (mut db, v) = db_with_vehicle();
    let cases = [
        manual(v, -1.0, 0),
        manual(v, f64::NAN, 0),
        manual(v, f64::INFINITY, 0),
        manual(v, 10_000_000.0, 0),
        NewMileageObservation {
            observed_at: Some(-5),
            ..manual(v, 1.0, 0)
        },
        // Historical record without a document reference.
        NewMileageObservation {
            source: MileageSource::HistoricalRecord,
            ..manual(v, 1.0, 0)
        },
        // Partial counter typed by hand.
        NewMileageObservation {
            quantity: MileageQuantity::DistanceSinceCodesCleared,
            ..manual(v, 1.0, 0)
        },
        // Declared value carrying OBD data.
        NewMileageObservation {
            pid: Some(0xA6),
            ..manual(v, 1.0, 0)
        },
        // Electronic value that is not what its raw bytes say.
        NewMileageObservation {
            raw_response: a6_raw(999.0),
            ..electronic(v, 1_000.0, 0, "7E8")
        },
        // Electronic value without raw bytes.
        NewMileageObservation {
            raw_response: String::new(),
            ..electronic(v, 1_000.0, 0, "7E8")
        },
        // Electronic value with a PID of another quantity.
        NewMileageObservation {
            pid: Some(0x31),
            ..electronic(v, 1_000.0, 0, "7E8")
        },
        // Value "from an inspection" without the inspection.
        NewMileageObservation {
            source: MileageSource::Inspection,
            ..manual(v, 1.0, 0)
        },
    ];
    for (i, case) in cases.iter().enumerate() {
        assert!(
            matches!(
                db.add_mileage_observation(case),
                Err(DataError::InvalidMileage(_))
            ),
            "case {i} should be rejected"
        );
    }
    assert!(matches!(
        db.add_mileage_observation(&NewMileageObservation {
            vin: Some("INVALIDO".into()),
            ..manual(v, 1.0, 0)
        }),
        Err(DataError::InvalidVin(_))
    ));
    assert!(matches!(
        db.add_mileage_observation(&manual(v + 100, 1.0, 0)),
        Err(DataError::NotFound {
            entity: "vehicle",
            ..
        })
    ));
    assert!(db.mileage_history(v).unwrap().observations.is_empty());
}

#[test]
fn inspection_must_belong_to_the_vehicle() {
    let (mut db, v) = db_with_vehicle();
    let insp = db
        .start_inspection(&NewInspection {
            vehicle_id: v,
            ..NewInspection::default()
        })
        .unwrap();
    let mut new = manual(other_vehicle(&mut db), 1.0, 0);
    new.inspection_id = Some(insp.id);
    assert!(matches!(
        db.add_mileage_observation(&new),
        Err(DataError::InvalidMileage(_))
    ));
    new.inspection_id = Some(insp.id + 50);
    assert!(matches!(
        db.add_mileage_observation(&new),
        Err(DataError::NotFound {
            entity: "inspection",
            ..
        })
    ));
}

fn other_vehicle(db: &mut Database) -> i64 {
    let mut input = common::vehicle_input("DEF5G67");
    input.vin = Some(OTHER_VIN.into());
    db.create_vehicle(&input).unwrap().id
}

#[test]
fn observations_cannot_be_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mdn.db");
    let mut db = Database::open(&path).unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap()
        .id;
    let id = add(&mut db, &manual(v, 10_000.0, 0));
    let raw = Connection::open(&path).unwrap();
    for sql in [
        "UPDATE mileage_observations SET km = 1 WHERE id = ?1",
        "UPDATE mileage_observations SET notes = 'x' WHERE id = ?1",
        "UPDATE mileage_observations SET inspection_id = 1 WHERE id = ?1",
    ] {
        let err = raw.execute(sql, [id]).unwrap_err().to_string();
        assert!(err.contains("append-only"), "{sql}: {err}");
    }
    assert_eq!(db.mileage_observation(id).unwrap().km, 10_000);
}

#[test]
fn deleting_an_inspection_keeps_its_mileage_evidence() {
    let mut db = Database::open_in_memory().unwrap();
    let insp = common::sample(&mut db, 0);
    let summary = db.import_inspection_mileage(insp).unwrap();
    assert_eq!(summary.inserted.len(), 1);
    db.delete_inspection(insp).unwrap();
    let o = db.mileage_observation(summary.inserted[0]).unwrap();
    assert_eq!(o.inspection_id, None);
    assert_eq!(
        o.import_key.as_deref(),
        Some(&*format!("inspection:{insp}:reported"))
    );
    assert!(o.evidence_intact());
}

#[test]
fn deleting_the_vehicle_cascades_and_foreign_keys_hold() {
    let (mut db, v) = db_with_vehicle();
    let id = add(&mut db, &record(v, 1.0, 0));
    let analysis = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    let saved = db.save_mileage_analysis(&analysis).unwrap();
    db.delete_vehicle(v).unwrap();
    assert!(matches!(
        db.mileage_observation(id),
        Err(DataError::NotFound { .. })
    ));
    assert!(matches!(
        db.mileage_analysis(saved.id.unwrap()),
        Err(DataError::NotFound { .. })
    ));
}

#[test]
fn readings_by_module() {
    let (mut db, v) = db_with_vehicle();
    let a = add(&mut db, &electronic(v, 10_000.0, 0, "7E8"));
    add(&mut db, &electronic(v, 10_000.0, 0, "7E9"));
    add(&mut db, &manual(v, 10_000.0, 0));
    let b = add(&mut db, &electronic(v, 12_000.0, 10, "7e8"));
    let rows = db.mileage_readings_by_module(v, "7E8").unwrap();
    assert_eq!(rows.iter().map(|o| o.id).collect::<Vec<_>>(), vec![a, b]);
    assert!(
        rows.iter()
            .all(|o| o.confidence() == MileageConfidence::High)
    );
}

// ---------------------------------------------------------------- imports --

fn reading(pid: u16, raw: &str, at: TimestampMs) -> NewReading {
    NewReading {
        captured_at: at,
        ecu_address: "7E8".into(),
        service: 1,
        pid,
        name: "teste".into(),
        value: None,
        text_value: None,
        unit: "km".into(),
        raw_hex: raw.into(),
    }
}

#[test]
fn imports_an_existing_inspection_once() {
    let (mut db, v) = db_with_vehicle();
    let insp = db
        .start_inspection_at(
            &NewInspection {
                vehicle_id: v,
                odometer_km_reported: Some(123_456),
                ..NewInspection::default()
            },
            T0,
        )
        .unwrap();
    db.add_readings(
        insp.id,
        &[
            reading(0xA6, &a6_raw(123_456.7), T0 + 60_000),
            reading(0x31, "05DC", T0 + 61_000),
            reading(0x21, "00", T0 + 62_000),   // one byte: invalid
            reading(0x0C, "1AF8", T0 + 63_000), // RPM: not mileage
        ],
    )
    .unwrap();

    let first = db.import_inspection_mileage(insp.id).unwrap();
    assert_eq!(first.inserted.len(), 3);
    assert_eq!(first.rejected.len(), 1);
    assert!(first.rejected[0].contains("PID 21"));

    let again = db.import_inspection_mileage(insp.id).unwrap();
    assert!(again.inserted.is_empty());
    assert_eq!(again.already_imported, 3);

    let history = db.mileage_history(v).unwrap().observations;
    assert_eq!(history.len(), 3);
    let reported = &history[0];
    assert_eq!(reported.source, MileageSource::Inspection);
    assert_eq!(reported.km, 123_456);
    assert_eq!(reported.inspection_id, Some(insp.id));
    assert_eq!(reported.confidence(), MileageConfidence::Medium);
    let a6 = &history[1];
    assert_eq!(a6.source, MileageSource::Electronic);
    assert!((a6.value - 123_456.7).abs() < 1e-9);
    assert_eq!(a6.km, 123_457);
    assert_eq!(a6.confidence(), MileageConfidence::High);
    assert_eq!(
        history[2].quantity,
        MileageQuantity::DistanceSinceCodesCleared
    );
    assert_eq!(history[2].km, 1_500);
}

fn obd_json(vin: &str, a6: &str, value: f64) -> String {
    format!(
        r#"{{"format":"mdn-scan/mileage-read","version":1,
            "started_at":"2026-06-01T12:00:00Z","protocol":"ISO 15765-4 CAN (11 bit, 500 kbaud)",
            "vin":"{vin}",
            "readings":[{{"ecu":"7E8","service":1,"pid":166,"value":{value},"raw_hex":"{a6}"}},
                        {{"ecu":"7E8","service":1,"pid":49,"value":1500,"raw_hex":"05DC"}},
                        {{"ecu":"7E9","service":1,"pid":166,"value":null,"raw_hex":"0102"}}],
            "unsupported_pids":[33],
            "warnings":["PID 21: nenhum módulo informou suporte"]}}"#
    )
}

#[test]
fn imports_an_obd_session_validating_raw_bytes() {
    let (mut db, v) = db_with_vehicle();
    let read = parse_obd_mileage_json(&obd_json(VIN, &a6_raw(50_000.0), 50_000.0)).unwrap();
    let summary = db.import_obd_mileage(v, &read).unwrap();
    assert_eq!(summary.inserted.len(), 2);
    assert_eq!(summary.rejected.len(), 1, "{:?}", summary.rejected);
    assert!(summary.rejected[0].contains("7E9"));

    let again = db.import_obd_mileage(v, &read).unwrap();
    assert_eq!(again.already_imported, 2);
    assert!(again.inserted.is_empty());

    let o = db.mileage_observation(summary.inserted[0]).unwrap();
    assert_eq!(o.vin.as_deref(), Some(VIN));
    assert_eq!(o.protocol, "ISO 15765-4 CAN (11 bit, 500 kbaud)");
    assert_eq!(o.ecu_address, "7E8");
    assert_eq!(o.module, "ECU 7E8");
}

#[test]
fn obd_value_that_disagrees_with_its_raw_bytes_is_rejected() {
    let (mut db, v) = db_with_vehicle();
    let read = parse_obd_mileage_json(&obd_json(VIN, &a6_raw(50_000.0), 40_000.0)).unwrap();
    let summary = db.import_obd_mileage(v, &read).unwrap();
    assert_eq!(summary.inserted.len(), 1, "only the 0x31 counter is valid");
    assert!(summary.rejected.iter().any(|r| r.contains("não confere")));
}

#[test]
fn obd_session_without_date_stores_nothing() {
    let (mut db, v) = db_with_vehicle();
    let mut read = parse_obd_mileage_json(&obd_json(VIN, &a6_raw(1.0), 1.0)).unwrap();
    read.started_at = None;
    assert!(matches!(
        db.import_obd_mileage(v, &read),
        Err(DataError::InvalidMileage(_))
    ));
    assert!(db.mileage_history(v).unwrap().observations.is_empty());
}

// --------------------------------------------------------------- analysis --

#[test]
fn no_data_or_one_value_is_insufficient() {
    let (mut db, v) = db_with_vehicle();
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::InsufficientData);
    assert_eq!(a.latest_km, None);
    add(&mut db, &record(v, 10_000.0, 0));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::InsufficientData);
    assert_eq!(a.latest_km, Some(10_000));
    assert!(!a.limitations.is_empty());
}

#[test]
fn increasing_values_and_agreeing_modules_are_consistent() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 10_000.0, 0));
    add(&mut db, &record(v, 20_000.0, 100));
    add(&mut db, &electronic(v, 30_000.4, 200, "7E8"));
    add(&mut db, &record(v, 30_001.0, 200));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(
        a.classification,
        MileageClassification::Consistent,
        "{a:#?}"
    );
    assert!(a.inconsistencies.is_empty());
    assert_eq!(a.observations_used.len(), 4);
    assert_eq!(a.latest_km, Some(30_000), "electronic reading preferred");
}

#[test]
fn rollback_against_a_reliable_earlier_value() {
    let (mut db, v) = db_with_vehicle();
    let high = add(&mut db, &record(v, 80_000.0, 0));
    let low = add(&mut db, &record(v, 50_000.0, 100));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::PossibleRollback);
    let finding = &a.inconsistencies[0];
    assert_eq!(finding.kind, InconsistencyKind::Rollback);
    assert_eq!(finding.observation_ids, vec![high, low]);
    assert_eq!(finding.confidence, MileageConfidence::Medium);
    assert!(!finding.possible_explanations.is_empty());
    assert!(a.justification.contains("não é prova de adulteração"));
}

#[test]
fn rollback_with_a_low_confidence_value_is_only_inconsistent() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 80_000.0, 0));
    add(&mut db, &manual(v, 50_000.0, 100)); // no reference: Low
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::Inconsistent);
    assert_eq!(kinds(&a), vec![InconsistencyKind::Rollback]);
    assert_eq!(a.inconsistencies[0].confidence, MileageConfidence::Low);
}

#[test]
fn tolerance_absorbs_rounding() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 10_002.0, 0));
    add(&mut db, &record(v, 10_000.0, 1));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::Consistent);
    let a = db.analyze_mileage(v, 0, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::PossibleRollback);
    assert_eq!(a.tolerance_km, 0);
}

#[test]
fn module_divergence_in_the_same_session() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 60_000.0, 0));
    let ecu = add(&mut db, &electronic(v, 152_000.0, 0, "7E8"));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::Inconsistent);
    assert_eq!(kinds(&a), vec![InconsistencyKind::ModuleDivergence]);
    assert!(a.inconsistencies[0].observation_ids.contains(&ecu));
}

#[test]
fn dashboard_going_back_while_the_ecu_kept_its_value_is_a_possible_rollback() {
    // The classic pattern: never reported as a mere module replacement.
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 150_000.0, 0));
    add(&mut db, &electronic(v, 150_000.0, 0, "7E8"));
    add(&mut db, &record(v, 60_000.0, 200));
    add(&mut db, &electronic(v, 160_000.0, 200, "7E8"));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::PossibleRollback);
    let k = kinds(&a);
    assert!(k.contains(&InconsistencyKind::Rollback));
    assert!(k.contains(&InconsistencyKind::ModuleDivergence));
}

#[test]
fn value_below_another_module_history_is_incompatible() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &electronic(v, 90_000.0, 0, "7E8"));
    add(&mut db, &record(v, 40_000.0, 100));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::Inconsistent);
    assert_eq!(kinds(&a), vec![InconsistencyKind::IncompatibleWithHistory]);
}

#[test]
fn duplicates_are_reported_and_compared_once() {
    let (mut db, v) = db_with_vehicle();
    let first = add(&mut db, &record(v, 10_000.0, 0));
    let dup = add(&mut db, &record(v, 10_000.0, 0));
    add(&mut db, &record(v, 12_000.0, 30));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::Consistent);
    assert_eq!(kinds(&a), vec![InconsistencyKind::Duplicate]);
    assert_eq!(a.inconsistencies[0].observation_ids, vec![first, dup]);
    assert!(
        a.observations_excluded
            .iter()
            .any(|e| e.observation_id == dup)
    );
    assert!(!a.observations_used.contains(&dup));
}

#[test]
fn module_with_another_vehicle_vin_suggests_replacement() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 70_000.0, 0));
    add(&mut db, &record(v, 75_000.0, 100));
    let foreign = add(
        &mut db,
        &NewMileageObservation {
            vin: Some(OTHER_VIN.into()),
            ..electronic(v, 20_000.0, 100, "7E8")
        },
    );
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(
        a.classification,
        MileageClassification::ModuleReplacementSuspected
    );
    assert_eq!(kinds(&a), vec![InconsistencyKind::VinMismatch]);
    assert!(
        a.observations_excluded
            .iter()
            .any(|e| e.observation_id == foreign)
    );
}

#[test]
fn vin_mismatch_does_not_hide_a_rollback() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 70_000.0, 0));
    add(&mut db, &record(v, 30_000.0, 100));
    add(
        &mut db,
        &NewMileageObservation {
            vin: Some(OTHER_VIN.into()),
            ..electronic(v, 20_000.0, 100, "7E8")
        },
    );
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a.classification, MileageClassification::PossibleRollback);
    assert!(a.justification.contains("VIN de outro veículo"));
}

#[test]
fn miles_typed_as_km_is_offered_as_explanation() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 16_093.0, 0));
    add(&mut db, &record(v, 10_000.0, 1));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert!(
        a.inconsistencies[0].possible_explanations[0].contains("milhas"),
        "{:?}",
        a.inconsistencies[0]
    );
}

#[test]
fn partial_counter_above_the_odometer() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &electronic(v, 1_000.0, 0, "7E8"));
    add(
        &mut db,
        &NewMileageObservation {
            quantity: MileageQuantity::DistanceSinceCodesCleared,
            pid: Some(0x31),
            raw_response: "1388".into(), // 5000 km
            ..electronic(v, 5_000.0, 0, "7E8")
        },
    );
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(kinds(&a), vec![InconsistencyKind::CounterAboveOdometer]);
    assert_eq!(a.classification, MileageClassification::Inconsistent);
}

#[test]
fn undated_and_future_values_are_left_out() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 10_000.0, 0));
    let undated = add(
        &mut db,
        &NewMileageObservation {
            observed_at: None,
            ..record(v, 1.0, 0)
        },
    );
    let future = add(&mut db, &record(v, 1.0, 500));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    let excluded: Vec<i64> = a
        .observations_excluded
        .iter()
        .map(|e| e.observation_id)
        .collect();
    assert!(excluded.contains(&undated) && excluded.contains(&future));
    assert_eq!(kinds(&a), vec![InconsistencyKind::FutureDate]);
    assert!(a.limitations.iter().any(|l| l.contains("sem data")));
}

#[test]
fn row_edited_outside_the_application_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mdn.db");
    let mut db = Database::open(&path).unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap()
        .id;
    add(&mut db, &record(v, 80_000.0, 0));
    let edited = add(&mut db, &record(v, 90_000.0, 100));
    // Only by removing the protection first can a row be changed.
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch("DROP TRIGGER mileage_observations_are_immutable")
        .unwrap();
    raw.execute(
        "UPDATE mileage_observations SET value = 70000, km = 70000 WHERE id = ?1",
        [edited],
    )
    .unwrap();
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(kinds(&a), vec![InconsistencyKind::EvidenceAltered]);
    assert!(!a.observations_used.contains(&edited));
}

/// `km` is the column the rules compare: editing only it, and leaving the
/// hashed `value` alone, must be detected too.
#[test]
fn a_row_with_only_the_km_edited_is_reported_and_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mdn.db");
    let mut db = Database::open(&path).unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1234"))
        .unwrap()
        .id;
    add(&mut db, &record(v, 80_000.0, 0));
    let edited = add(&mut db, &record(v, 50_000.0, 100));
    // The rollback is visible before the edit...
    let before = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(
        before.classification,
        MileageClassification::PossibleRollback
    );

    let raw = Connection::open(&path).unwrap();
    raw.execute_batch("DROP TRIGGER mileage_observations_are_immutable")
        .unwrap();
    raw.execute(
        "UPDATE mileage_observations SET km = 90000 WHERE id = ?1",
        [edited],
    )
    .unwrap();

    // ...and the edit cannot hide it behind a consistent history.
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(kinds(&a), vec![InconsistencyKind::EvidenceAltered]);
    assert_eq!(a.classification, MileageClassification::Inconsistent);
    assert!(!a.observations_used.contains(&edited));
    assert_eq!(a.latest_km, Some(80_000));
}

/// The km check must not reject untouched rows: fractions and miles are
/// rounded the same way when stored and when verified.
#[test]
fn untouched_rows_with_fractions_and_miles_are_intact() {
    let (mut db, v) = db_with_vehicle();
    for (day, (value, unit)) in [
        (0.0, DistanceUnit::Km),
        (80_000.4, DistanceUnit::Km),
        (80_000.5, DistanceUnit::Km),
        (50_000.0, DistanceUnit::Mi),
        (62_137.3, DistanceUnit::Mi),
        (9_999_999.0, DistanceUnit::Km),
    ]
    .into_iter()
    .enumerate()
    {
        let mut new = record(v, value, i64::try_from(day).unwrap());
        new.unit = unit;
        add(&mut db, &new);
    }
    let history = db.mileage_history(v).unwrap();
    assert_eq!(history.observations.len(), 6);
    for o in &history.observations {
        assert!(o.evidence_intact(), "{} {:?} -> {}", o.value, o.unit, o.km);
    }
}

#[test]
fn analysis_is_deterministic() {
    let (mut db, v) = db_with_vehicle();
    add(&mut db, &record(v, 80_000.0, 0));
    add(&mut db, &electronic(v, 50_000.0, 100, "7E8"));
    add(&mut db, &record(v, 50_000.0, 100));
    let a = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    let b = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    assert_eq!(a, b);
}

// ------------------------------------------------------- stored analyses --

#[test]
fn analyses_are_stored_with_findings_and_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mdn.db");
    let (v, saved) = {
        let mut db = Database::open(&path).unwrap();
        let v = db
            .create_vehicle(&common::vehicle_input("ABC1234"))
            .unwrap()
            .id;
        add(&mut db, &record(v, 80_000.0, 0));
        add(&mut db, &record(v, 80_000.0, 0));
        add(&mut db, &record(v, 50_000.0, 100));
        let analysis = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
        let saved = db.save_mileage_analysis(&analysis).unwrap();
        assert_eq!(
            ext_data::mileage::MileageAnalysis {
                id: None,
                ..saved.clone()
            },
            analysis
        );
        assert!(matches!(
            db.save_mileage_analysis(&saved),
            Err(DataError::InvalidMileage(_))
        ));
        (v, saved)
    };
    let db = Database::open(&path).unwrap();
    assert_eq!(db.mileage_analyses(v).unwrap(), vec![saved.clone()]);
    assert_eq!(db.mileage_history(v).unwrap().observations.len(), 3);
    let raw = Connection::open(&path).unwrap();
    assert!(
        raw.execute(
            "UPDATE mileage_analyses SET classification = 'CONSISTENT'",
            []
        )
        .is_err()
    );
    assert!(
        raw.execute("UPDATE mileage_inconsistencies SET justification = ''", [])
            .is_err()
    );
}

#[test]
fn saving_an_analysis_is_all_or_nothing() {
    let (mut db, v) = db_with_vehicle();
    let other = other_vehicle(&mut db);
    let foreign = add(&mut db, &record(other, 1.0, 0));
    add(&mut db, &record(v, 1.0, 0));
    let mut analysis = db.analyze_mileage(v, DEFAULT_TOLERANCE_KM, NOW).unwrap();
    analysis.observations_used.push(foreign);
    assert!(matches!(
        db.save_mileage_analysis(&analysis),
        Err(DataError::InvalidMileage(_))
    ));
    assert!(db.mileage_analyses(v).unwrap().is_empty());
}

/// Exactly the document of `core/tests/mileage_test.cpp`
/// (`Mileage.JsonIsTheDocumentTheDatabaseImports`): the C++ writer and this
/// parser agree on the format, the number text and the raw bytes.
#[test]
fn parses_the_core_document() {
    let core = r#"{"format":"mdn-scan/mileage-read","version":1,"started_at":"2026-12-13T17:00:00Z","finished_at":"2026-12-13T17:00:03Z","transport":"fake","adapter_identity":"ELM327 v1.5","protocol":"ISO 15765-4 CAN (11 bit, 500 kbaud)","vin":"9BWZZZ377VT004251","readings":[{"ecu":"7E8","service":1,"pid":166,"name":"Odômetro","unit":"km","value":123456.7,"raw_hex":"00 12 D6 87"}],"unsupported_pids":[33],"warnings":["PID 31: \"NO DATA\""]}"#;
    let read = parse_obd_mileage_json(core).unwrap();
    let (mut db, v) = db_with_vehicle();
    let summary = db.import_obd_mileage(v, &read).unwrap();
    assert!(summary.rejected.is_empty(), "{:?}", summary.rejected);
    let o = db.mileage_observation(summary.inserted[0]).unwrap();
    assert!((o.value - 123_456.7).abs() < 1e-9);
    assert_eq!(o.raw_response, "0012D687");
    assert_eq!(o.confidence(), MileageConfidence::High);
    assert_eq!(read.unsupported_pids, vec![0x21]);
}
