//! Vehicle integrity: mileage (odometer) evidence and its analysis.
//!
//! Values are stored append-only with their origin, date, module, raw bytes
//! and a SHA-256 fingerprint ([`crate::Database::add_mileage_observation`],
//! [`crate::Database::import_inspection_mileage`],
//! [`crate::Database::import_obd_mileage`]); [`analyze`] applies fixed,
//! documented rules and reports patterns with their possible legitimate
//! explanations. Nothing here writes to the vehicle.

mod analysis;
mod model;
mod obd_json;

pub use analysis::{DEFAULT_TOLERANCE_KM, RULES_VERSION, analyze};
pub use model::{
    DistanceUnit, ExcludedObservation, InconsistencyKind, KM_PER_MILE, MAX_KM, MileageAnalysis,
    MileageClassification, MileageConfidence, MileageHistory, MileageInconsistency,
    MileageObservation, MileageQuantity, MileageSource, NewMileageObservation, PANEL_CHANNEL,
    decode_obd_distance,
};
pub use obd_json::{
    OBD_MILEAGE_FORMAT, ObdDistanceReading, ObdMileageRead, parse_obd_mileage_json,
};

/// Result of an import into the mileage history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MileageImportSummary {
    /// Observations stored.
    pub inserted: Vec<i64>,
    /// Values already imported before (same import key): not stored again.
    pub already_imported: usize,
    /// Values not stored, with the reason (invalid or inconsistent answers).
    pub rejected: Vec<String>,
}
