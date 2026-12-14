//! Writes a sample inspection report (in-memory database with fictitious
//! data) to the path given as first argument.
//!
//! `cargo run -p ext-data --example sample_report -- relatorio.pdf`

use ext_data::{
    Database, DtcKind, DtcOrigin, Fuel, InspectionUpdate, NewDtc, NewEcuInfo, NewInspection,
    NewReading, VehicleInput, Workshop, write_inspection_report,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "sample_report.pdf".to_owned());
    let mut db = Database::open_in_memory()?;
    db.save_workshop(&Workshop {
        name: "Auto Mecânica Conceição".into(),
        address: "Rua das Acácias, 123 — Centro — São João da Boa Vista/SP".into(),
        phone: "(19) 3623-0000".into(),
        technician_name: "José Ávila".into(),
        utc_offset_minutes: -180,
    })?;
    let vehicle = db.create_vehicle(&VehicleInput {
        plate: "abc1d23".into(),
        vin: Some("9BWZZZ377VT004251".into()),
        make: "Volkswagen".into(),
        model: "Gol 1.0 Trendline".into(),
        model_year: Some(2019),
        engine: "1.0 12V MPI".into(),
        fuel: Some(Fuel::Flex),
        color: "Prata".into(),
        owner_name: "João Conceição".into(),
        owner_phone: "(19) 99999-0000".into(),
        notes: String::new(),
    })?;
    let insp = db.start_inspection(&NewInspection {
        vehicle_id: vehicle.id,
        odometer_km_reported: Some(123_456),
        adapter_description: "ELM327 Bluetooth".into(),
        adapter_version: "ELM327 v1.5".into(),
        ..NewInspection::default()
    })?;
    db.update_inspection(
        insp.id,
        &InspectionUpdate {
            odometer_km_reported: Some(123_456),
            protocol: "ISO 15765-4 CAN (11 bit, 500 kbaud)".into(),
            vin_read_from_ecu: Some("9BWZZZ377VT004252".into()),
            mil_on: Some(true),
            notes: "Proprietário relata falhas na aceleração e consumo elevado. Verificação após \
                    troca da sonda lambda; retorno em 15 dias."
                .into(),
        },
    )?;
    db.add_dtcs(
        insp.id,
        &[
            NewDtc {
                code: "P0133".into(),
                kind: DtcKind::Stored,
                ecu_address: "7E8".into(),
                description: Some("Sensor de oxigênio (banco 1, sensor 1) — resposta lenta".into()),
                origin: DtcOrigin::Generic,
            },
            NewDtc {
                code: "P1234".into(),
                kind: DtcKind::Pending,
                ecu_address: "7E8".into(),
                description: None,
                origin: DtcOrigin::Manufacturer,
            },
            NewDtc {
                code: "P0420".into(),
                kind: DtcKind::Permanent,
                ecu_address: "7E8".into(),
                description: None,
                origin: DtcOrigin::Generic,
            },
        ],
    )?;
    let start = insp.started_at;
    let readings: Vec<NewReading> = (0..60_i64)
        .map(|i| {
            let (pid, name, value, unit) = match i % 4 {
                0 => (0x0C, "Rotação do motor", 812.5 + i as f64, "rpm"),
                1 => (0x05, "Temperatura do líquido de arrefecimento", 91.0, "°C"),
                2 => (0x0D, "Velocidade do veículo", 0.0, "km/h"),
                _ => (0x11, "Posição absoluta da borboleta", 14.12, "%"),
            };
            NewReading {
                captured_at: start + i * 500,
                ecu_address: "7E8".into(),
                service: 0x01,
                pid,
                name: name.into(),
                value: Some(value),
                text_value: None,
                unit: unit.into(),
                raw_hex: "41 0C 0C B2".into(),
            }
        })
        .collect();
    db.add_readings(insp.id, &readings)?;
    db.add_ecu_info(
        insp.id,
        &[
            NewEcuInfo {
                ecu_address: "7E8".into(),
                key: "vin".into(),
                value: "9BWZZZ377VT004252".into(),
                raw_hex: String::new(),
            },
            NewEcuInfo {
                ecu_address: "7E8".into(),
                key: "calibration_id".into(),
                value: "030906032CF".into(),
                raw_hex: String::new(),
            },
            NewEcuInfo {
                ecu_address: "7E8".into(),
                key: "cvn".into(),
                value: "1A2B3C4D".into(),
                raw_hex: String::new(),
            },
        ],
    )?;
    db.finish_inspection(insp.id)?;

    let detail = db.inspection_detail(insp.id)?;
    write_inspection_report(&detail, &db.workshop()?, &path)?;
    println!("{path}");
    Ok(())
}
