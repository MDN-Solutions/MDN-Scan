//! Parsing of the `ScanReport` JSON produced by the C++ diagnostic core
//! (`core/src/diag/scan.cpp`, `to_json`). Unknown fields are ignored so the
//! core can add data without breaking older builds; malformed JSON or
//! invalid values are rejected before anything is stored.

use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::format::parse_iso8601;
use crate::model::{DtcKind, DtcOrigin, NewDtc, NewEcuInfo, NewReading, ScanImport, TimestampMs};
use crate::validate::normalize_dtc_code;

#[derive(Debug, Deserialize)]
struct ScanReportJson {
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    finished_at: Option<String>,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    adapter_identity: Option<String>,
    #[serde(default)]
    adapter_description: Option<String>,
    #[serde(default)]
    battery_voltage: Option<f64>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    vin: Option<String>,
    #[serde(default)]
    mil_on: Option<bool>,
    #[serde(default)]
    dtc_count_reported: Option<u32>,
    #[serde(default)]
    dtcs: Vec<DtcJson>,
    #[serde(default)]
    readings: Vec<ReadingJson>,
    #[serde(default)]
    ecu_info: Vec<EcuInfoJson>,
    #[serde(default)]
    warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct DtcJson {
    ecu: String,
    code: String,
    kind: String,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

/// Reading object (`readings` of the scan, and live readings).
#[derive(Debug, Deserialize)]
struct ReadingJson {
    ecu: String,
    service: u8,
    pid: u16,
    name: String,
    #[serde(default)]
    unit: String,
    #[serde(default)]
    value: Option<f64>,
    #[serde(default)]
    text_value: Option<String>,
    #[serde(default)]
    raw_hex: String,
    /// Unix ms; live readings may carry their own capture time.
    #[serde(default)]
    captured_at: Option<TimestampMs>,
}

#[derive(Debug, Deserialize)]
struct EcuInfoJson {
    ecu: String,
    key: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    raw_hex: String,
}

fn json_error(e: &serde_json::Error) -> DataError {
    DataError::InvalidJson(e.to_string())
}

fn timestamp(field: &str, value: Option<&str>) -> Result<Option<TimestampMs>> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(text) => parse_iso8601(text)
            .map(Some)
            .ok_or_else(|| DataError::InvalidJson(format!("{field}: invalid date {text:?}"))),
    }
}

impl ReadingJson {
    fn into_new(self, default_time: TimestampMs) -> NewReading {
        NewReading {
            captured_at: self.captured_at.unwrap_or(default_time),
            ecu_address: self.ecu,
            service: self.service,
            pid: self.pid,
            name: self.name,
            value: self.value,
            text_value: self.text_value,
            unit: self.unit,
            raw_hex: self.raw_hex,
        }
    }
}

/// Parses a `ScanReport` JSON. Readings without `captured_at` get the scan
/// end time (or start time, or `now` when the scan has no dates).
///
/// # Errors
/// [`DataError::InvalidJson`] for malformed JSON, wrong types, invalid
/// dates, DTC kinds/origins or codes.
pub fn parse_scan_json(json: &str, now: TimestampMs) -> Result<ScanImport> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| json_error(&e))?;
    if !value.is_object() {
        return Err(DataError::InvalidJson(
            "ScanReport must be a JSON object".to_owned(),
        ));
    }
    let report: ScanReportJson = serde_json::from_value(value).map_err(|e| json_error(&e))?;
    let started_at = timestamp("started_at", report.started_at.as_deref())?;
    let finished_at = timestamp("finished_at", report.finished_at.as_deref())?;
    let reading_time = finished_at.or(started_at).unwrap_or(now);

    let mut dtcs = Vec::with_capacity(report.dtcs.len());
    for d in report.dtcs {
        let kind = DtcKind::parse(&d.kind)
            .map_err(|_| DataError::InvalidJson(format!("dtcs.kind: {:?}", d.kind)))?;
        let code = normalize_dtc_code(&d.code)
            .map_err(|_| DataError::InvalidJson(format!("dtcs.code: {:?}", d.code)))?;
        let origin = match d.origin.as_deref() {
            None => DtcOrigin::from_code(&code),
            Some(o) => DtcOrigin::parse(o)
                .map_err(|_| DataError::InvalidJson(format!("dtcs.origin: {o:?}")))?,
        };
        dtcs.push(NewDtc {
            code,
            kind,
            ecu_address: d.ecu,
            description: d.description,
            origin,
        });
    }

    Ok(ScanImport {
        started_at,
        finished_at,
        transport: report.transport.unwrap_or_default(),
        adapter_identity: report.adapter_identity.unwrap_or_default(),
        adapter_description: report.adapter_description.unwrap_or_default(),
        battery_voltage: report.battery_voltage,
        protocol: report.protocol.unwrap_or_default(),
        vin: report.vin,
        mil_on: report.mil_on,
        dtc_count_reported: report.dtc_count_reported,
        dtcs,
        readings: report
            .readings
            .into_iter()
            .map(|r| r.into_new(reading_time))
            .collect(),
        ecu_info: report
            .ecu_info
            .into_iter()
            .map(|e| NewEcuInfo {
                ecu_address: e.ecu,
                key: e.key,
                value: e.value,
                raw_hex: e.raw_hex,
            })
            .collect(),
        warnings: report.warnings,
    })
}

/// Parses a JSON array of reading objects (same schema as the scan's
/// `readings`, plus optional `captured_at` in Unix ms and `text_value`).
/// Readings without `captured_at` get `now`.
///
/// # Errors
/// [`DataError::InvalidJson`] for malformed JSON or wrong types.
pub fn parse_readings_json(json: &str, now: TimestampMs) -> Result<Vec<NewReading>> {
    let readings: Vec<ReadingJson> = serde_json::from_str(json).map_err(|e| json_error(&e))?;
    Ok(readings.into_iter().map(|r| r.into_new(now)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCAN: &str = r#"{
        "started_at":"2026-12-13T21:19:04Z","finished_at":"2026-12-13T21:19:06Z",
        "transport":"127.0.0.1:35000","adapter_identity":"ELM327 v1.5",
        "adapter_description":"OBDII to RS232 Interpreter","battery_voltage":13.1,
        "protocol":"ISO 15765-4 CAN (11 bits, 500 kbaud)","vin":"WP0ZZZ99ZTS390000",
        "vin_info":{"wmi":"WP0","manufacturer":"","country":"Alemanha","model_year":2026},
        "mil_on":true,"dtc_count_reported":2,
        "dtcs":[{"ecu":"7E8","code":"P0133","kind":"stored","origin":"generic","description":"Sonda"},
                {"ecu":"7E8","code":"p1234","kind":"pending","description":null}],
        "readings":[{"ecu":"7E8","service":1,"pid":12,"name":"Rotação do motor","unit":"rpm","value":1303.75,"raw_hex":"14 5F"},
                    {"ecu":"7E8","service":1,"pid":13,"name":"Velocidade","unit":"km/h","value":null,"raw_hex":""}],
        "ecu_info":[{"ecu":"7E8","key":"calibration_id","value":"312J6000","raw_hex":"33 31"}],
        "warnings":["PID A6: unexpected_response"],
        "future_field":{"anything":[1,2,3]}
    }"#;

    #[test]
    fn parses_scan_report() {
        let scan = parse_scan_json(SCAN, 5).unwrap();
        assert_eq!(scan.started_at, Some(1_797_196_744_000));
        assert_eq!(scan.finished_at, Some(1_797_196_746_000));
        assert_eq!(scan.adapter_identity, "ELM327 v1.5");
        assert_eq!(scan.battery_voltage, Some(13.1));
        assert_eq!(scan.mil_on, Some(true));
        assert_eq!(scan.dtc_count_reported, Some(2));
        assert_eq!(scan.dtcs.len(), 2);
        assert_eq!(scan.dtcs[1].code, "P1234");
        assert_eq!(scan.dtcs[1].origin, DtcOrigin::Manufacturer);
        assert_eq!(scan.readings.len(), 2);
        assert_eq!(scan.readings[0].captured_at, 1_797_196_746_000);
        assert_eq!(scan.readings[1].value, None);
        assert_eq!(scan.ecu_info[0].key, "calibration_id");
        assert_eq!(scan.warnings.len(), 1);
    }

    #[test]
    fn minimal_and_null_fields() {
        let scan =
            parse_scan_json(r#"{"vin":null,"mil_on":null,"battery_voltage":null}"#, 7).unwrap();
        assert_eq!(scan.vin, None);
        assert!(scan.dtcs.is_empty());
        assert_eq!(scan.started_at, None);
    }

    #[test]
    fn rejects_malformed() {
        for bad in [
            "",
            "{",
            "[]",
            r#"{"dtcs":[{"ecu":"7E8","code":"P0133","kind":"weird"}]}"#,
            r#"{"dtcs":[{"ecu":"7E8","code":"X0133","kind":"stored"}]}"#,
            r#"{"dtcs":[{"ecu":"7E8","code":"P0133","kind":"stored","origin":"alien"}]}"#,
            r#"{"readings":[{"ecu":"7E8","service":300,"pid":12,"name":"x"}]}"#,
            r#"{"readings":[{"ecu":"7E8","service":1,"pid":12}]}"#,
            r#"{"mil_on":"yes"}"#,
            r#"{"started_at":"ontem"}"#,
        ] {
            assert!(
                matches!(parse_scan_json(bad, 0), Err(DataError::InvalidJson(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn live_readings() {
        let r = parse_readings_json(
            r#"[{"ecu":"7E8","service":1,"pid":12,"name":"Rotação","unit":"rpm","value":800,"raw_hex":"0C 80"},
                {"ecu":"7E8","service":1,"pid":12,"name":"Rotação","value":810,"captured_at":42}]"#,
            1000,
        )
        .unwrap();
        assert_eq!(r[0].captured_at, 1000);
        assert_eq!(r[1].captured_at, 42);
        assert_eq!(r[1].unit, "");
        assert!(parse_readings_json("{}", 0).is_err());
    }
}
