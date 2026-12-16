//! Data, licensing and content packages for MDN Scan (GDExtension).
//!
//! Current scope: local persistence of workshop settings, vehicles and
//! diagnostic sessions in SQLite ([`Database`]), backups, and the PDF
//! inspection report ([`render_inspection_report`]). The API is plain,
//! synchronous Rust. With the default `godot` feature the crate also
//! registers the Godot class `MdnDatabase` (see `godot_api.rs`).

mod backup;
mod db;
mod digest;
mod error;
mod format;
#[macro_use]
mod model;
pub mod mileage;
mod pdf_text;
pub mod remap;
mod report;
mod scan_json;
pub mod terminal;
mod validate;

#[cfg(feature = "godot")]
mod godot_api;

pub use backup::{BackupImport, BackupStatus, MAX_REMINDER_DAYS};
pub use db::{Database, DatabaseInit, SCHEMA_VERSION, now_ms};
pub use digest::{crc32, sha256_hex};
pub use error::{DataError, Result};
pub use format::{
    format_datetime_pt, format_decimal_pt, format_thousands, format_time_pt, parse_iso8601,
};
pub use model::{
    Dtc, DtcKind, DtcOrigin, EcuInfo, Fuel, ImportSummary, Inspection, InspectionDetail,
    InspectionStatus, InspectionSummary, InspectionUpdate, MANUFACTURER_DTC_TEXT,
    NO_DESCRIPTION_TEXT, NewDtc, NewEcuInfo, NewInspection, NewReading, Reading, ScanImport,
    TimestampMs, Vehicle, VehicleInput, VinComparison, Workshop, ecu_info_label,
};
pub use report::{
    DISCLAIMER, REMAP_DISCLAIMER, render_inspection_report, render_inspection_report_at,
    render_mileage_report_at, render_remap_report_at, write_inspection_report,
    write_mileage_report, write_remap_report,
};
pub use scan_json::{parse_readings_json, parse_scan_json};
pub use validate::{
    PlateFormat, display_plate, normalize_dtc_code, normalize_plate, normalize_vin, plate_format,
};

/// Version of this crate (kept in sync with the release by release-please).
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn version_is_semver() {
        let parts: Vec<u32> = version().split('.').map(|p| p.parse().unwrap()).collect();
        assert_eq!(parts.len(), 3);
    }
}
