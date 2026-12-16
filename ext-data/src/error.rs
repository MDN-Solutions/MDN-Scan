//! Error type of the data layer.

use std::path::PathBuf;

/// Errors returned by the persistence and report APIs.
///
/// Validation variants carry the offending (user-typed) value so the UI can
/// point at the field; messages are in English (logs), the UI translates by
/// matching the variant.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DataError {
    /// SQLite reported an error.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// File system error (backup, report output).
    #[error("I/O error on {path}: {source}")]
    Io {
        /// File involved.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },

    /// The database file cannot be created or opened for writing.
    #[error("cannot open database {path}: {reason}")]
    CannotOpen {
        /// File involved.
        path: PathBuf,
        /// Reason, in Portuguese.
        reason: String,
    },

    /// The file is not a usable MDN Scan database (not SQLite, corrupted,
    /// broken references). It is left untouched.
    #[error("invalid database {path}: {reason}")]
    InvalidDatabase {
        /// File involved.
        path: PathBuf,
        /// Reason, in Portuguese.
        reason: String,
    },

    /// The database was written by a newer version of the application.
    #[error("database schema version {found} is newer than supported version {supported}")]
    SchemaTooNew {
        /// Version stored in the file.
        found: i64,
        /// Latest version known by this build.
        supported: i64,
    },

    /// Plate is not in the old (ABC1234) or Mercosul (ABC1D23) format.
    #[error("invalid Brazilian plate: {0:?}")]
    InvalidPlate(String),

    /// VIN is not 17 characters of A-Z/0-9 without I, O and Q.
    #[error("invalid VIN: {0:?}")]
    InvalidVin(String),

    /// DTC code is not in the SAE J2012 format (e.g. P0133).
    #[error("invalid DTC code: {0:?}")]
    InvalidDtcCode(String),

    /// Hexadecimal field (raw response, ECU address) has invalid characters
    /// or an odd number of digits.
    #[error("invalid hexadecimal value for {field}: {value:?}")]
    InvalidHex {
        /// Field name.
        field: &'static str,
        /// Value received.
        value: String,
    },

    /// Model year outside 1886..=2100.
    #[error("invalid model year: {0}")]
    InvalidModelYear(u16),

    /// UTC offset outside -12:00..=+14:00.
    #[error("invalid UTC offset (minutes): {0}")]
    InvalidUtcOffset(i32),

    /// Another vehicle already uses this plate.
    #[error("plate already registered: {0}")]
    DuplicatePlate(String),

    /// Another vehicle already uses this VIN.
    #[error("VIN already registered: {0}")]
    DuplicateVin(String),

    /// Record not found.
    #[error("{entity} {id} not found")]
    NotFound {
        /// Table/entity name.
        entity: &'static str,
        /// Id searched.
        id: i64,
    },

    /// Operation requires an inspection in progress.
    #[error("inspection {id} is not in progress (status: {status})")]
    InspectionNotInProgress {
        /// Inspection id.
        id: i64,
        /// Current status.
        status: &'static str,
    },

    /// A value read from the database is not valid (file edited externally
    /// or corrupted).
    #[error("invalid value stored in column {column}: {value:?}")]
    CorruptValue {
        /// Column name.
        column: &'static str,
        /// Value found.
        value: String,
    },

    /// JSON received from the diagnostic core or the UI is malformed.
    #[error("invalid JSON: {0}")]
    InvalidJson(String),

    /// Mileage value or evidence rejected before being stored (detail in
    /// Portuguese, shown to the user as is).
    #[error("invalid mileage data: {0}")]
    InvalidMileage(String),

    /// Calibration file rejected by its reader (detail in Portuguese).
    #[error("invalid calibration file: {0}")]
    InvalidFirmware(String),

    /// Calibration project operation refused (detail in Portuguese).
    #[error("invalid remap operation: {0}")]
    InvalidRemap(String),

    /// A stored file is missing or no longer has its recorded SHA-256
    /// (detail in Portuguese).
    #[error("integrity check failed: {0}")]
    Integrity(String),

    /// Backup or import refused (detail in Portuguese).
    #[error("backup error: {0}")]
    Backup(String),

    /// PDF generation failed (embedded font could not be parsed/subset).
    #[error("PDF report error: {0}")]
    Report(String),
}

impl DataError {
    /// Stable machine-readable code (used by the Godot binding).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Sqlite(_) => "database",
            Self::Io { .. } => "io",
            Self::CannotOpen { .. } => "cannot_open",
            Self::InvalidDatabase { .. } => "invalid_database",
            Self::SchemaTooNew { .. } => "schema_too_new",
            Self::InvalidPlate(_) => "invalid_plate",
            Self::InvalidVin(_) => "invalid_vin",
            Self::InvalidDtcCode(_) => "invalid_dtc_code",
            Self::InvalidHex { .. } => "invalid_hex",
            Self::InvalidModelYear(_) => "invalid_model_year",
            Self::InvalidUtcOffset(_) => "invalid_utc_offset",
            Self::DuplicatePlate(_) => "duplicate_plate",
            Self::DuplicateVin(_) => "duplicate_vin",
            Self::NotFound { .. } => "not_found",
            Self::InspectionNotInProgress { .. } => "inspection_not_in_progress",
            Self::CorruptValue { .. } => "corrupt_value",
            Self::InvalidJson(_) => "invalid_json",
            Self::InvalidMileage(_) => "invalid_mileage",
            Self::InvalidFirmware(_) => "invalid_firmware",
            Self::InvalidRemap(_) => "invalid_remap",
            Self::Integrity(_) => "integrity",
            Self::Backup(_) => "backup",
            Self::Report(_) => "report",
        }
    }

    /// Message in Portuguese (Brazil) for the user.
    #[must_use]
    pub fn message_pt(&self) -> String {
        match self {
            Self::Sqlite(e) => format!("Erro no banco de dados: {e}"),
            Self::Io { path, source } => {
                format!("Erro ao acessar o arquivo {}: {source}", path.display())
            }
            Self::CannotOpen { path, reason } => format!(
                "Não foi possível criar ou abrir o banco de dados em {}: {reason}. Verifique se \
                 a pasta existe e se o usuário atual pode gravar nela.",
                path.display()
            ),
            Self::InvalidDatabase { path, reason } => format!(
                "O arquivo {} não é um banco de dados válido do MDN Scan ({reason}). Ele não \
                 foi alterado.",
                path.display()
            ),
            Self::SchemaTooNew { .. } => "O banco de dados foi criado por uma versão mais nova \
                 do MDN Scan. Atualize o aplicativo."
                .to_owned(),
            Self::InvalidPlate(p) => {
                format!("Placa inválida: \"{p}\". Use o formato ABC1234 ou Mercosul ABC1D23.")
            }
            Self::InvalidVin(v) => format!(
                "Chassi (VIN) inválido: \"{v}\". Deve ter 17 letras e números, sem I, O e Q."
            ),
            Self::InvalidDtcCode(c) => format!("Código de falha inválido: \"{c}\"."),
            Self::InvalidHex { field, value } => {
                format!("Valor hexadecimal inválido em {field}: \"{value}\".")
            }
            Self::InvalidModelYear(y) => format!("Ano modelo inválido: {y}."),
            Self::InvalidUtcOffset(m) => format!("Fuso horário inválido: {m} minutos."),
            Self::DuplicatePlate(p) => format!("A placa {p} já está cadastrada."),
            Self::DuplicateVin(v) => format!("O chassi (VIN) {v} já está cadastrado."),
            Self::NotFound { entity, id } => {
                let what = match *entity {
                    "vehicle" => "Veículo",
                    "inspection" => "Inspeção",
                    "mileage_observation" => "Registro de quilometragem",
                    "mileage_analysis" => "Análise de quilometragem",
                    "remap_project" => "Projeto de calibração",
                    "remap_project_file" => "Arquivo do projeto",
                    other => other,
                };
                format!("{what} nº {id} não encontrado(a).")
            }
            Self::InspectionNotInProgress { id, .. } => {
                format!("A inspeção nº {id} já foi encerrada e não aceita novos dados.")
            }
            Self::CorruptValue { column, value } => {
                format!("Valor inválido gravado no banco ({column}): \"{value}\".")
            }
            Self::InvalidJson(e) => format!("Dados de diagnóstico inválidos: {e}"),
            Self::InvalidMileage(e) => format!("Dado de quilometragem inválido: {e}."),
            Self::InvalidFirmware(e) => format!("Arquivo de calibração inválido: {e}."),
            Self::InvalidRemap(e) => format!("Operação recusada: {e}."),
            Self::Integrity(e) => format!("Falha de integridade: {e}."),
            Self::Backup(e) => format!("Backup não realizado: {e}."),
            Self::Report(e) => format!("Erro ao gerar o relatório PDF: {e}"),
        }
    }
}

/// Result alias of the data layer.
pub type Result<T, E = DataError> = std::result::Result<T, E>;
