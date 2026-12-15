//! Domain types of the mileage (odometer) integrity analysis.

use crate::digest::sha256_hex;
use crate::error::{DataError, Result};
use crate::model::{TimestampMs, Vehicle};

/// Where a mileage value came from. The source decides how much the value
/// can be trusted (see [`MileageObservation::confidence`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MileageSource {
    /// Typed by the user without being tied to an inspection.
    Manual,
    /// Odometer typed by the technician in an inspection (`odometer_km_reported`).
    Inspection,
    /// Read from a vehicle module over OBD-II, with the raw response kept.
    Electronic,
    /// Taken from an external record (service invoice, inspection
    /// certificate, maintenance book...), identified by `reference`.
    HistoricalRecord,
}

text_enum!(MileageSource, "mileage_observations.source" {
    Manual => "manual",
    Inspection => "inspection",
    Electronic => "electronic",
    HistoricalRecord => "historical_record",
});

impl MileageSource {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Manual => "Lançamento manual",
            Self::Inspection => "Informado na inspeção",
            Self::Electronic => "Leitura eletrônica (OBD)",
            Self::HistoricalRecord => "Registro histórico",
        }
    }

    /// Whether the value was declared by a person (as opposed to read from
    /// the vehicle electronics).
    #[must_use]
    pub fn is_declared(self) -> bool {
        !matches!(self, Self::Electronic)
    }
}

/// What a value measures. Only [`MileageQuantity::Odometer`] is the total
/// distance of the vehicle; the other two are partial OBD counters (SAE J1979
/// PIDs 0x21 and 0x31) kept as auxiliary evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MileageQuantity {
    /// Total distance (displayed odometer or OBD PID 0xA6).
    Odometer,
    /// Distance travelled since the diagnostic codes were cleared (PID 0x31).
    DistanceSinceCodesCleared,
    /// Distance travelled with the MIL on (PID 0x21).
    DistanceWithMilOn,
}

text_enum!(MileageQuantity, "mileage_observations.quantity" {
    Odometer => "odometer",
    DistanceSinceCodesCleared => "distance_since_codes_cleared",
    DistanceWithMilOn => "distance_with_mil_on",
});

impl MileageQuantity {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Odometer => "Odômetro",
            Self::DistanceSinceCodesCleared => "Distância desde o apagamento dos códigos",
            Self::DistanceWithMilOn => "Distância com a luz de injeção acesa",
        }
    }

    /// The OBD-II service 01 PID that reports this quantity.
    #[must_use]
    pub fn obd_pid(self) -> u16 {
        match self {
            Self::Odometer => 0xA6,
            Self::DistanceSinceCodesCleared => 0x31,
            Self::DistanceWithMilOn => 0x21,
        }
    }

    /// Quantity reported by a service 01 PID, if it is one of the three.
    #[must_use]
    pub fn from_obd_pid(pid: u16) -> Option<Self> {
        match pid {
            0xA6 => Some(Self::Odometer),
            0x31 => Some(Self::DistanceSinceCodesCleared),
            0x21 => Some(Self::DistanceWithMilOn),
            _ => None,
        }
    }
}

/// Unit of a value as it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DistanceUnit {
    /// Kilometres.
    Km,
    /// Statute miles (converted with 1 mi = 1.609344 km).
    Mi,
}

text_enum!(DistanceUnit, "mileage_observations.unit" {
    Km => "km",
    Mi => "mi",
});

/// Kilometres per international statute mile.
pub const KM_PER_MILE: f64 = 1.609_344;

/// Largest accepted distance, in km (above any real vehicle; also the limit
/// of the column CHECK).
pub const MAX_KM: f64 = 9_999_999.0;

impl DistanceUnit {
    /// Converts `value` in this unit to kilometres.
    #[must_use]
    pub fn to_km(self, value: f64) -> f64 {
        match self {
            Self::Km => value,
            Self::Mi => value * KM_PER_MILE,
        }
    }

    /// `value` in this unit as whole kilometres, rounded to nearest; `None`
    /// if negative, not finite or above [`MAX_KM`].
    pub(crate) fn to_whole_km(self, value: f64) -> Option<u32> {
        let km = self.to_km(value);
        if !km.is_finite() || !(0.0..=MAX_KM).contains(&km) {
            return None;
        }
        // In range 0..=MAX_KM, so the cast cannot truncate.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked to be within 0..=MAX_KM just above"
        )]
        Some(km.round() as u32)
    }
}

/// How much a value can be trusted. A category with fixed criteria, **not**
/// a probability: the rules are listed in
/// [`MileageObservation::confidence`] and printed in the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MileageConfidence {
    /// No date, no verifiable evidence, or no document reference.
    Low,
    /// Dated value declared by a person with an identifiable context (an
    /// inspection, or a document reference).
    Medium,
    /// Dated electronic reading whose stored raw response decodes to the
    /// stored value.
    High,
}

text_enum!(MileageConfidence, "mileage_inconsistencies.confidence" {
    Low => "low",
    Medium => "medium",
    High => "high",
});

impl MileageConfidence {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Low => "Baixa",
            Self::Medium => "Média",
            Self::High => "Alta",
        }
    }
}

/// Decodes the data bytes of a service 01 answer (after `41 <pid>`) of PID
/// 0xA6, 0x31 or 0x21, given as hexadecimal. `None` for another PID, invalid
/// hexadecimal or too few bytes.
///
/// SAE J1979: 0xA6 = (A·2²⁴ + B·2¹⁶ + C·2⁸ + D) / 10 km;
/// 0x21 and 0x31 = A·256 + B km.
#[must_use]
pub fn decode_obd_distance(pid: u16, raw_hex: &str) -> Option<f64> {
    let bytes = parse_hex(raw_hex)?;
    match pid {
        0xA6 => {
            let b: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
            Some(f64::from(u32::from_be_bytes(b)) / 10.0)
        }
        0x21 | 0x31 => {
            let b: [u8; 2] = bytes.get(..2)?.try_into().ok()?;
            Some(f64::from(u16::from_be_bytes(b)))
        }
        _ => None,
    }
}

fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| (b as char).to_digit(16).and_then(|d| u8::try_from(d).ok()))
        .collect::<Option<_>>()?;
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    Some(
        digits
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[hi, lo]| hi * 16 + lo)
            .collect(),
    )
}

/// A mileage value to store. Values are never edited after being stored: a
/// correction is a new observation that explains itself in `notes`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewMileageObservation {
    /// Vehicle.
    pub vehicle_id: i64,
    /// Inspection where the value was obtained, if any.
    pub inspection_id: Option<i64>,
    /// Source.
    pub source: MileageSource,
    /// What the value measures.
    pub quantity: MileageQuantity,
    /// Value exactly as given, in `unit`.
    pub value: f64,
    /// Unit of `value`.
    pub unit: DistanceUnit,
    /// When the vehicle showed this value; `None` when the record is undated
    /// (it is then kept but left out of the chronology).
    pub observed_at: Option<TimestampMs>,
    /// Module that holds the value ("Painel", "ECU 7E8"...).
    pub module: String,
    /// ECU address for electronic readings ("7E8"), empty otherwise.
    pub ecu_address: String,
    /// OBD service of an electronic reading.
    pub service: Option<u8>,
    /// OBD PID of an electronic reading.
    pub pid: Option<u16>,
    /// VIN read or declared together with the value.
    pub vin: Option<String>,
    /// OBD protocol of an electronic reading.
    pub protocol: String,
    /// Who or what supplied the value (free text).
    pub origin: String,
    /// Raw response bytes in hexadecimal (electronic readings).
    pub raw_response: String,
    /// Document reference (invoice number, certificate, file name...).
    pub reference: String,
    /// Notes.
    pub notes: String,
}

/// A stored mileage value.
#[derive(Debug, Clone, PartialEq)]
pub struct MileageObservation {
    /// Row id.
    pub id: i64,
    /// Vehicle.
    pub vehicle_id: i64,
    /// Inspection (cleared if the inspection is deleted; `import_key` keeps
    /// the original reference).
    pub inspection_id: Option<i64>,
    /// Source.
    pub source: MileageSource,
    /// Quantity.
    pub quantity: MileageQuantity,
    /// Value as given.
    pub value: f64,
    /// Unit of `value`.
    pub unit: DistanceUnit,
    /// `value` in whole kilometres (rounded to nearest).
    pub km: u32,
    /// When the vehicle showed this value.
    pub observed_at: Option<TimestampMs>,
    /// When the value was stored.
    pub recorded_at: TimestampMs,
    /// Module.
    pub module: String,
    /// ECU address.
    pub ecu_address: String,
    /// OBD service.
    pub service: Option<u8>,
    /// OBD PID.
    pub pid: Option<u16>,
    /// VIN.
    pub vin: Option<String>,
    /// Protocol.
    pub protocol: String,
    /// Origin.
    pub origin: String,
    /// Raw response (hex).
    pub raw_response: String,
    /// Document reference.
    pub reference: String,
    /// Notes.
    pub notes: String,
    /// Identifies the stored evidence this value was imported from
    /// (`inspection:12:reported`, `reading:40`, `obd:<sha256>:7E8:A6`), so
    /// importing it again is detected; `None` for manual entries.
    pub import_key: Option<String>,
    /// SHA-256 of the value and its context at the time it was stored.
    pub evidence_sha256: String,
}

impl NewMileageObservation {
    /// The value in kilometres, rounded to the nearest whole km.
    ///
    /// # Errors
    /// [`DataError::InvalidMileage`] for a negative, non-finite or absurd value.
    pub fn km(&self) -> Result<u32> {
        self.unit
            .to_whole_km(self.value)
            .ok_or_else(|| DataError::InvalidMileage(format!("{}", self.value)))
    }

    /// The canonical text hashed into `evidence_sha256`.
    #[must_use]
    pub(crate) fn canonical(&self) -> String {
        canonical(&Canonical {
            vehicle_id: self.vehicle_id,
            source: self.source,
            quantity: self.quantity,
            value: self.value,
            unit: self.unit,
            observed_at: self.observed_at,
            module: &self.module,
            ecu_address: &self.ecu_address,
            service: self.service,
            pid: self.pid,
            vin: self.vin.as_deref(),
            protocol: &self.protocol,
            origin: &self.origin,
            raw_response: &self.raw_response,
            reference: &self.reference,
        })
    }
}

struct Canonical<'a> {
    vehicle_id: i64,
    source: MileageSource,
    quantity: MileageQuantity,
    value: f64,
    unit: DistanceUnit,
    observed_at: Option<TimestampMs>,
    module: &'a str,
    ecu_address: &'a str,
    service: Option<u8>,
    pid: Option<u16>,
    vin: Option<&'a str>,
    protocol: &'a str,
    origin: &'a str,
    raw_response: &'a str,
    reference: &'a str,
}

/// Version 1 of the hashed text: one `name=value` line per field, in a fixed
/// order (newlines inside values are escaped so fields cannot run together).
fn canonical(c: &Canonical<'_>) -> String {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('\n', "\\n");
    let opt = |v: Option<String>| v.unwrap_or_default();
    format!(
        "mdn-scan-mileage-v1\nvehicle_id={}\nsource={}\nquantity={}\nvalue={:?}\nunit={}\n\
         observed_at={}\nmodule={}\necu_address={}\nservice={}\npid={}\nvin={}\nprotocol={}\n\
         origin={}\nraw_response={}\nreference={}\n",
        c.vehicle_id,
        c.source.as_str(),
        c.quantity.as_str(),
        c.value,
        c.unit.as_str(),
        opt(c.observed_at.map(|t| t.to_string())),
        esc(c.module),
        esc(c.ecu_address),
        opt(c.service.map(|s| s.to_string())),
        opt(c.pid.map(|p| p.to_string())),
        esc(c.vin.unwrap_or("")),
        esc(c.protocol),
        esc(c.origin),
        esc(c.raw_response),
        esc(c.reference),
    )
}

/// Comparison channel of the "displayed odometer": every value declared by a
/// person (manual, inspection, historical record) is what the dashboard showed.
pub const PANEL_CHANNEL: &str = "painel";

impl MileageObservation {
    /// Whether the stored fields still match `evidence_sha256` and `km` is
    /// still `value` converted (false means the row was changed outside the
    /// application). `km` is not part of the hashed text, but it is what the
    /// rules compare.
    #[must_use]
    pub fn evidence_intact(&self) -> bool {
        let text = canonical(&Canonical {
            vehicle_id: self.vehicle_id,
            source: self.source,
            quantity: self.quantity,
            value: self.value,
            unit: self.unit,
            observed_at: self.observed_at,
            module: &self.module,
            ecu_address: &self.ecu_address,
            service: self.service,
            pid: self.pid,
            vin: self.vin.as_deref(),
            protocol: &self.protocol,
            origin: &self.origin,
            raw_response: &self.raw_response,
            reference: &self.reference,
        });
        sha256_hex(text.as_bytes()) == self.evidence_sha256
            && self.unit.to_whole_km(self.value) == Some(self.km)
    }

    /// Whether the stored raw response decodes to the stored value (only
    /// meaningful for electronic readings).
    #[must_use]
    pub fn raw_matches_value(&self) -> bool {
        let Some(pid) = self.pid else { return false };
        decode_obd_distance(pid, &self.raw_response)
            .is_some_and(|decoded| (decoded - self.value).abs() < 0.05)
    }

    /// Confidence category, by fixed criteria (methodology v1):
    ///
    /// * **High** — electronic reading, dated, whose raw response decodes to
    ///   the stored value.
    /// * **Medium** — dated value typed in an inspection; or a dated manual
    ///   or historical value with a document reference.
    /// * **Low** — everything else: undated values, electronic readings
    ///   without verifiable raw bytes, declared values without a reference.
    #[must_use]
    pub fn confidence(&self) -> MileageConfidence {
        if self.observed_at.is_none() {
            return MileageConfidence::Low;
        }
        match self.source {
            MileageSource::Electronic if self.raw_matches_value() => MileageConfidence::High,
            MileageSource::Electronic => MileageConfidence::Low,
            MileageSource::Inspection => MileageConfidence::Medium,
            MileageSource::Manual | MileageSource::HistoricalRecord => {
                if self.reference.trim().is_empty() {
                    MileageConfidence::Low
                } else {
                    MileageConfidence::Medium
                }
            }
        }
    }

    /// Comparison channel: values of the same channel must never decrease.
    /// Declared values belong to the displayed odometer ([`PANEL_CHANNEL`]);
    /// electronic readings to their ECU (`ecu:7E8`).
    #[must_use]
    pub fn channel(&self) -> String {
        if self.source == MileageSource::Electronic {
            format!("ecu:{}", self.ecu_address)
        } else {
            PANEL_CHANNEL.to_owned()
        }
    }

    /// Whole part of `value`, in the unit it was given (for display).
    #[must_use]
    pub fn km_as_given(&self) -> u32 {
        // Stored values are 0..=MAX_KM (validated before insertion).
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "value validated to 0..=MAX_KM before storage"
        )]
        let whole = self.value.clamp(0.0, MAX_KM).trunc() as u32;
        whole
    }

    /// Module label for display.
    #[must_use]
    pub fn module_label(&self) -> String {
        if !self.module.trim().is_empty() {
            self.module.trim().to_owned()
        } else if self.source == MileageSource::Electronic {
            format!("ECU {}", self.ecu_address)
        } else {
            "Painel".to_owned()
        }
    }
}

/// Every mileage value stored for a vehicle, chronological (undated values
/// last, in the order they were stored).
#[derive(Debug, Clone, PartialEq)]
pub struct MileageHistory {
    /// The vehicle.
    pub vehicle: Vehicle,
    /// Observations.
    pub observations: Vec<MileageObservation>,
}

/// Kind of finding of the analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InconsistencyKind {
    /// A value lower than an earlier one of the same channel.
    Rollback,
    /// Modules disagree in the same session.
    ModuleDivergence,
    /// A value lower than an earlier one of another channel.
    IncompatibleWithHistory,
    /// The same value recorded more than once.
    Duplicate,
    /// VIN of the observation differs from the vehicle's.
    VinMismatch,
    /// A partial counter (0x21/0x31) above the odometer of the same session.
    CounterAboveOdometer,
    /// Date in the future.
    FutureDate,
    /// Stored fields no longer match their fingerprint.
    EvidenceAltered,
}

text_enum!(InconsistencyKind, "mileage_inconsistencies.kind" {
    Rollback => "rollback",
    ModuleDivergence => "module_divergence",
    IncompatibleWithHistory => "incompatible_with_history",
    Duplicate => "duplicate",
    VinMismatch => "vin_mismatch",
    CounterAboveOdometer => "counter_above_odometer",
    FutureDate => "future_date",
    EvidenceAltered => "evidence_altered",
});

impl InconsistencyKind {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Rollback => "Redução em relação a leitura anterior",
            Self::ModuleDivergence => "Divergência entre módulos",
            Self::IncompatibleWithHistory => "Incompatível com o histórico",
            Self::Duplicate => "Registro duplicado",
            Self::VinMismatch => "VIN diferente do cadastrado",
            Self::CounterAboveOdometer => "Contador parcial maior que o odômetro",
            Self::FutureDate => "Data no futuro",
            Self::EvidenceAltered => "Registro alterado fora do aplicativo",
        }
    }
}

/// One finding, with what supports it and what could explain it.
#[derive(Debug, Clone, PartialEq)]
pub struct MileageInconsistency {
    /// Kind.
    pub kind: InconsistencyKind,
    /// Observations involved.
    pub observation_ids: Vec<i64>,
    /// Confidence of the weakest observation involved.
    pub confidence: MileageConfidence,
    /// What was found, in Portuguese (Brazil).
    pub justification: String,
    /// Legitimate explanations that the data does not rule out.
    pub possible_explanations: Vec<String>,
}

/// Overall result. A pattern found in the stored data, never a proof of
/// tampering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MileageClassification {
    /// Values only increase and the modules agree.
    Consistent,
    /// Findings that do not fit the other classes.
    Inconsistent,
    /// The displayed odometer or one module went back below a reliable
    /// earlier value.
    PossibleRollback,
    /// Fewer than two dated odometer values: nothing to compare.
    InsufficientData,
    /// The findings fit the replacement of a module (VIN of another vehicle,
    /// or a single module that went back while the others did not).
    ModuleReplacementSuspected,
}

text_enum!(MileageClassification, "mileage_analyses.classification" {
    Consistent => "CONSISTENT",
    Inconsistent => "INCONSISTENT",
    PossibleRollback => "POSSIBLE_ROLLBACK",
    InsufficientData => "INSUFFICIENT_DATA",
    ModuleReplacementSuspected => "MODULE_REPLACEMENT_SUSPECTED",
});

impl MileageClassification {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Consistent => "Consistente",
            Self::Inconsistent => "Inconsistente",
            Self::PossibleRollback => "Possível redução de quilometragem",
            Self::InsufficientData => "Dados insuficientes",
            Self::ModuleReplacementSuspected => "Suspeita de substituição de módulo",
        }
    }
}

/// Observation left out of the comparisons, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedObservation {
    /// Observation.
    pub observation_id: i64,
    /// Reason, in Portuguese (Brazil).
    pub reason: String,
}

/// Result of [`crate::mileage::analyze`].
#[derive(Debug, Clone, PartialEq)]
pub struct MileageAnalysis {
    /// Row id when stored, `None` for an analysis only displayed.
    pub id: Option<i64>,
    /// Vehicle.
    pub vehicle_id: i64,
    /// When the analysis ran.
    pub analyzed_at: TimestampMs,
    /// Version of the rules ([`crate::mileage::RULES_VERSION`]).
    pub rules_version: u32,
    /// Tolerance used in every comparison, km.
    pub tolerance_km: u32,
    /// Result.
    pub classification: MileageClassification,
    /// Why, in Portuguese (Brazil).
    pub justification: String,
    /// Most recent dated odometer value used, and its observation.
    pub latest_km: Option<u32>,
    /// Observation of `latest_km`.
    pub latest_observation_id: Option<i64>,
    /// Odometer observations compared.
    pub observations_used: Vec<i64>,
    /// Observations left out, with the reason.
    pub observations_excluded: Vec<ExcludedObservation>,
    /// Findings.
    pub inconsistencies: Vec<MileageInconsistency>,
    /// What the analysis cannot tell, in Portuguese (Brazil).
    pub limitations: Vec<String>,
}
