//! End-to-end tests of the `mdn-scan-km` program and of the mileage PDF.
//! Fixtures only: no vehicle is involved.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::path::Path;
use std::process::{Command, Output};

use ext_data::mileage::{
    DEFAULT_TOLERANCE_KM, DistanceUnit, MileageQuantity, MileageSource, NewMileageObservation,
};
use ext_data::{Database, render_mileage_report_at};

const KM: &str = env!("CARGO_BIN_EXE_mdn-scan-km");

fn km(db: &Path, args: &[&str]) -> Output {
    Command::new(KM)
        .arg("--db")
        .arg(db)
        .args(args)
        .env_remove("MDN_SCAN_DB")
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

/// Database file with the sample vehicle (id 1) and its inspection.
fn setup(dir: &Path) -> (std::path::PathBuf, i64) {
    let path = dir.join("mdn.db");
    let mut db = Database::open(&path).unwrap();
    let inspection = common::sample(&mut db, 3);
    (path, inspection)
}

#[test]
fn add_history_analyze_and_report() {
    let dir = tempfile::tempdir().unwrap();
    let (db, inspection) = setup(dir.path());

    let o = km(&db, &["import", "--inspection", &inspection.to_string()]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("1 registro(s) importado(s)"),
        "{}",
        stdout(&o)
    );

    let o = km(
        &db,
        &[
            "add",
            "--vehicle-id",
            "1",
            "--km",
            "150000",
            "--date",
            "2025-01-10",
            "--source",
            "historical",
            "--reference",
            "NF 4471",
            "--origin",
            "Concessionária",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("150.000 km"), "{}", stdout(&o));

    let o = km(&db, &["history", "--vehicle-id", "1"]);
    assert!(o.status.success());
    let text = stdout(&o);
    assert!(
        text.contains("150.000 km") && text.contains("123.456 km"),
        "{text}"
    );
    assert!(text.contains("Registro histórico") && text.contains("NF 4471"));

    let o = km(&db, &["analyze", "--vehicle-id", "1", "--json"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let json: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(json["classification"], "POSSIBLE_ROLLBACK");
    assert_eq!(
        json["id"],
        serde_json::Value::Null,
        "analyze does not store"
    );
    assert_eq!(json["inconsistencies"][0]["kind"], "rollback");

    let o = km(&db, &["analyze", "--vehicle-id", "1"]);
    let text = stdout(&o);
    assert!(text.contains("Possível redução de quilometragem"), "{text}");
    assert!(text.contains("Justificativa:") && text.contains("Limitações:"));

    let pdf = dir.path().join("km.pdf");
    let o = km(
        &db,
        &[
            "report",
            "--vehicle-id",
            "1",
            "--output",
            pdf.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("Análise nº 1 gravada"));
    let text = common::extract_flat(&std::fs::read(&pdf).unwrap());
    for expected in [
        "Relatório de Integridade de Quilometragem",
        "Análise nº 1",
        "9BWZZZ377VT004251",
        "Evidências eletrônicas",
        "Informações declaradas",
        "Concessionária",
        "NF 4471",
        "Inconsistências encontradas (inferência do sistema)",
        "Possíveis explicações legítimas",
        "Limitações",
        "Conclusão (inferência do sistema)",
        "não é laudo pericial nem prova de adulteração",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    let stored = Database::open(&db).unwrap().mileage_analyses(1).unwrap();
    assert_eq!(stored.len(), 1);
}

#[test]
fn usage_errors_exit_with_2_and_never_create_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nao-existe.db");
    let o = km(&missing, &["history", "--vehicle-id", "1"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("não encontrado"));
    assert!(!missing.exists());

    let (db, _) = setup(dir.path());
    for args in [
        &["bogus"][..],
        &["history"],
        &["add", "--vehicle-id", "1", "--km", "10"],
        &[
            "add",
            "--vehicle-id",
            "1",
            "--km",
            "10",
            "--date",
            "2026-02-31",
        ],
        &[
            "add",
            "--vehicle-id",
            "1",
            "--km",
            "x",
            "--date",
            "2026-01-01",
        ],
        &[
            "add",
            "--vehicle-id",
            "1",
            "--km",
            "1",
            "--date",
            "2026-01-01",
            "--source",
            "electronic",
        ],
        &["import"],
        &["history", "--vehicle-id"],
    ] {
        let o = km(&db, args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
    }
}

#[test]
fn data_errors_exit_with_1() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = setup(dir.path());
    let o = km(&db, &["history", "--vehicle-id", "99"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("Veículo nº 99"));
    let o = km(
        &db,
        &[
            "add",
            "--vehicle-id",
            "1",
            "--km",
            "5",
            "--date",
            "2026-01-01",
            "--source",
            "historical",
        ],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("quilometragem inválido"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn imports_an_obd_file_and_reports_unsupported_pids() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = setup(dir.path());
    let file = dir.path().join("km.json");
    std::fs::write(
        &file,
        r#"{"format":"mdn-scan/mileage-read","version":1,"started_at":"2026-12-13T17:00:00Z",
           "protocol":"ISO 15765-4 CAN (11 bit, 500 kbaud)","vin":"9BWZZZ377VT004251",
           "readings":[{"ecu":"7E8","service":1,"pid":166,"value":123460.5,"raw_hex":"0012D6AD"}],
           "unsupported_pids":[33,49],"warnings":[]}"#,
    )
    .unwrap();
    let o = km(
        &db,
        &[
            "import",
            "--vehicle-id",
            "1",
            "--obd",
            file.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let text = stdout(&o);
    assert!(
        text.contains("PID 21: nenhum módulo") && text.contains("PID 31"),
        "{text}"
    );
    assert!(text.contains("1 registro(s) importado(s)"));
    let o = km(
        &db,
        &[
            "import",
            "--vehicle-id",
            "1",
            "--obd",
            file.to_str().unwrap(),
        ],
    );
    assert!(stdout(&o).contains("0 registro(s) importado(s); 1 já importado(s)"));
}

/// From an empty database to the PDF using only the program, by plate.
#[test]
fn full_flow_from_vehicle_registration_to_report() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mdn.db");
    let ok = |args: &[&str]| {
        let o = km(&db, args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        stdout(&o)
    };
    ok(&["init"]);
    assert!(ok(&["vehicle", "list"]).contains("Nenhum veículo"));

    let out = ok(&[
        "vehicle",
        "add",
        "--plate",
        "abc-1234",
        "--vin",
        "9BWZZZ377VT004251",
        "--make",
        "Volkswagen",
        "--model",
        "Gol",
        "--year",
        "2019",
        "--fuel",
        "flex",
        "--owner",
        "João Conceição",
    ]);
    assert!(
        out.contains("Cadastrado: Veículo nº 1 — placa ABC-1234 — VIN 9BWZZZ377VT004251")
            && out.contains("Volkswagen Gol 2019"),
        "{out}"
    );

    for (value, date) in [("80000", "2024-01-10"), ("50000", "2025-01-10")] {
        ok(&[
            "add",
            "--plate",
            "ABC1234",
            "--km",
            value,
            "--date",
            date,
            "--source",
            "historical",
            "--reference",
            "NF 1",
        ]);
    }
    assert!(ok(&["history", "--plate", "abc 1234"]).contains("80.000 km"));
    let out = ok(&["analyze", "--plate", "ABC-1234"]);
    assert!(out.contains("POSSIBLE_ROLLBACK"), "{out}");
    let pdf = dir.path().join("km.pdf");
    ok(&[
        "report",
        "--plate",
        "ABC1234",
        "--output",
        pdf.to_str().unwrap(),
    ]);
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
}

/// Editing changes only what was given; the mileage history stays.
#[test]
fn vehicle_edit_and_search() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = setup(dir.path());
    let o = km(
        &db,
        &[
            "vehicle",
            "edit",
            "--vehicle-id",
            "1",
            "--plate",
            "XYZ9A87",
            "--color",
            "Azul",
            "--json",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["plate"], "XYZ9A87");
    assert_eq!(v["color"], "Azul");
    assert_eq!(v["vin"], "9BWZZZ377VT004251");
    assert_eq!(v["owner_name"], "João Conceição");
    assert_eq!(v["fuel"], "flex");
    assert_eq!(v["model_year"], 2019);

    let o = km(&db, &["vehicle", "list", "--search", "conceicao"]);
    assert!(stdout(&o).contains("XYZ9A87"), "{}", stdout(&o));
    let o = km(&db, &["vehicle", "list", "--search", "inexistente"]);
    assert!(stdout(&o).contains("Nenhum veículo"));
}

#[test]
fn vehicle_errors() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = setup(dir.path());
    for (args, code, message) in [
        (&["vehicle"][..], 2, "vehicle add"),
        (&["vehicle", "bogus"], 2, "vehicle bogus"),
        (&["vehicle", "add"], 2, "--plate"),
        (
            &["vehicle", "edit", "--plate", "ABC1D23"],
            2,
            "--vehicle-id",
        ),
        (
            &["vehicle", "add", "--plate", "AAA1111", "--fuel", "agua"],
            2,
            "combustível",
        ),
        (
            &["vehicle", "add", "--plate", "AAA1111", "--year", "x"],
            2,
            "ano inválido",
        ),
        (&["vehicle", "add", "--plate", "errada"], 1, "errada"),
        (
            &["vehicle", "add", "--plate", "AAA1111", "--vin", "123"],
            1,
            "123",
        ),
        (&["vehicle", "add", "--plate", "abc1d23"], 1, "ABC1D23"),
        (
            &["vehicle", "edit", "--vehicle-id", "99", "--color", "x"],
            1,
            "nº 99",
        ),
        (&["history", "--plate", "AAA1111"], 1, "vehicle add"),
        (
            &["history", "--plate", "ABC1D23", "--vehicle-id", "7"],
            1,
            "nº 1",
        ),
    ] {
        let o = km(&db, args);
        assert_eq!(o.status.code(), Some(code), "{args:?}: {}", stderr(&o));
        let first = stderr(&o).split("\n\n").next().unwrap().to_owned();
        assert!(first.contains(message), "{args:?}: {first}");
    }
    let o = km(&db, &["vehicle", "list", "--json"]);
    let list: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1, "nothing was stored");
}

/// An odometer edited directly in the database file is shown by `km analyze`.
#[test]
fn analyze_shows_an_odometer_edited_in_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = setup(dir.path());
    for (value, date) in [("80000", "2024-01-10"), ("50000", "2025-01-10")] {
        let o = km(
            &db,
            &["add", "--vehicle-id", "1", "--km", value, "--date", date],
        );
        assert!(o.status.success(), "{}", stderr(&o));
    }
    let raw = rusqlite::Connection::open(&db).unwrap();
    raw.execute_batch(
        "DROP TRIGGER mileage_observations_are_immutable;
         UPDATE mileage_observations SET km = 90000 WHERE km = 50000;",
    )
    .unwrap();
    drop(raw);

    let o = km(&db, &["analyze", "--vehicle-id", "1", "--json"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let json: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(json["classification"], "INCONSISTENT", "{json}");
    assert_eq!(json["inconsistencies"][0]["kind"], "evidence_altered");
    assert_eq!(json["latest_km"], 80_000);
}

/// Text of an OBD file cannot control the terminal nor forge output lines.
#[test]
fn obd_file_text_cannot_control_the_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = setup(dir.path());
    let file = dir.path().join("km.json");
    std::fs::write(
        &file,
        r#"{"format":"mdn-scan/mileage-read","version":1,
            "started_at":"2026-01-10T10:00:00Z","protocol":"CAN",
            "readings":[{"ecu":"7E8\u001b[2J","service":1,"pid":166,
                         "raw_hex":"\u009b1A\nRejeitado: nada"}],
            "warnings":["PID 31\u001b]0;x\u0007\r\nClassificação: Consistente"]}"#,
    )
    .unwrap();
    let o = km(
        &db,
        &[
            "import",
            "--vehicle-id",
            "1",
            "--obd",
            file.to_str().unwrap(),
        ],
    );
    let text = stdout(&o) + &stderr(&o);
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
    assert!(
        text.contains(r"Aviso da leitura: PID 31\u001b]0;x\u0007\u000d\u000aClassificação"),
        "{text}"
    );
    assert!(text.contains(r"7E8\u001b[2J"), "{text}");
    for forged in ["\nClassificação:", "\nRejeitado: nada"] {
        assert!(!text.contains(forged), "{text}");
    }
}

#[test]
fn mileage_report_separates_evidence_from_declarations() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&common::vehicle_input("ABC1D23"))
        .unwrap();
    let declared = NewMileageObservation {
        vehicle_id: v.id,
        inspection_id: None,
        source: MileageSource::HistoricalRecord,
        quantity: MileageQuantity::Odometer,
        value: 6_000.0,
        unit: DistanceUnit::Mi,
        observed_at: Some(1_767_225_600_000),
        module: String::new(),
        ecu_address: String::new(),
        service: None,
        pid: None,
        vin: None,
        protocol: String::new(),
        origin: "Manual de manutenção".into(),
        raw_response: String::new(),
        reference: "Carimbo revisão 10.000".into(),
        notes: String::new(),
    };
    db.add_mileage_observation(&declared).unwrap();
    db.add_mileage_observation(&NewMileageObservation {
        source: MileageSource::Electronic,
        value: 12_000.5,
        unit: DistanceUnit::Km,
        observed_at: Some(1_767_225_600_000 + 86_400_000),
        module: "ECU 7E8".into(),
        ecu_address: "7E8".into(),
        service: Some(1),
        pid: Some(0xA6),
        protocol: "ISO 15765-4 CAN".into(),
        raw_response: "0001D4C5".into(),
        origin: "teste".into(),
        reference: String::new(),
        ..declared
    })
    .unwrap();
    let history = db.mileage_history(v.id).unwrap();
    let analysis = db
        .analyze_mileage(v.id, DEFAULT_TOLERANCE_KM, 1_797_181_600_000)
        .unwrap();
    let pdf = render_mileage_report_at(&history, &analysis, &common::workshop(), 1_797_181_600_000)
        .unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let text = common::extract_flat(&pdf);
    for expected in [
        "Análise não gravada",
        "6.000 mi (9.656 km)",
        "12.000,5 km",
        "0001D4C5",
        "Odômetro (PID A6)",
        "Manual de manutenção",
        "Consistente",
        "Confiança: Alta",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    // Same inputs, same bytes.
    assert_eq!(
        pdf,
        render_mileage_report_at(&history, &analysis, &common::workshop(), 1_797_181_600_000)
            .unwrap()
    );
}
