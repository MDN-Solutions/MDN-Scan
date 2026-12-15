//! Parsing of the JSON written by `mdn-scan km read` (C++ core,
//! `core/src/diag/mileage.cpp`, `to_json(const MileageRead&)`).

use serde::Deserialize;

use crate::digest::sha256_hex;
use crate::error::{DataError, Result};
use crate::format::parse_iso8601;
use crate::model::TimestampMs;

/// Value of `"format"` in the document.
pub const OBD_MILEAGE_FORMAT: &str = "mdn-scan/mileage-read";

#[derive(Debug, Deserialize)]
struct ReadJson {
    format: String,
    version: u32,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    vin: Option<String>,
    #[serde(default)]
    readings: Vec<ReadingJson>,
    #[serde(default)]
    unsupported_pids: Vec<u16>,
    #[serde(default)]
    warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ReadingJson {
    ecu: String,
    service: u8,
    pid: u16,
    #[serde(default)]
    value: Option<f64>,
    #[serde(default)]
    raw_hex: String,
}

/// One answer of a vehicle module to PID 0xA6, 0x31 or 0x21.
#[derive(Debug, Clone, PartialEq)]
pub struct ObdDistanceReading {
    /// ECU address ("7E8").
    pub ecu: String,
    /// OBD service (always 1 for these PIDs).
    pub service: u8,
    /// PID.
    pub pid: u16,
    /// Value decoded by the core, if it decoded one.
    pub value: Option<f64>,
    /// Data bytes as received (hex).
    pub raw_hex: String,
}

/// A mileage reading session from the OBD port.
#[derive(Debug, Clone, PartialEq)]
pub struct ObdMileageRead {
    /// Start of the session, UTC.
    pub started_at: Option<TimestampMs>,
    /// OBD protocol.
    pub protocol: String,
    /// First valid VIN the vehicle reported.
    pub vin: Option<String>,
    /// Answers received.
    pub readings: Vec<ObdDistanceReading>,
    /// PIDs no module declared as supported.
    pub unsupported_pids: Vec<u16>,
    /// Steps that failed (timeouts, invalid answers).
    pub warnings: Vec<String>,
    /// SHA-256 of the document, identifies the session in import keys.
    pub document_sha256: String,
}

/// Parses the JSON of `mdn-scan km read`.
///
/// # Errors
/// [`DataError::InvalidJson`] for malformed JSON, another format or an
/// unsupported version.
pub fn parse_obd_mileage_json(text: &str) -> Result<ObdMileageRead> {
    let doc: ReadJson =
        serde_json::from_str(text).map_err(|e| DataError::InvalidJson(e.to_string()))?;
    if doc.format != OBD_MILEAGE_FORMAT || doc.version != 1 {
        return Err(DataError::InvalidJson(format!(
            "expected {OBD_MILEAGE_FORMAT} version 1, found {} version {}",
            doc.format, doc.version
        )));
    }
    let started_at = match doc.started_at.as_deref() {
        Some(t) => Some(
            parse_iso8601(t)
                .ok_or_else(|| DataError::InvalidJson(format!("invalid started_at: {t:?}")))?,
        ),
        None => None,
    };
    Ok(ObdMileageRead {
        started_at,
        protocol: doc.protocol.trim().to_owned(),
        vin: doc
            .vin
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty()),
        readings: doc
            .readings
            .into_iter()
            .map(|r| ObdDistanceReading {
                ecu: r.ecu,
                service: r.service,
                pid: r.pid,
                value: r.value,
                raw_hex: r.raw_hex,
            })
            .collect(),
        unsupported_pids: doc.unsupported_pids,
        warnings: doc.warnings,
        document_sha256: sha256_hex(text.as_bytes()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_other_documents() {
        assert!(parse_obd_mileage_json("{").is_err());
        assert!(parse_obd_mileage_json(r#"{"format":"x","version":1}"#).is_err());
        assert!(
            parse_obd_mileage_json(r#"{"format":"mdn-scan/mileage-read","version":2}"#).is_err()
        );
        assert!(
            parse_obd_mileage_json(
                r#"{"format":"mdn-scan/mileage-read","version":1,"started_at":"ontem"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn reads_a_session() {
        let read = parse_obd_mileage_json(
            r#"{"format":"mdn-scan/mileage-read","version":1,
                "started_at":"2026-03-01T10:00:00Z","protocol":"ISO 15765-4 CAN",
                "vin":"9BWAA05U7CP123456","unknown":true,
                "readings":[{"ecu":"7E8","service":1,"pid":166,"value":12345.6,
                             "raw_hex":"0001E240"}],
                "unsupported_pids":[33],"warnings":["PID 31: NO DATA"]}"#,
        )
        .unwrap();
        assert_eq!(read.started_at, parse_iso8601("2026-03-01T10:00:00Z"));
        assert_eq!(read.readings.len(), 1);
        assert_eq!(read.unsupported_pids, vec![0x21]);
        assert_eq!(read.document_sha256.len(), 64);
    }
}
