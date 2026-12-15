//! Plain data types of the persistence layer.
//!
//! All timestamps are UTC Unix epoch milliseconds ([`TimestampMs`]), stored as
//! SQLite `INTEGER`. Types only hold plain values (strings, integers, enums
//! with stable text keys) so they map directly to Godot dictionaries/JSON.
//!
//! # Evidence for future "Vehicle Integrity" analysis
//!
//! Inspections keep the raw evidence exactly as received from the vehicle:
//! the VIN read from each ECU (which may differ from the registered one), the
//! odometer value typed by the mechanic, each reading with its capture time,
//! ECU address and raw response bytes (`raw_hex`), and per-ECU identification
//! (calibration IDs, CVN). The mileage analysis ([`crate::mileage`]) is built
//! on this data: it copies odometer evidence into its own append-only history
//! and reports patterns with their possible explanations, never a verdict.
//! Inspections themselves only store and report what the modules returned.

/// UTC Unix epoch timestamp in milliseconds.
pub type TimestampMs = i64;

/// Implements `as_str`/`parse` for an enum stored as a stable text key.
macro_rules! text_enum {
    ($name:ident, $column:literal { $($variant:ident => $key:literal),+ $(,)? }) => {
        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Stable key stored in the database.
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $key),+
                }
            }

            /// Parses the stable key stored in the database.
            ///
            /// # Errors
            /// [`crate::DataError::CorruptValue`] for an unknown key.
            pub fn parse(key: &str) -> $crate::error::Result<Self> {
                match key {
                    $($key => Ok(Self::$variant),)+
                    other => Err($crate::error::DataError::CorruptValue {
                        column: $column,
                        value: other.to_owned(),
                    }),
                }
            }
        }
    };
}

/// Fuel type of a vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fuel {
    /// Gasolina.
    Gasoline,
    /// Etanol.
    Ethanol,
    /// Flex (gasolina/etanol).
    Flex,
    /// Diesel.
    Diesel,
    /// GNV (gás natural veicular).
    Cng,
    /// Elétrico.
    Electric,
    /// Híbrido.
    Hybrid,
    /// Outro.
    Other,
}

text_enum!(Fuel, "fuel" {
    Gasoline => "gasoline",
    Ethanol => "ethanol",
    Flex => "flex",
    Diesel => "diesel",
    Cng => "cng",
    Electric => "electric",
    Hybrid => "hybrid",
    Other => "other",
});

impl Fuel {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Gasoline => "Gasolina",
            Self::Ethanol => "Etanol",
            Self::Flex => "Flex",
            Self::Diesel => "Diesel",
            Self::Cng => "GNV",
            Self::Electric => "Elétrico",
            Self::Hybrid => "Híbrido",
            Self::Other => "Outro",
        }
    }
}

/// Status of a diagnostic session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InspectionStatus {
    /// Session open, data can still be added.
    InProgress,
    /// Session finished normally.
    Completed,
    /// Session interrupted (connection lost, cancelled by the user).
    Aborted,
}

text_enum!(InspectionStatus, "status" {
    InProgress => "in_progress",
    Completed => "completed",
    Aborted => "aborted",
});

impl InspectionStatus {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::InProgress => "Em andamento",
            Self::Completed => "Concluída",
            Self::Aborted => "Interrompida",
        }
    }
}

/// Kind of a diagnostic trouble code (OBD-II services 03, 07 and 0A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DtcKind {
    /// Confirmed/stored code (service 03).
    Stored,
    /// Pending code (service 07).
    Pending,
    /// Permanent code (service 0A).
    Permanent,
}

text_enum!(DtcKind, "kind" {
    Stored => "stored",
    Pending => "pending",
    Permanent => "permanent",
});

impl DtcKind {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Stored => "Armazenado",
            Self::Pending => "Pendente",
            Self::Permanent => "Permanente",
        }
    }
}

/// Whether a DTC is defined by SAE (generic) or by the manufacturer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DtcOrigin {
    /// SAE J2012 generic code.
    Generic,
    /// Manufacturer-specific code.
    Manufacturer,
}

text_enum!(DtcOrigin, "origin" {
    Generic => "generic",
    Manufacturer => "manufacturer",
});

impl DtcOrigin {
    /// Label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Generic => "Genérico (SAE)",
            Self::Manufacturer => "Específico do fabricante",
        }
    }

    /// Origin implied by the code itself (SAE J2012: second character 0/2 is
    /// generic, 1/3 manufacturer specific; P3xxx is split but treated here as
    /// manufacturer). Expects a normalized code.
    #[must_use]
    pub fn from_code(code: &str) -> Self {
        match code.as_bytes().get(1) {
            Some(b'0' | b'2') => Self::Generic,
            _ => Self::Manufacturer,
        }
    }
}

/// Workshop identification printed in report headers (single row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workshop {
    /// Workshop (trade) name.
    pub name: String,
    /// Full address.
    pub address: String,
    /// Phone.
    pub phone: String,
    /// Technician responsible for the inspections.
    pub technician_name: String,
    /// Local time offset from UTC in minutes, used to print dates
    /// (default -180, Brasília time; Brazil has no daylight saving time).
    pub utc_offset_minutes: i32,
}

impl Default for Workshop {
    fn default() -> Self {
        Self {
            name: String::new(),
            address: String::new(),
            phone: String::new(),
            technician_name: String::new(),
            utc_offset_minutes: -180,
        }
    }
}

/// Data typed by the user to create or update a vehicle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VehicleInput {
    /// Plate in any case, with or without hyphen (normalized on save).
    pub plate: String,
    /// VIN (chassi); `None` or blank when unknown.
    pub vin: Option<String>,
    /// Make (marca).
    pub make: String,
    /// Model.
    pub model: String,
    /// Model year (ano modelo).
    pub model_year: Option<u16>,
    /// Engine, free text (e.g. "1.0 TSI").
    pub engine: String,
    /// Fuel.
    pub fuel: Option<Fuel>,
    /// Color.
    pub color: String,
    /// Owner name.
    pub owner_name: String,
    /// Owner phone.
    pub owner_phone: String,
    /// Free notes.
    pub notes: String,
}

/// Registered vehicle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vehicle {
    /// Row id.
    pub id: i64,
    /// Normalized plate (uppercase, no hyphen).
    pub plate: String,
    /// Normalized VIN.
    pub vin: Option<String>,
    /// Make.
    pub make: String,
    /// Model.
    pub model: String,
    /// Model year.
    pub model_year: Option<u16>,
    /// Engine.
    pub engine: String,
    /// Fuel.
    pub fuel: Option<Fuel>,
    /// Color.
    pub color: String,
    /// Owner name.
    pub owner_name: String,
    /// Owner phone.
    pub owner_phone: String,
    /// Notes.
    pub notes: String,
    /// Creation time.
    pub created_at: TimestampMs,
    /// Last update time.
    pub updated_at: TimestampMs,
}

/// Data to start a diagnostic session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewInspection {
    /// Vehicle inspected.
    pub vehicle_id: i64,
    /// Odometer typed by the mechanic (km), if informed.
    pub odometer_km_reported: Option<u32>,
    /// Adapter description (e.g. "ELM327 Bluetooth").
    pub adapter_description: String,
    /// Adapter firmware version (e.g. "ELM327 v1.5").
    pub adapter_version: String,
    /// OBD protocol (may be filled later with [`InspectionUpdate`]).
    pub protocol: String,
    /// Notes.
    pub notes: String,
}

/// Fields of an in-progress inspection discovered during the session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InspectionUpdate {
    /// Odometer typed by the mechanic (km).
    pub odometer_km_reported: Option<u32>,
    /// OBD protocol detected.
    pub protocol: String,
    /// VIN as returned by the ECU (stored as received, trimmed; may be
    /// malformed or differ from the registered VIN).
    pub vin_read_from_ecu: Option<String>,
    /// Malfunction indicator lamp state, `None` when not read.
    pub mil_on: Option<bool>,
    /// Notes.
    pub notes: String,
}

/// A diagnostic session.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspection {
    /// Row id.
    pub id: i64,
    /// Vehicle inspected.
    pub vehicle_id: i64,
    /// Start time.
    pub started_at: TimestampMs,
    /// End time (completed or aborted).
    pub finished_at: Option<TimestampMs>,
    /// Odometer typed by the mechanic (km).
    pub odometer_km_reported: Option<u32>,
    /// Adapter description.
    pub adapter_description: String,
    /// Adapter version.
    pub adapter_version: String,
    /// Connection used (e.g. "COM3 @ 38400"), from the scan.
    pub transport: String,
    /// OBD protocol.
    pub protocol: String,
    /// VIN read from the ECU.
    pub vin_read_from_ecu: Option<String>,
    /// MIL state.
    pub mil_on: Option<bool>,
    /// Battery voltage measured by the adapter (V), from the scan.
    pub battery_voltage: Option<f64>,
    /// Number of DTCs the ECU reported in its status (service 01 PID 01),
    /// which may differ from the codes actually read.
    pub dtc_count_reported: Option<u32>,
    /// Status.
    pub status: InspectionStatus,
    /// Notes.
    pub notes: String,
}

/// Inspection with counters, for history lists.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectionSummary {
    /// The inspection.
    pub inspection: Inspection,
    /// Number of DTCs recorded.
    pub dtc_count: u32,
}

/// DTC to add to an inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDtc {
    /// Code, e.g. `P0133`.
    pub code: String,
    /// Kind.
    pub kind: DtcKind,
    /// ECU that reported it, e.g. `7E8`.
    pub ecu_address: String,
    /// Description in Portuguese, if known.
    pub description: Option<String>,
    /// Generic or manufacturer specific.
    pub origin: DtcOrigin,
}

/// Description used for manufacturer-specific DTCs without a description.
pub const MANUFACTURER_DTC_TEXT: &str =
    "Código específico do fabricante — consulte a documentação do fabricante";

/// Description used for generic DTCs without a description.
pub const NO_DESCRIPTION_TEXT: &str = "Descrição não disponível";

/// DTC recorded in an inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dtc {
    /// Row id.
    pub id: i64,
    /// Inspection.
    pub inspection_id: i64,
    /// Code.
    pub code: String,
    /// Kind.
    pub kind: DtcKind,
    /// ECU address.
    pub ecu_address: String,
    /// Description in Portuguese.
    pub description: Option<String>,
    /// Origin.
    pub origin: DtcOrigin,
}

impl Dtc {
    /// Description to show: the stored one, or a neutral pt-BR fallback
    /// ([`MANUFACTURER_DTC_TEXT`] / [`NO_DESCRIPTION_TEXT`]).
    #[must_use]
    pub fn description_text(&self) -> &str {
        match self.description.as_deref().map(str::trim) {
            Some(text) if !text.is_empty() => text,
            _ if self.origin == DtcOrigin::Manufacturer => MANUFACTURER_DTC_TEXT,
            _ => NO_DESCRIPTION_TEXT,
        }
    }
}

/// Reading (PID value) to add to an inspection.
#[derive(Debug, Clone, PartialEq)]
pub struct NewReading {
    /// Capture time.
    pub captured_at: TimestampMs,
    /// ECU address.
    pub ecu_address: String,
    /// OBD service (e.g. 0x01).
    pub service: u8,
    /// PID.
    pub pid: u16,
    /// Parameter name (pt-BR).
    pub name: String,
    /// Numeric value, if any.
    pub value: Option<f64>,
    /// Text value (status bits, enumerations), if any.
    pub text_value: Option<String>,
    /// Unit (e.g. "rpm", "°C").
    pub unit: String,
    /// Raw response bytes in hex, as evidence.
    pub raw_hex: String,
}

/// Reading recorded in an inspection.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// Row id.
    pub id: i64,
    /// Inspection.
    pub inspection_id: i64,
    /// Capture time.
    pub captured_at: TimestampMs,
    /// ECU address.
    pub ecu_address: String,
    /// Service.
    pub service: u8,
    /// PID.
    pub pid: u16,
    /// Name.
    pub name: String,
    /// Numeric value.
    pub value: Option<f64>,
    /// Text value.
    pub text_value: Option<String>,
    /// Unit.
    pub unit: String,
    /// Raw response bytes (hex).
    pub raw_hex: String,
}

/// ECU identification item to add to an inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEcuInfo {
    /// ECU address.
    pub ecu_address: String,
    /// Key: `vin`, `calibration_id`, `cvn`, `ecu_name`, ...
    pub key: String,
    /// Decoded value.
    pub value: String,
    /// Raw response bytes (hex).
    pub raw_hex: String,
}

/// ECU identification item recorded in an inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcuInfo {
    /// Row id.
    pub id: i64,
    /// Inspection.
    pub inspection_id: i64,
    /// ECU address.
    pub ecu_address: String,
    /// Key.
    pub key: String,
    /// Value.
    pub value: String,
    /// Raw response bytes (hex).
    pub raw_hex: String,
}

/// Result of comparing the registered VIN with the VIN read from the ECU.
/// A mismatch is reported neutrally ("divergência — verificar"): ECUs can be
/// replaced or reprogrammed legitimately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VinComparison {
    /// The ECU VIN was not read.
    NotRead,
    /// The vehicle has no registered VIN.
    NotRegistered,
    /// Both are equal.
    Match,
    /// They differ.
    Divergent,
}

impl VinComparison {
    /// Stable key: `not_read`, `not_registered`, `match`, `divergent`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotRead => "not_read",
            Self::NotRegistered => "not_registered",
            Self::Match => "match",
            Self::Divergent => "divergent",
        }
    }

    /// Neutral label in Portuguese (Brazil).
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::NotRead => "VIN não lido do módulo",
            Self::NotRegistered => "VIN não cadastrado para comparação",
            Self::Match => "Confere com o cadastro",
            Self::Divergent => "Divergência — verificar",
        }
    }
}

/// pt-BR label of an ECU identification key (unknown keys are returned as
/// they are).
#[must_use]
pub fn ecu_info_label(key: &str) -> &str {
    match key {
        "vin" => "VIN",
        "calibration_id" => "Identificação de calibração (CAL ID)",
        "cvn" => "Número de verificação de calibração (CVN)",
        "ecu_name" => "Nome do módulo",
        "supported_pids_01" => "PIDs suportados (serviço 01)",
        other => other,
    }
}

/// Result of a diagnostic scan to store in an inspection (see
/// [`crate::parse_scan_json`]). Empty/`None` session fields keep the value
/// already stored in the inspection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScanImport {
    /// Scan start.
    pub started_at: Option<TimestampMs>,
    /// Scan end; also the capture time of its readings.
    pub finished_at: Option<TimestampMs>,
    /// Connection (port/address).
    pub transport: String,
    /// Adapter identity (e.g. "ELM327 v1.5"), stored as `adapter_version`.
    pub adapter_identity: String,
    /// Adapter description.
    pub adapter_description: String,
    /// Battery voltage (V).
    pub battery_voltage: Option<f64>,
    /// OBD protocol.
    pub protocol: String,
    /// VIN read from the ECU.
    pub vin: Option<String>,
    /// MIL state.
    pub mil_on: Option<bool>,
    /// DTC count reported by the ECU status.
    pub dtc_count_reported: Option<u32>,
    /// DTCs.
    pub dtcs: Vec<NewDtc>,
    /// Readings.
    pub readings: Vec<NewReading>,
    /// ECU identification.
    pub ecu_info: Vec<NewEcuInfo>,
    /// Scan warnings.
    pub warnings: Vec<String>,
}

/// Rows stored by an import.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportSummary {
    /// DTCs inserted (duplicates skipped).
    pub dtcs: usize,
    /// Readings inserted.
    pub readings: usize,
    /// ECU identification items inserted.
    pub ecu_info: usize,
    /// Warnings stored.
    pub warnings: usize,
}

/// Everything recorded in an inspection, for detail screens and reports.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectionDetail {
    /// The inspection.
    pub inspection: Inspection,
    /// The vehicle (current registration data).
    pub vehicle: Vehicle,
    /// DTCs, by kind and code.
    pub dtcs: Vec<Dtc>,
    /// Readings, by capture time.
    pub readings: Vec<Reading>,
    /// ECU identification, by ECU address and key.
    pub ecu_info: Vec<EcuInfo>,
    /// Warnings produced while scanning (PIDs without answer, etc.).
    pub warnings: Vec<String>,
}

impl InspectionDetail {
    /// Compares the registered VIN with the VIN read from the ECU.
    #[must_use]
    pub fn vin_comparison(&self) -> VinComparison {
        let read = self
            .inspection
            .vin_read_from_ecu
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        match (self.vehicle.vin.as_deref(), read) {
            (_, None) => VinComparison::NotRead,
            (None, Some(_)) => VinComparison::NotRegistered,
            (Some(reg), Some(read)) if reg.eq_ignore_ascii_case(read) => VinComparison::Match,
            (Some(_), Some(_)) => VinComparison::Divergent,
        }
    }
}
