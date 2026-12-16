//! SQLite database: connection setup, versioned migrations and repository API.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::digest::sha256_hex;
use crate::error::{DataError, Result};
use crate::mileage::{
    DistanceUnit, ExcludedObservation, InconsistencyKind, MileageAnalysis, MileageClassification,
    MileageConfidence, MileageHistory, MileageImportSummary, MileageInconsistency,
    MileageObservation, MileageQuantity, MileageSource, NewMileageObservation, ObdMileageRead,
    analyze, decode_obd_distance,
};
use crate::model::{
    Dtc, DtcKind, DtcOrigin, EcuInfo, Fuel, ImportSummary, Inspection, InspectionDetail,
    InspectionStatus, InspectionSummary, InspectionUpdate, NewDtc, NewEcuInfo, NewInspection,
    NewReading, Reading, ScanImport, TimestampMs, Vehicle, VehicleInput, Workshop,
};
use crate::validate::{
    fold_search, normalize_dtc_code, normalize_ecu_address, normalize_hex, normalize_optional_vin,
    normalize_plate,
};

/// How long a statement waits for a lock held by another connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Forward-only migrations. Entry `i` upgrades the schema from version `i` to
/// `i + 1` (`PRAGMA user_version`). Never edit a released migration: append a
/// new one.
const MIGRATIONS: &[&str] = &[
    // 1: initial schema.
    r"
CREATE TABLE workshop (
    id                 INTEGER PRIMARY KEY CHECK (id = 1),
    name               TEXT NOT NULL DEFAULT '',
    address            TEXT NOT NULL DEFAULT '',
    phone              TEXT NOT NULL DEFAULT '',
    technician_name    TEXT NOT NULL DEFAULT '',
    utc_offset_minutes INTEGER NOT NULL DEFAULT -180
                       CHECK (utc_offset_minutes BETWEEN -720 AND 840)
) STRICT;

CREATE TABLE vehicles (
    id          INTEGER PRIMARY KEY,
    plate       TEXT NOT NULL UNIQUE CHECK (length(plate) = 7),
    vin         TEXT UNIQUE CHECK (vin IS NULL OR length(vin) = 17),
    make        TEXT NOT NULL DEFAULT '',
    model       TEXT NOT NULL DEFAULT '',
    model_year  INTEGER CHECK (model_year IS NULL OR model_year BETWEEN 1886 AND 2100),
    engine      TEXT NOT NULL DEFAULT '',
    fuel        TEXT CHECK (fuel IS NULL OR fuel IN
                ('gasoline','ethanol','flex','diesel','cng','electric','hybrid','other')),
    color       TEXT NOT NULL DEFAULT '',
    owner_name  TEXT NOT NULL DEFAULT '',
    owner_phone TEXT NOT NULL DEFAULT '',
    notes       TEXT NOT NULL DEFAULT '',
    -- Lowercase, accent-free copy of plate/VIN/owner/make/model for search.
    search_text TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;

CREATE TABLE inspections (
    id                   INTEGER PRIMARY KEY,
    vehicle_id           INTEGER NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    started_at           INTEGER NOT NULL,
    finished_at          INTEGER,
    odometer_km_reported INTEGER CHECK (odometer_km_reported IS NULL OR odometer_km_reported >= 0),
    adapter_description  TEXT NOT NULL DEFAULT '',
    adapter_version      TEXT NOT NULL DEFAULT '',
    protocol             TEXT NOT NULL DEFAULT '',
    vin_read_from_ecu    TEXT,
    mil_on               INTEGER CHECK (mil_on IS NULL OR mil_on IN (0, 1)),
    status               TEXT NOT NULL DEFAULT 'in_progress'
                         CHECK (status IN ('in_progress','completed','aborted')),
    notes                TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX inspections_by_vehicle ON inspections(vehicle_id, started_at);

CREATE TABLE inspection_dtcs (
    id            INTEGER PRIMARY KEY,
    inspection_id INTEGER NOT NULL REFERENCES inspections(id) ON DELETE CASCADE,
    code          TEXT NOT NULL CHECK (length(code) = 5),
    kind          TEXT NOT NULL CHECK (kind IN ('stored','pending','permanent')),
    ecu_address   TEXT NOT NULL,
    description   TEXT,
    origin        TEXT NOT NULL CHECK (origin IN ('generic','manufacturer')),
    UNIQUE (inspection_id, code, kind, ecu_address)
) STRICT;
CREATE INDEX inspection_dtcs_by_code ON inspection_dtcs(code);

CREATE TABLE inspection_readings (
    id            INTEGER PRIMARY KEY,
    inspection_id INTEGER NOT NULL REFERENCES inspections(id) ON DELETE CASCADE,
    captured_at   INTEGER NOT NULL,
    ecu_address   TEXT NOT NULL,
    service       INTEGER NOT NULL CHECK (service BETWEEN 0 AND 255),
    pid           INTEGER NOT NULL CHECK (pid BETWEEN 0 AND 65535),
    name          TEXT NOT NULL,
    value         REAL,
    text_value    TEXT,
    unit          TEXT NOT NULL DEFAULT '',
    raw_hex       TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX inspection_readings_by_inspection
    ON inspection_readings(inspection_id, captured_at);

CREATE TABLE ecu_info (
    id            INTEGER PRIMARY KEY,
    inspection_id INTEGER NOT NULL REFERENCES inspections(id) ON DELETE CASCADE,
    ecu_address   TEXT NOT NULL,
    key           TEXT NOT NULL,
    value         TEXT NOT NULL DEFAULT '',
    raw_hex       TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX ecu_info_by_inspection ON ecu_info(inspection_id, ecu_address, key);
",
    // 2: scan import (connection, battery voltage, reported DTC count,
    // warnings).
    r"
ALTER TABLE inspections ADD COLUMN transport TEXT NOT NULL DEFAULT '';
ALTER TABLE inspections ADD COLUMN battery_voltage REAL;
ALTER TABLE inspections ADD COLUMN dtc_count_reported INTEGER
    CHECK (dtc_count_reported IS NULL OR dtc_count_reported >= 0);

CREATE TABLE inspection_warnings (
    id            INTEGER PRIMARY KEY,
    inspection_id INTEGER NOT NULL REFERENCES inspections(id) ON DELETE CASCADE,
    message       TEXT NOT NULL
) STRICT;
CREATE INDEX inspection_warnings_by_inspection ON inspection_warnings(inspection_id);
",
    // 3: mileage integrity (append-only evidence and stored analyses). Only
    // adds tables, so existing data is untouched.
    r"
CREATE TABLE mileage_observations (
    id              INTEGER PRIMARY KEY,
    vehicle_id      INTEGER NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    inspection_id   INTEGER REFERENCES inspections(id) ON DELETE SET NULL,
    source          TEXT NOT NULL
                    CHECK (source IN ('manual','inspection','electronic','historical_record')),
    quantity        TEXT NOT NULL CHECK (quantity IN
                    ('odometer','distance_since_codes_cleared','distance_with_mil_on')),
    value           REAL NOT NULL CHECK (value >= 0),
    unit            TEXT NOT NULL CHECK (unit IN ('km','mi')),
    km              INTEGER NOT NULL CHECK (km BETWEEN 0 AND 9999999),
    observed_at     INTEGER,
    recorded_at     INTEGER NOT NULL,
    module          TEXT NOT NULL DEFAULT '',
    ecu_address     TEXT NOT NULL DEFAULT '',
    service         INTEGER CHECK (service BETWEEN 0 AND 255),
    pid             INTEGER CHECK (pid BETWEEN 0 AND 65535),
    vin             TEXT,
    protocol        TEXT NOT NULL DEFAULT '',
    origin          TEXT NOT NULL DEFAULT '',
    raw_response    TEXT NOT NULL DEFAULT '',
    reference       TEXT NOT NULL DEFAULT '',
    notes           TEXT NOT NULL DEFAULT '',
    import_key      TEXT,
    evidence_sha256 TEXT NOT NULL CHECK (length(evidence_sha256) = 64),
    UNIQUE (vehicle_id, import_key)
) STRICT;
CREATE INDEX mileage_observations_by_vehicle
    ON mileage_observations(vehicle_id, observed_at);
CREATE INDEX mileage_observations_by_inspection ON mileage_observations(inspection_id);

-- Evidence is never rewritten. The only change allowed is the foreign key
-- action that clears inspection_id when an inspection is deleted (the
-- import_key keeps the original reference).
CREATE TRIGGER mileage_observations_are_immutable
BEFORE UPDATE OF vehicle_id, source, quantity, value, unit, km, observed_at, recorded_at,
    module, ecu_address, service, pid, vin, protocol, origin, raw_response, reference,
    notes, import_key, evidence_sha256 ON mileage_observations
BEGIN
    SELECT RAISE(ABORT, 'mileage observations are append-only');
END;
CREATE TRIGGER mileage_observations_keep_inspection
BEFORE UPDATE OF inspection_id ON mileage_observations
WHEN NEW.inspection_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'mileage observations are append-only');
END;

CREATE TABLE mileage_analyses (
    id                    INTEGER PRIMARY KEY,
    vehicle_id            INTEGER NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    analyzed_at           INTEGER NOT NULL,
    rules_version         INTEGER NOT NULL CHECK (rules_version >= 1),
    tolerance_km          INTEGER NOT NULL CHECK (tolerance_km >= 0),
    classification        TEXT NOT NULL CHECK (classification IN ('CONSISTENT',
                          'INCONSISTENT','POSSIBLE_ROLLBACK','INSUFFICIENT_DATA',
                          'MODULE_REPLACEMENT_SUSPECTED')),
    justification         TEXT NOT NULL,
    latest_km             INTEGER,
    latest_observation_id INTEGER,
    observations_used     TEXT NOT NULL,
    observations_excluded TEXT NOT NULL,
    limitations           TEXT NOT NULL
) STRICT;
CREATE INDEX mileage_analyses_by_vehicle ON mileage_analyses(vehicle_id, analyzed_at);

CREATE TABLE mileage_inconsistencies (
    id                    INTEGER PRIMARY KEY,
    analysis_id           INTEGER NOT NULL REFERENCES mileage_analyses(id) ON DELETE CASCADE,
    kind                  TEXT NOT NULL CHECK (kind IN ('rollback','module_divergence',
                          'incompatible_with_history','duplicate','vin_mismatch',
                          'counter_above_odometer','future_date','evidence_altered')),
    confidence            TEXT NOT NULL CHECK (confidence IN ('low','medium','high')),
    observation_ids       TEXT NOT NULL,
    justification         TEXT NOT NULL,
    possible_explanations TEXT NOT NULL
) STRICT;
CREATE INDEX mileage_inconsistencies_by_analysis ON mileage_inconsistencies(analysis_id);

CREATE TRIGGER mileage_analyses_are_immutable
BEFORE UPDATE ON mileage_analyses
BEGIN
    SELECT RAISE(ABORT, 'stored mileage analyses are append-only');
END;
CREATE TRIGGER mileage_inconsistencies_are_immutable
BEFORE UPDATE ON mileage_inconsistencies
BEGIN
    SELECT RAISE(ABORT, 'stored mileage analyses are append-only');
END;
",
    // 4: ECU calibration files (remap). Projects, the files they use, the
    // comparisons made and their history are append-only; the file bytes
    // live in the content-addressed store (crate::remap::store), referenced
    // by SHA-256. Only adds tables.
    r"
CREATE TABLE remap_projects (
    id                  INTEGER PRIMARY KEY,
    name                TEXT NOT NULL CHECK (length(trim(name)) > 0),
    vehicle_id          INTEGER REFERENCES vehicles(id) ON DELETE CASCADE,
    plate               TEXT NOT NULL DEFAULT '',
    vin                 TEXT,
    vehicle_description TEXT NOT NULL DEFAULT '',
    engine              TEXT NOT NULL DEFAULT '',
    ecu_manufacturer    TEXT NOT NULL DEFAULT '',
    ecu_model           TEXT NOT NULL DEFAULT '',
    ecu_hardware        TEXT NOT NULL DEFAULT '',
    ecu_software        TEXT NOT NULL DEFAULT '',
    responsible         TEXT NOT NULL DEFAULT '',
    notes               TEXT NOT NULL DEFAULT '',
    created_at          INTEGER NOT NULL
) STRICT;
CREATE INDEX remap_projects_by_vehicle ON remap_projects(vehicle_id);

CREATE TABLE remap_files (
    id                INTEGER PRIMARY KEY,
    sha256            TEXT NOT NULL CHECK (length(sha256) = 64),
    crc32             INTEGER NOT NULL CHECK (crc32 BETWEEN 0 AND 4294967295),
    size              INTEGER NOT NULL CHECK (size > 0),
    format            TEXT NOT NULL CHECK (format IN ('bin','intel_hex','srec')),
    base_address      INTEGER NOT NULL DEFAULT 0 CHECK (base_address BETWEEN 0 AND 4294967295),
    data_bytes        INTEGER NOT NULL CHECK (data_bytes > 0),
    segments          TEXT NOT NULL,
    first_imported_at INTEGER NOT NULL,
    UNIQUE (sha256, format, base_address)
) STRICT;

CREATE TABLE remap_project_files (
    id            INTEGER PRIMARY KEY,
    project_id    INTEGER NOT NULL REFERENCES remap_projects(id) ON DELETE CASCADE,
    file_id       INTEGER NOT NULL REFERENCES remap_files(id) ON DELETE RESTRICT,
    role          TEXT NOT NULL CHECK (role IN ('ori','mod')),
    original_name TEXT NOT NULL DEFAULT '',
    label         TEXT NOT NULL DEFAULT '',
    responsible   TEXT NOT NULL DEFAULT '',
    notes         TEXT NOT NULL DEFAULT '',
    added_at      INTEGER NOT NULL,
    UNIQUE (project_id, file_id)
) STRICT;
-- One original per project.
CREATE UNIQUE INDEX remap_project_one_original
    ON remap_project_files(project_id) WHERE role = 'ori';

CREATE TABLE remap_comparisons (
    id                     INTEGER PRIMARY KEY,
    project_id             INTEGER NOT NULL REFERENCES remap_projects(id) ON DELETE CASCADE,
    original_id            INTEGER NOT NULL REFERENCES remap_project_files(id) ON DELETE CASCADE,
    modified_id            INTEGER NOT NULL REFERENCES remap_project_files(id) ON DELETE CASCADE,
    compared_at            INTEGER NOT NULL,
    changed_bytes          INTEGER NOT NULL CHECK (changed_bytes >= 0),
    only_in_original_bytes INTEGER NOT NULL CHECK (only_in_original_bytes >= 0),
    only_in_modified_bytes INTEGER NOT NULL CHECK (only_in_modified_bytes >= 0),
    region_count           INTEGER NOT NULL CHECK (region_count >= 0),
    regions                TEXT NOT NULL
) STRICT;
CREATE INDEX remap_comparisons_by_project ON remap_comparisons(project_id, compared_at);

CREATE TABLE remap_events (
    id          INTEGER PRIMARY KEY,
    project_id  INTEGER NOT NULL REFERENCES remap_projects(id) ON DELETE CASCADE,
    at          INTEGER NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN
                ('project_created','file_added','comparison_saved','note')),
    responsible TEXT NOT NULL DEFAULT '',
    detail      TEXT NOT NULL
) STRICT;
CREATE INDEX remap_events_by_project ON remap_events(project_id, at);

CREATE TRIGGER remap_projects_are_immutable BEFORE UPDATE ON remap_projects
BEGIN SELECT RAISE(ABORT, 'remap projects are append-only'); END;
CREATE TRIGGER remap_files_are_immutable BEFORE UPDATE ON remap_files
BEGIN SELECT RAISE(ABORT, 'remap files are append-only'); END;
CREATE TRIGGER remap_project_files_are_immutable BEFORE UPDATE ON remap_project_files
BEGIN SELECT RAISE(ABORT, 'remap project files are append-only'); END;
CREATE TRIGGER remap_comparisons_are_immutable BEFORE UPDATE ON remap_comparisons
BEGIN SELECT RAISE(ABORT, 'remap comparisons are append-only'); END;
CREATE TRIGGER remap_events_are_immutable BEFORE UPDATE ON remap_events
BEGIN SELECT RAISE(ABORT, 'remap history is append-only'); END;
-- A stored file may be shared by several projects: it is never deleted.
CREATE TRIGGER remap_files_are_kept BEFORE DELETE ON remap_files
BEGIN SELECT RAISE(ABORT, 'remap files are never deleted'); END;
",
    // Backup date and reminder interval in days (0: no reminder), and whether
    // records erased by older versions may still be in free pages.
    r"
CREATE TABLE backup_state (
    id             INTEGER PRIMARY KEY CHECK (id = 1),
    last_backup_at INTEGER,
    reminder_days  INTEGER NOT NULL DEFAULT 7 CHECK (reminder_days BETWEEN 0 AND 365),
    cleanup_pending INTEGER NOT NULL DEFAULT 1 CHECK (cleanup_pending IN (0, 1))
) STRICT;
INSERT INTO backup_state (id) VALUES (1);
",
];

/// Latest schema version known by this build.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// What [`Database::initialize`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatabaseInit {
    /// The file did not exist and was created.
    pub created: bool,
    /// Schema version found (0 for a new file).
    pub previous_version: i64,
    /// Schema version now (always [`SCHEMA_VERSION`]).
    pub version: i64,
}

/// `PRAGMA quick_check` messages; empty when the file is sound.
pub(crate) fn quick_check(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("PRAGMA quick_check")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|line| line != "ok")
        .collect())
}

pub(crate) fn invalid_database(path: &Path, reason: &str) -> DataError {
    DataError::InvalidDatabase {
        path: path.to_owned(),
        reason: reason.to_owned(),
    }
}

/// SQLite errors of opening a file, in terms the person can act on.
pub(crate) fn open_error(path: &Path, e: rusqlite::Error) -> DataError {
    use rusqlite::ErrorCode;
    match e.sqlite_error_code() {
        Some(ErrorCode::NotADatabase) => invalid_database(path, "não é um banco de dados SQLite"),
        Some(ErrorCode::DatabaseCorrupt) => invalid_database(path, "o arquivo está corrompido"),
        Some(ErrorCode::CannotOpen | ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => {
            DataError::CannotOpen {
                path: path.to_owned(),
                reason: "sem permissão de escrita no arquivo ou na pasta".to_owned(),
            }
        }
        _ => DataError::Sqlite(e),
    }
}

/// Current UTC time in Unix milliseconds.
#[must_use]
pub fn now_ms() -> TimestampMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The local database. One instance per thread (`rusqlite::Connection` is
/// `Send` but not `Sync`); every method is synchronous.
#[derive(Debug)]
pub struct Database {
    pub(crate) conn: Connection,
}

const VEHICLE_COLUMNS: &str = "id, plate, vin, make, model, model_year, engine, fuel, color, \
     owner_name, owner_phone, notes, created_at, updated_at";

const READING_COLUMNS: &str = "id, inspection_id, captured_at, ecu_address, service, pid, name, \
     value, text_value, unit, raw_hex";

const INSPECTION_COLUMNS: &str = "id, vehicle_id, started_at, finished_at, odometer_km_reported, \
     adapter_description, adapter_version, protocol, vin_read_from_ecu, mil_on, status, notes, \
     transport, battery_voltage, dtc_count_reported";

impl Database {
    /// Opens (creating if needed) the database file and migrates it to the
    /// latest schema. Enables foreign keys, WAL journal and a busy timeout.
    ///
    /// # Errors
    /// SQLite errors, or [`DataError::SchemaTooNew`] when the file was written
    /// by a newer version of the application.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::setup(Connection::open(path)?)
    }

    /// Creates the database at `path` if it does not exist yet (and its
    /// folder), or opens the existing one, and brings it to the current
    /// schema. Safe to run any number of times: an existing file is never
    /// truncated or replaced, and migrations only add tables.
    ///
    /// Before anything is written to an existing file it is checked: it
    /// must be an SQLite database (`file is not a database` otherwise), not
    /// newer than this build ([`DataError::SchemaTooNew`]) and pass
    /// `PRAGMA quick_check`. After the migrations, `PRAGMA foreign_key_check`
    /// must find no broken reference.
    ///
    /// # Errors
    /// [`DataError::CannotOpen`] (folder missing or not writable, path is a
    /// folder), [`DataError::InvalidDatabase`] (not a database, corrupted,
    /// broken references), [`DataError::SchemaTooNew`], [`DataError::Io`].
    pub fn initialize(path: impl AsRef<Path>) -> Result<(Self, DatabaseInit)> {
        let path = path.as_ref();
        let cannot_open = |reason: String| DataError::CannotOpen {
            path: path.to_owned(),
            reason,
        };
        if path.is_dir() {
            return Err(cannot_open(
                "o caminho é uma pasta, não um arquivo".to_owned(),
            ));
        }
        let existed = path.exists();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                cannot_open(format!(
                    "a pasta {} não pôde ser criada: {e}",
                    parent.display()
                ))
            })?;
        }
        let conn = Connection::open(path).map_err(|e| open_error(path, e))?;
        let previous_version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| open_error(path, e))?;
        if previous_version > SCHEMA_VERSION {
            return Err(DataError::SchemaTooNew {
                found: previous_version,
                supported: SCHEMA_VERSION,
            });
        }
        let problems = quick_check(&conn).map_err(|e| open_error(path, e))?;
        if !problems.is_empty() {
            return Err(invalid_database(path, &problems.join("; ")));
        }
        let db = Self::setup(conn).map_err(|e| match e {
            DataError::Sqlite(e) => open_error(path, e),
            other => other,
        })?;
        let broken = db.foreign_key_problems()?;
        if !broken.is_empty() {
            return Err(invalid_database(
                path,
                &format!("referências quebradas: {}", broken.join("; ")),
            ));
        }
        let version = db.schema_version()?;
        Ok((
            db,
            DatabaseInit {
                created: !existed,
                previous_version,
                version,
            },
        ))
    }

    /// Rows whose foreign key points to nothing (`PRAGMA foreign_key_check`),
    /// as `table rowid -> parent`.
    ///
    /// # Errors
    /// SQLite errors.
    pub fn foreign_key_problems(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("PRAGMA foreign_key_check")?;
        let rows = stmt.query_map([], |row| {
            let table: String = row.get(0)?;
            let rowid: Option<i64> = row.get(1)?;
            let parent: String = row.get(2)?;
            Ok(format!("{table} {} -> {parent}", rowid.unwrap_or_default()))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Opens a private in-memory database (tests, previews).
    ///
    /// # Errors
    /// SQLite errors.
    pub fn open_in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(conn: Connection) -> Result<Self> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // In-memory databases answer "memory"; files switch to WAL.
        let _mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // Erased records (a deleted vehicle and its owner) are overwritten
        // with zeros instead of staying in free pages.
        let _on: i64 = conn.pragma_update_and_check(None, "secure_delete", true, |r| r.get(0))?;
        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    /// Schema version of the open database (`PRAGMA user_version`).
    ///
    /// # Errors
    /// SQLite errors.
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    fn migrate(&mut self) -> Result<()> {
        let current = self.schema_version()?;
        if current > SCHEMA_VERSION {
            return Err(DataError::SchemaTooNew {
                found: current,
                supported: SCHEMA_VERSION,
            });
        }
        for (index, sql) in MIGRATIONS.iter().enumerate() {
            let target = i64::try_from(index).unwrap_or(i64::MAX).saturating_add(1);
            if target <= current {
                continue;
            }
            // Each migration and its version bump commit atomically.
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", target)?;
            tx.commit()?;
        }
        let pending: bool =
            self.conn
                .query_row("SELECT cleanup_pending FROM backup_state", [], |r| r.get(0))?;
        if pending {
            // The data is sound: a failure here (disk full, file in use) must
            // not keep the person from opening the database. The flag stays
            // set, so the next opening tries again.
            let _ = self.purge_erased_records();
        }
        Ok(())
    }

    /// Rewrites the file without the free pages left by older versions, which
    /// did not zero erased records, and clears the flag once nothing is left.
    fn purge_erased_records(&self) -> Result<()> {
        self.conn.execute_batch("VACUUM")?;
        if self.discard_old_pages()? {
            self.conn
                .execute("UPDATE backup_state SET cleanup_pending = 0", [])?;
        }
        Ok(())
    }

    /// Empties the WAL file, which may still hold pages from before a
    /// deletion. Returns false while another connection is reading: the old
    /// pages then stay until a later checkpoint or the last connection closes.
    fn discard_old_pages(&self) -> Result<bool> {
        let busy: bool = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        Ok(!busy)
    }

    /// Copies the whole database to `path` with the SQLite online backup API
    /// (consistent snapshot, safe while the database is in use). An existing
    /// file at `path` is overwritten.
    ///
    /// # Errors
    /// SQLite errors (e.g. destination directory missing or read-only).
    pub fn backup_to(&self, path: impl AsRef<Path>) -> Result<()> {
        self.conn
            .backup(
                rusqlite::MAIN_DB,
                path.as_ref(),
                None::<fn(rusqlite::backup::Progress)>,
            )
            .map_err(DataError::from)
    }

    // ------------------------------------------------------------ workshop --

    /// Workshop settings (defaults when never saved).
    ///
    /// # Errors
    /// SQLite errors.
    pub fn workshop(&self) -> Result<Workshop> {
        let row = self
            .conn
            .query_row(
                "SELECT name, address, phone, technician_name, utc_offset_minutes
                 FROM workshop WHERE id = 1",
                [],
                |r| {
                    Ok(Workshop {
                        name: r.get(0)?,
                        address: r.get(1)?,
                        phone: r.get(2)?,
                        technician_name: r.get(3)?,
                        utc_offset_minutes: r.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    /// Saves the workshop settings.
    ///
    /// # Errors
    /// [`DataError::InvalidUtcOffset`] or SQLite errors.
    pub fn save_workshop(&self, workshop: &Workshop) -> Result<()> {
        if !(-720..=840).contains(&workshop.utc_offset_minutes) {
            return Err(DataError::InvalidUtcOffset(workshop.utc_offset_minutes));
        }
        self.conn.execute(
            "INSERT INTO workshop (id, name, address, phone, technician_name, utc_offset_minutes)
             VALUES (1, ?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, address = excluded.address,
                 phone = excluded.phone, technician_name = excluded.technician_name,
                 utc_offset_minutes = excluded.utc_offset_minutes",
            params![
                workshop.name.trim(),
                workshop.address.trim(),
                workshop.phone.trim(),
                workshop.technician_name.trim(),
                workshop.utc_offset_minutes,
            ],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ vehicles --

    /// Registers a vehicle.
    ///
    /// # Errors
    /// Validation errors, [`DataError::DuplicatePlate`],
    /// [`DataError::DuplicateVin`] or SQLite errors.
    pub fn create_vehicle(&mut self, input: &VehicleInput) -> Result<Vehicle> {
        let v = NormalizedVehicle::new(input)?;
        let now = now_ms();
        let tx = self.conn.transaction()?;
        check_unique(&tx, &v, None)?;
        tx.execute(
            "INSERT INTO vehicles (plate, vin, make, model, model_year, engine, fuel, color,
                 owner_name, owner_phone, notes, search_text, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
            params![
                v.plate,
                v.vin,
                v.make,
                v.model,
                v.model_year,
                v.engine,
                v.fuel.map(Fuel::as_str),
                v.color,
                v.owner_name,
                v.owner_phone,
                v.notes,
                v.search_text,
                now,
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        self.vehicle(id)
    }

    /// Replaces the data of a vehicle.
    ///
    /// # Errors
    /// [`DataError::NotFound`], validation and uniqueness errors, SQLite errors.
    pub fn update_vehicle(&mut self, id: i64, input: &VehicleInput) -> Result<Vehicle> {
        let v = NormalizedVehicle::new(input)?;
        let tx = self.conn.transaction()?;
        check_unique(&tx, &v, Some(id))?;
        let changed = tx.execute(
            "UPDATE vehicles SET plate = ?2, vin = ?3, make = ?4, model = ?5, model_year = ?6,
                 engine = ?7, fuel = ?8, color = ?9, owner_name = ?10, owner_phone = ?11,
                 notes = ?12, search_text = ?13, updated_at = ?14
             WHERE id = ?1",
            params![
                id,
                v.plate,
                v.vin,
                v.make,
                v.model,
                v.model_year,
                v.engine,
                v.fuel.map(Fuel::as_str),
                v.color,
                v.owner_name,
                v.owner_phone,
                v.notes,
                v.search_text,
                now_ms(),
            ],
        )?;
        if changed == 0 {
            return Err(DataError::NotFound {
                entity: "vehicle",
                id,
            });
        }
        tx.commit()?;
        self.vehicle(id)
    }

    /// Vehicle by id.
    ///
    /// # Errors
    /// [`DataError::NotFound`] or SQLite errors.
    pub fn vehicle(&self, id: i64) -> Result<Vehicle> {
        self.conn
            .query_row(
                &format!("SELECT {VEHICLE_COLUMNS} FROM vehicles WHERE id = ?1"),
                [id],
                vehicle_from_row,
            )
            .optional()?
            .ok_or(DataError::NotFound {
                entity: "vehicle",
                id,
            })?
    }

    /// Vehicle by plate (any accepted spelling), `None` when not registered.
    ///
    /// # Errors
    /// [`DataError::InvalidPlate`] or SQLite errors.
    pub fn vehicle_by_plate(&self, plate: &str) -> Result<Option<Vehicle>> {
        let plate = normalize_plate(plate)?;
        self.conn
            .query_row(
                &format!("SELECT {VEHICLE_COLUMNS} FROM vehicles WHERE plate = ?1"),
                [plate],
                vehicle_from_row,
            )
            .optional()?
            .transpose()
    }

    /// Searches vehicles by plate, VIN, owner, make or model: case- and
    /// accent-insensitive partial match. An empty query lists all vehicles.
    /// Most recently updated first, at most `limit` rows.
    ///
    /// # Errors
    /// SQLite errors.
    pub fn search_vehicles(&self, query: &str, limit: u32) -> Result<Vec<Vehicle>> {
        let folded = fold_search(query.trim());
        // Plates are stored without hyphen: also try the query without
        // separators so "abc-1234" finds ABC1234.
        let compact: String = folded
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {VEHICLE_COLUMNS} FROM vehicles
             WHERE search_text LIKE ?1 ESCAPE '\\' OR search_text LIKE ?2 ESCAPE '\\'
             ORDER BY updated_at DESC, id DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(
            params![like_pattern(&folded), like_pattern(&compact), limit],
            vehicle_from_row,
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row??);
        }
        Ok(out)
    }

    /// Deletes a vehicle **and its whole history** (cascade: inspections,
    /// mileage observations and stored mileage analyses), e.g. to honor an
    /// LGPD erasure request. This is the only path that removes mileage
    /// evidence; it is never edited.
    ///
    /// # Errors
    /// [`DataError::NotFound`] or SQLite errors.
    pub fn delete_vehicle(&self, id: i64) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM vehicles WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(DataError::NotFound {
                entity: "vehicle",
                id,
            });
        }
        // Already deleted and committed: not an error when it has to wait.
        let _ = self.discard_old_pages();
        Ok(())
    }

    // --------------------------------------------------------- inspections --

    /// Starts a diagnostic session (status `in_progress`, `started_at` = now).
    ///
    /// # Errors
    /// [`DataError::NotFound`] when the vehicle does not exist, SQLite errors.
    pub fn start_inspection(&self, new: &NewInspection) -> Result<Inspection> {
        self.start_inspection_at(new, now_ms())
    }

    /// [`Self::start_inspection`] with an explicit start time (imports, tests).
    ///
    /// # Errors
    /// Same as [`Self::start_inspection`].
    pub fn start_inspection_at(
        &self,
        new: &NewInspection,
        started_at: TimestampMs,
    ) -> Result<Inspection> {
        // Clear error instead of a generic FK violation.
        self.vehicle(new.vehicle_id)?;
        self.conn.execute(
            "INSERT INTO inspections (vehicle_id, started_at, odometer_km_reported,
                 adapter_description, adapter_version, protocol, status, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'in_progress', ?7)",
            params![
                new.vehicle_id,
                started_at,
                new.odometer_km_reported,
                new.adapter_description.trim(),
                new.adapter_version.trim(),
                new.protocol.trim(),
                new.notes.trim(),
            ],
        )?;
        self.inspection(self.conn.last_insert_rowid())
    }

    /// Updates the fields discovered during an in-progress session.
    ///
    /// # Errors
    /// [`DataError::NotFound`], [`DataError::InspectionNotInProgress`], SQLite
    /// errors.
    pub fn update_inspection(&self, id: i64, update: &InspectionUpdate) -> Result<Inspection> {
        let vin = update
            .vin_read_from_ecu
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        // Check and update atomically: another connection (UI and CLI on the
        // same file) could close the inspection in between.
        let tx = self.conn.unchecked_transaction()?;
        require_in_progress(&tx, id)?;
        tx.execute(
            "UPDATE inspections SET odometer_km_reported = ?2, protocol = ?3,
                 vin_read_from_ecu = ?4, mil_on = ?5, notes = ?6
             WHERE id = ?1",
            params![
                id,
                update.odometer_km_reported,
                update.protocol.trim(),
                vin,
                update.mil_on,
                update.notes.trim(),
            ],
        )?;
        tx.commit()?;
        self.inspection(id)
    }

    /// Replaces the notes of an inspection (allowed in any status).
    ///
    /// # Errors
    /// [`DataError::NotFound`] or SQLite errors.
    pub fn set_inspection_notes(&self, id: i64, notes: &str) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE inspections SET notes = ?2 WHERE id = ?1",
            params![id, notes.trim()],
        )?;
        if n == 0 {
            return Err(DataError::NotFound {
                entity: "inspection",
                id,
            });
        }
        Ok(())
    }

    /// Marks an in-progress session as completed (`finished_at` = now).
    ///
    /// # Errors
    /// [`DataError::NotFound`], [`DataError::InspectionNotInProgress`], SQLite
    /// errors.
    pub fn finish_inspection(&self, id: i64) -> Result<Inspection> {
        self.close_inspection(id, InspectionStatus::Completed)
    }

    /// Marks an in-progress session as aborted (`finished_at` = now). Data
    /// already recorded is kept.
    ///
    /// # Errors
    /// [`DataError::NotFound`], [`DataError::InspectionNotInProgress`], SQLite
    /// errors.
    pub fn abort_inspection(&self, id: i64) -> Result<Inspection> {
        self.close_inspection(id, InspectionStatus::Aborted)
    }

    fn close_inspection(&self, id: i64, status: InspectionStatus) -> Result<Inspection> {
        let tx = self.conn.unchecked_transaction()?;
        require_in_progress(&tx, id)?;
        tx.execute(
            "UPDATE inspections SET status = ?2, finished_at = ?3 WHERE id = ?1",
            params![id, status.as_str(), now_ms()],
        )?;
        tx.commit()?;
        self.inspection(id)
    }

    /// Deletes an inspection and its DTCs, readings and ECU data.
    ///
    /// # Errors
    /// [`DataError::NotFound`] or SQLite errors.
    pub fn delete_inspection(&self, id: i64) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM inspections WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(DataError::NotFound {
                entity: "inspection",
                id,
            });
        }
        // Already deleted and committed: not an error when it has to wait.
        let _ = self.discard_old_pages();
        Ok(())
    }

    /// Inspection by id.
    ///
    /// # Errors
    /// [`DataError::NotFound`] or SQLite errors.
    pub fn inspection(&self, id: i64) -> Result<Inspection> {
        self.conn
            .query_row(
                &format!("SELECT {INSPECTION_COLUMNS} FROM inspections WHERE id = ?1"),
                [id],
                inspection_from_row,
            )
            .optional()?
            .ok_or(DataError::NotFound {
                entity: "inspection",
                id,
            })?
    }

    /// Inspection history of a vehicle, newest first.
    ///
    /// # Errors
    /// SQLite errors.
    pub fn list_inspections(&self, vehicle_id: i64) -> Result<Vec<InspectionSummary>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {INSPECTION_COLUMNS},
                 (SELECT count(*) FROM inspection_dtcs d WHERE d.inspection_id = inspections.id)
             FROM inspections WHERE vehicle_id = ?1
             ORDER BY started_at DESC, id DESC"
        ))?;
        let rows = stmt.query_map([vehicle_id], |r| {
            let dtc_count: u32 = r.get(15)?;
            Ok(inspection_from_row(r)?.map(|inspection| InspectionSummary {
                inspection,
                dtc_count,
            }))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row??);
        }
        Ok(out)
    }

    /// Adds DTCs to an in-progress inspection in a single transaction (all
    /// or nothing). A DTC already recorded with the same code, kind and ECU
    /// is skipped. Returns the number of rows inserted.
    ///
    /// # Errors
    /// Validation errors, [`DataError::InspectionNotInProgress`], SQLite errors.
    pub fn add_dtcs(&mut self, inspection_id: i64, dtcs: &[NewDtc]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        require_in_progress(&tx, inspection_id)?;
        let n = insert_dtcs(&tx, inspection_id, dtcs)?;
        tx.commit()?;
        Ok(n)
    }

    /// Adds readings to an in-progress inspection in a single transaction.
    ///
    /// # Errors
    /// Validation errors, [`DataError::InspectionNotInProgress`], SQLite errors.
    pub fn add_readings(&mut self, inspection_id: i64, readings: &[NewReading]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        require_in_progress(&tx, inspection_id)?;
        let n = insert_readings(&tx, inspection_id, readings)?;
        tx.commit()?;
        Ok(n)
    }

    /// Adds ECU identification items to an in-progress inspection in a single
    /// transaction.
    ///
    /// # Errors
    /// Validation errors, [`DataError::InspectionNotInProgress`], SQLite errors.
    pub fn add_ecu_info(&mut self, inspection_id: i64, items: &[NewEcuInfo]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        require_in_progress(&tx, inspection_id)?;
        let n = insert_ecu_info(&tx, inspection_id, items)?;
        tx.commit()?;
        Ok(n)
    }

    /// Stores a diagnostic scan in an in-progress inspection, in a single
    /// transaction: session fields (adapter, connection, protocol, VIN read,
    /// MIL, battery voltage, reported DTC count; empty/`None` values keep what
    /// is stored), DTCs, readings, ECU identification and warnings.
    ///
    /// # Errors
    /// Validation errors, [`DataError::InspectionNotInProgress`], SQLite
    /// errors; nothing is stored on error.
    pub fn import_scan(&mut self, inspection_id: i64, scan: &ScanImport) -> Result<ImportSummary> {
        let tx = self.conn.transaction()?;
        require_in_progress(&tx, inspection_id)?;
        let text = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
        let vin = scan.vin.as_deref().and_then(text);
        tx.execute(
            "UPDATE inspections SET
                 adapter_description = coalesce(?2, adapter_description),
                 adapter_version = coalesce(?3, adapter_version),
                 transport = coalesce(?4, transport),
                 protocol = coalesce(?5, protocol),
                 vin_read_from_ecu = coalesce(?6, vin_read_from_ecu),
                 mil_on = coalesce(?7, mil_on),
                 battery_voltage = coalesce(?8, battery_voltage),
                 dtc_count_reported = coalesce(?9, dtc_count_reported)
             WHERE id = ?1",
            params![
                inspection_id,
                text(&scan.adapter_description),
                text(&scan.adapter_identity),
                text(&scan.transport),
                text(&scan.protocol),
                vin,
                scan.mil_on,
                scan.battery_voltage.filter(|v| v.is_finite()),
                scan.dtc_count_reported,
            ],
        )?;
        let summary = ImportSummary {
            dtcs: insert_dtcs(&tx, inspection_id, &scan.dtcs)?,
            readings: insert_readings(&tx, inspection_id, &scan.readings)?,
            ecu_info: insert_ecu_info(&tx, inspection_id, &scan.ecu_info)?,
            warnings: insert_warnings(&tx, inspection_id, &scan.warnings)?,
        };
        tx.commit()?;
        Ok(summary)
    }

    /// Full inspection: session, vehicle, DTCs, readings and ECU data.
    ///
    /// # Errors
    /// [`DataError::NotFound`] or SQLite errors.
    pub fn inspection_detail(&self, id: i64) -> Result<InspectionDetail> {
        let inspection = self.inspection(id)?;
        let vehicle = self.vehicle(inspection.vehicle_id)?;

        let mut stmt = self.conn.prepare(
            "SELECT id, inspection_id, code, kind, ecu_address, description, origin
             FROM inspection_dtcs WHERE inspection_id = ?1
             ORDER BY CASE kind WHEN 'stored' THEN 0 WHEN 'pending' THEN 1 ELSE 2 END,
                      code, ecu_address",
        )?;
        let mut dtcs = Vec::new();
        for row in stmt.query_map([id], dtc_from_row)? {
            dtcs.push(row??);
        }

        let mut stmt = self.conn.prepare(&format!(
            "SELECT {READING_COLUMNS} FROM inspection_readings WHERE inspection_id = ?1
             ORDER BY captured_at, id"
        ))?;
        let readings = stmt
            .query_map([id], reading_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut stmt = self.conn.prepare(
            "SELECT id, inspection_id, ecu_address, key, value, raw_hex
             FROM ecu_info WHERE inspection_id = ?1 ORDER BY ecu_address, key, id",
        )?;
        let ecu_info = stmt
            .query_map([id], |r| {
                Ok(EcuInfo {
                    id: r.get(0)?,
                    inspection_id: r.get(1)?,
                    ecu_address: r.get(2)?,
                    key: r.get(3)?,
                    value: r.get(4)?,
                    raw_hex: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut stmt = self.conn.prepare(
            "SELECT message FROM inspection_warnings WHERE inspection_id = ?1 ORDER BY id",
        )?;
        let warnings = stmt
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;

        Ok(InspectionDetail {
            inspection,
            vehicle,
            dtcs,
            readings,
            ecu_info,
            warnings,
        })
    }
}

// ------------------------------------------------------------ mileage --

const OBSERVATION_COLUMNS: &str = "id, vehicle_id, inspection_id, source, quantity, value, unit, \
     km, observed_at, recorded_at, module, ecu_address, service, pid, vin, protocol, origin, \
     raw_response, reference, notes, import_key, evidence_sha256";

const ANALYSIS_COLUMNS: &str = "id, vehicle_id, analyzed_at, rules_version, tolerance_km, \
     classification, justification, latest_km, latest_observation_id, observations_used, \
     observations_excluded, limitations";

/// Fixed module label of values declared from the dashboard.
const PANEL_MODULE: &str = "Painel";

impl Database {
    /// Stores one mileage value typed by the user (manual entry or historical
    /// record). Validated first; stored append-only with its SHA-256.
    ///
    /// # Errors
    /// [`DataError::InvalidMileage`] (invalid value, unit, date or evidence),
    /// [`DataError::NotFound`] (vehicle or inspection), SQLite errors.
    pub fn add_mileage_observation(
        &mut self,
        new: &NewMileageObservation,
    ) -> Result<MileageObservation> {
        let tx = self.conn.transaction()?;
        let id = insert_observation(&tx, new, None)?
            .ok_or_else(|| DataError::InvalidMileage("registro já existente".to_owned()))?;
        tx.commit()?;
        self.mileage_observation(id)
    }

    /// Mileage observation by id.
    ///
    /// # Errors
    /// [`DataError::NotFound`], [`DataError::CorruptValue`] or SQLite errors.
    pub fn mileage_observation(&self, id: i64) -> Result<MileageObservation> {
        self.conn
            .query_row(
                &format!("SELECT {OBSERVATION_COLUMNS} FROM mileage_observations WHERE id = ?1"),
                [id],
                observation_from_row,
            )
            .optional()?
            .ok_or(DataError::NotFound {
                entity: "mileage_observation",
                id,
            })?
    }

    /// Every mileage value of a vehicle, chronological: dated values by date
    /// (then by id), undated values last in the order they were stored.
    ///
    /// # Errors
    /// [`DataError::NotFound`] (vehicle), [`DataError::CorruptValue`], SQLite
    /// errors.
    pub fn mileage_history(&self, vehicle_id: i64) -> Result<MileageHistory> {
        let vehicle = self.vehicle(vehicle_id)?;
        let observations = self.query_observations(
            "vehicle_id = ?1 ORDER BY observed_at IS NULL, observed_at, id",
            params![vehicle_id],
        )?;
        Ok(MileageHistory {
            vehicle,
            observations,
        })
    }

    /// Electronic readings of one module (ECU address, any spelling accepted
    /// by the scan import) of a vehicle, chronological.
    ///
    /// # Errors
    /// [`DataError::InvalidHex`] for an invalid address, [`DataError::NotFound`]
    /// (vehicle), SQLite errors.
    pub fn mileage_readings_by_module(
        &self,
        vehicle_id: i64,
        ecu_address: &str,
    ) -> Result<Vec<MileageObservation>> {
        self.vehicle(vehicle_id)?;
        let ecu = normalize_ecu_address(ecu_address)?;
        self.query_observations(
            "vehicle_id = ?1 AND source = 'electronic' AND ecu_address = ?2
             ORDER BY observed_at IS NULL, observed_at, id",
            params![vehicle_id, ecu],
        )
    }

    fn query_observations(
        &self,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<MileageObservation>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {OBSERVATION_COLUMNS} FROM mileage_observations WHERE {filter}"
        ))?;
        let mut out = Vec::new();
        for row in stmt.query_map(params, observation_from_row)? {
            out.push(row??);
        }
        Ok(out)
    }

    /// Copies the mileage evidence of an inspection into the vehicle's
    /// mileage history, in one transaction: the odometer typed by the
    /// technician (source `inspection`) and the service 01 readings of PIDs
    /// 0xA6, 0x31 and 0x21 (source `electronic`, raw bytes kept). The copies
    /// are snapshots (inspections can still be edited or deleted) linked by
    /// their import key; importing the same inspection again stores nothing
    /// new. Readings whose raw bytes do not decode to a distance are rejected
    /// and listed, never stored.
    ///
    /// # Errors
    /// [`DataError::NotFound`], SQLite errors; nothing is stored on error.
    pub fn import_inspection_mileage(
        &mut self,
        inspection_id: i64,
    ) -> Result<MileageImportSummary> {
        let detail = self.inspection_detail(inspection_id)?;
        let insp = &detail.inspection;
        let mut items: Vec<(NewMileageObservation, String)> = Vec::new();
        let mut summary = MileageImportSummary::default();

        if let Some(km) = insp.odometer_km_reported {
            items.push((
                NewMileageObservation {
                    vehicle_id: insp.vehicle_id,
                    inspection_id: Some(insp.id),
                    source: MileageSource::Inspection,
                    quantity: MileageQuantity::Odometer,
                    value: f64::from(km),
                    unit: DistanceUnit::Km,
                    observed_at: Some(insp.started_at),
                    module: PANEL_MODULE.to_owned(),
                    ecu_address: String::new(),
                    service: None,
                    pid: None,
                    vin: None,
                    protocol: String::new(),
                    origin: format!("Odômetro informado na inspeção nº {}", insp.id),
                    raw_response: String::new(),
                    reference: format!("inspeção nº {}", insp.id),
                    notes: String::new(),
                },
                format!("inspection:{}:reported", insp.id),
            ));
        }
        for r in detail.readings.iter().filter(|r| r.service == 0x01) {
            let Some(quantity) = MileageQuantity::from_obd_pid(r.pid) else {
                continue;
            };
            let Some(value) = decode_obd_distance(r.pid, &r.raw_hex) else {
                summary.rejected.push(format!(
                    "leitura nº {} (PID {:02X}, ECU {}): resposta \"{}\" não contém uma distância \
                     válida",
                    r.id, r.pid, r.ecu_address, r.raw_hex
                ));
                continue;
            };
            items.push((
                NewMileageObservation {
                    vehicle_id: insp.vehicle_id,
                    inspection_id: Some(insp.id),
                    source: MileageSource::Electronic,
                    quantity,
                    value,
                    unit: DistanceUnit::Km,
                    observed_at: Some(r.captured_at),
                    module: format!("ECU {}", r.ecu_address),
                    ecu_address: r.ecu_address.clone(),
                    service: Some(r.service),
                    pid: Some(r.pid),
                    vin: insp.vin_read_from_ecu.clone(),
                    protocol: insp.protocol.clone(),
                    origin: format!("Leitura OBD da inspeção nº {}", insp.id),
                    raw_response: r.raw_hex.clone(),
                    reference: format!("inspeção nº {}, leitura nº {}", insp.id, r.id),
                    notes: String::new(),
                },
                format!("reading:{}", r.id),
            ));
        }
        self.insert_import(&items, &mut summary)?;
        Ok(summary)
    }

    /// Stores a mileage reading session of `mdn-scan km read` for a vehicle,
    /// in one transaction. Each answer is decoded again from its raw bytes;
    /// answers that are too short, malformed, of another service or whose
    /// decoded value differs from the core's are rejected and listed. The
    /// VIN read is stored with each value (a VIN different from the vehicle's
    /// is reported by the analysis, not hidden). Importing the same document
    /// again stores nothing new.
    ///
    /// # Errors
    /// [`DataError::NotFound`] (vehicle), [`DataError::InvalidMileage`] when the
    /// session has no date, SQLite errors; nothing is stored on error.
    pub fn import_obd_mileage(
        &mut self,
        vehicle_id: i64,
        read: &ObdMileageRead,
    ) -> Result<MileageImportSummary> {
        self.vehicle(vehicle_id)?;
        let observed_at = read.started_at.ok_or_else(|| {
            DataError::InvalidMileage("sessão de leitura sem data (started_at)".to_owned())
        })?;
        let mut summary = MileageImportSummary::default();
        let mut items = Vec::new();
        for r in &read.readings {
            let quantity = MileageQuantity::from_obd_pid(r.pid).filter(|_| r.service == 0x01);
            let decoded = decode_obd_distance(r.pid, &r.raw_hex);
            let (Some(quantity), Some(value)) = (quantity, decoded) else {
                summary.rejected.push(format!(
                    "ECU {} serviço {:02X} PID {:02X}: resposta \"{}\" inválida ou incompleta",
                    r.ecu, r.service, r.pid, r.raw_hex
                ));
                continue;
            };
            if r.value.is_some_and(|v| (v - value).abs() >= 0.05) {
                summary.rejected.push(format!(
                    "ECU {} PID {:02X}: valor informado não confere com a resposta bruta",
                    r.ecu, r.pid
                ));
                continue;
            }
            let ecu = normalize_ecu_address(&r.ecu)?;
            items.push((
                NewMileageObservation {
                    vehicle_id,
                    inspection_id: None,
                    source: MileageSource::Electronic,
                    quantity,
                    value,
                    unit: DistanceUnit::Km,
                    observed_at: Some(observed_at),
                    module: format!("ECU {ecu}"),
                    ecu_address: ecu.clone(),
                    service: Some(r.service),
                    pid: Some(r.pid),
                    vin: read.vin.clone(),
                    protocol: read.protocol.clone(),
                    origin: "Leitura OBD (mdn-scan km read)".to_owned(),
                    raw_response: r.raw_hex.clone(),
                    reference: format!("sessão {}", read.document_sha256),
                    notes: String::new(),
                },
                format!("obd:{}:{ecu}:{:02X}", read.document_sha256, r.pid),
            ));
        }
        self.insert_import(&items, &mut summary)?;
        Ok(summary)
    }

    fn insert_import(
        &mut self,
        items: &[(NewMileageObservation, String)],
        summary: &mut MileageImportSummary,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (new, key) in items {
            match insert_observation(&tx, new, Some(key))? {
                Some(id) => summary.inserted.push(id),
                None => summary.already_imported += 1,
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Runs [`crate::mileage::analyze`] on the stored history (nothing is
    /// stored; see [`Self::save_mileage_analysis`]).
    ///
    /// # Errors
    /// [`DataError::NotFound`] (vehicle), SQLite errors.
    pub fn analyze_mileage(
        &self,
        vehicle_id: i64,
        tolerance_km: u32,
        now: TimestampMs,
    ) -> Result<MileageAnalysis> {
        let history = self.mileage_history(vehicle_id)?;
        Ok(analyze(
            &history.vehicle,
            &history.observations,
            tolerance_km,
            now,
        ))
    }

    /// Stores an analysis and its findings in one transaction (append-only:
    /// analyses are never edited). Returns the stored analysis with its id.
    ///
    /// # Errors
    /// [`DataError::NotFound`] (vehicle), [`DataError::InvalidMileage`] when it
    /// cites observations of another vehicle or was already stored, SQLite
    /// errors; nothing is stored on error.
    pub fn save_mileage_analysis(&mut self, analysis: &MileageAnalysis) -> Result<MileageAnalysis> {
        if analysis.id.is_some() {
            return Err(DataError::InvalidMileage("análise já gravada".to_owned()));
        }
        self.vehicle(analysis.vehicle_id)?;
        let tx = self.conn.transaction()?;
        check_cited_observations(&tx, analysis)?;
        let id = insert_analysis(&tx, analysis)?;
        tx.commit()?;
        self.mileage_analysis(id)
    }

    /// Stored analysis by id, with its findings.
    ///
    /// # Errors
    /// [`DataError::NotFound`], [`DataError::CorruptValue`], SQLite errors.
    pub fn mileage_analysis(&self, id: i64) -> Result<MileageAnalysis> {
        let mut analysis = self
            .conn
            .query_row(
                &format!("SELECT {ANALYSIS_COLUMNS} FROM mileage_analyses WHERE id = ?1"),
                [id],
                analysis_from_row,
            )
            .optional()?
            .ok_or(DataError::NotFound {
                entity: "mileage_analysis",
                id,
            })??;
        analysis.inconsistencies = self.analysis_inconsistencies(id)?;
        Ok(analysis)
    }

    /// Stored analyses of a vehicle, newest first.
    ///
    /// # Errors
    /// [`DataError::CorruptValue`], SQLite errors.
    pub fn mileage_analyses(&self, vehicle_id: i64) -> Result<Vec<MileageAnalysis>> {
        let ids: Vec<i64> = self
            .conn
            .prepare(
                "SELECT id FROM mileage_analyses WHERE vehicle_id = ?1
                 ORDER BY analyzed_at DESC, id DESC",
            )?
            .query_map([vehicle_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.into_iter()
            .map(|id| self.mileage_analysis(id))
            .collect()
    }

    fn analysis_inconsistencies(&self, analysis_id: i64) -> Result<Vec<MileageInconsistency>> {
        let mut stmt = self.conn.prepare(
            "SELECT kind, confidence, observation_ids, justification, possible_explanations
             FROM mileage_inconsistencies WHERE analysis_id = ?1 ORDER BY id",
        )?;
        let mut out = Vec::new();
        for row in stmt.query_map([analysis_id], inconsistency_from_row)? {
            out.push(row??);
        }
        Ok(out)
    }
}

/// Validates and inserts one observation. With an import key, returns `None`
/// when the same key was already imported for the vehicle.
fn insert_observation(
    tx: &Transaction<'_>,
    new: &NewMileageObservation,
    import_key: Option<&str>,
) -> Result<Option<i64>> {
    let v = validate_observation(tx, new)?;
    if let Some(key) = import_key {
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM mileage_observations
                 WHERE vehicle_id = ?1 AND import_key = ?2)",
            params![v.vehicle_id, key],
            |r| r.get(0),
        )?;
        if exists {
            return Ok(None);
        }
    }
    let km = v.km()?;
    let sha = sha256_hex(v.canonical().as_bytes());
    tx.execute(
        "INSERT INTO mileage_observations (vehicle_id, inspection_id, source, quantity, value,
             unit, km, observed_at, recorded_at, module, ecu_address, service, pid, vin,
             protocol, origin, raw_response, reference, notes, import_key, evidence_sha256)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
             ?18, ?19, ?20, ?21)",
        params![
            v.vehicle_id,
            v.inspection_id,
            v.source.as_str(),
            v.quantity.as_str(),
            v.value,
            v.unit.as_str(),
            km,
            v.observed_at,
            now_ms(),
            v.module,
            v.ecu_address,
            v.service,
            v.pid,
            v.vin,
            v.protocol,
            v.origin,
            v.raw_response,
            v.reference,
            v.notes,
            import_key,
            sha,
        ],
    )?;
    Ok(Some(tx.last_insert_rowid()))
}

/// Checks an observation and returns it normalized (trimmed text, normalized
/// ECU address, VIN and raw bytes) exactly as it will be stored and hashed.
fn validate_observation(
    conn: &Connection,
    new: &NewMileageObservation,
) -> Result<NewMileageObservation> {
    let invalid = |why: &str| Err(DataError::InvalidMileage(why.to_owned()));
    let vehicle_exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM vehicles WHERE id = ?1)",
        [new.vehicle_id],
        |r| r.get(0),
    )?;
    if !vehicle_exists {
        return Err(DataError::NotFound {
            entity: "vehicle",
            id: new.vehicle_id,
        });
    }
    if let Some(inspection_id) = new.inspection_id {
        let owner: Option<i64> = conn
            .query_row(
                "SELECT vehicle_id FROM inspections WHERE id = ?1",
                [inspection_id],
                |r| r.get(0),
            )
            .optional()?;
        match owner {
            None => {
                return Err(DataError::NotFound {
                    entity: "inspection",
                    id: inspection_id,
                });
            }
            Some(owner) if owner != new.vehicle_id => {
                return invalid("a inspeção pertence a outro veículo");
            }
            Some(_) => {}
        }
    }
    if new.observed_at.is_some_and(|t| t < 0) {
        return invalid("data anterior a 1970");
    }
    new.km()?;

    let mut v = new.clone();
    v.module = new.module.trim().to_owned();
    v.protocol = new.protocol.trim().to_owned();
    v.origin = new.origin.trim().to_owned();
    v.reference = new.reference.trim().to_owned();
    v.notes = new.notes.trim().to_owned();
    v.vin = normalize_optional_vin(new.vin.as_deref())?;
    v.raw_response = normalize_hex("raw_response", &new.raw_response)?;
    v.ecu_address = if new.ecu_address.trim().is_empty() {
        String::new()
    } else {
        normalize_ecu_address(&new.ecu_address)?
    };

    if new.source == MileageSource::Electronic {
        let (Some(0x01), Some(pid)) = (new.service, new.pid) else {
            return invalid("leitura eletrônica sem serviço 01 e PID");
        };
        if MileageQuantity::from_obd_pid(pid) != Some(new.quantity) {
            return invalid("o PID não corresponde à grandeza informada");
        }
        if v.ecu_address.is_empty() {
            return invalid("leitura eletrônica sem endereço da ECU");
        }
        if new.unit != DistanceUnit::Km {
            return invalid("leituras OBD são sempre em km");
        }
        // The stored value must be what the raw bytes say: a value without
        // its evidence is not an electronic reading.
        match decode_obd_distance(pid, &v.raw_response) {
            Some(decoded) if (decoded - new.value).abs() < 0.05 => {}
            _ => return invalid("o valor não corresponde à resposta bruta"),
        }
    } else {
        if new.quantity != MileageQuantity::Odometer {
            return invalid("contadores parciais só podem vir de leitura eletrônica");
        }
        if new.service.is_some() || new.pid.is_some() || !v.raw_response.is_empty() {
            return invalid("valor declarado não pode trazer dados de resposta OBD");
        }
    }
    if new.source == MileageSource::Inspection && new.inspection_id.is_none() {
        return invalid("valor de inspeção sem a inspeção");
    }
    if new.source == MileageSource::HistoricalRecord && v.reference.is_empty() {
        return invalid("registro histórico sem referência do documento");
    }
    Ok(v)
}

/// An analysis may only cite observations of its own vehicle.
fn check_cited_observations(tx: &Transaction<'_>, a: &MileageAnalysis) -> Result<()> {
    let cited = a
        .observations_used
        .iter()
        .chain(a.observations_excluded.iter().map(|e| &e.observation_id))
        .chain(a.inconsistencies.iter().flat_map(|i| &i.observation_ids))
        .chain(a.latest_observation_id.iter());
    let mut stmt = tx.prepare("SELECT vehicle_id FROM mileage_observations WHERE id = ?1")?;
    for id in cited {
        let owner: Option<i64> = stmt.query_row([id], |r| r.get(0)).optional()?;
        if owner != Some(a.vehicle_id) {
            return Err(DataError::InvalidMileage(format!(
                "a análise cita o registro nº {id}, que não é deste veículo"
            )));
        }
    }
    Ok(())
}

fn insert_analysis(tx: &Transaction<'_>, a: &MileageAnalysis) -> Result<i64> {
    let excluded: Vec<serde_json::Value> = a
        .observations_excluded
        .iter()
        .map(|e| serde_json::json!({ "observation_id": e.observation_id, "reason": e.reason }))
        .collect();
    tx.execute(
        "INSERT INTO mileage_analyses (vehicle_id, analyzed_at, rules_version, tolerance_km,
             classification, justification, latest_km, latest_observation_id,
             observations_used, observations_excluded, limitations)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            a.vehicle_id,
            a.analyzed_at,
            a.rules_version,
            a.tolerance_km,
            a.classification.as_str(),
            a.justification,
            a.latest_km,
            a.latest_observation_id,
            to_json(&a.observations_used)?,
            to_json(&excluded)?,
            to_json(&a.limitations)?,
        ],
    )?;
    let id = tx.last_insert_rowid();
    let mut stmt = tx.prepare(
        "INSERT INTO mileage_inconsistencies (analysis_id, kind, confidence, observation_ids,
             justification, possible_explanations)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for i in &a.inconsistencies {
        stmt.execute(params![
            id,
            i.kind.as_str(),
            i.confidence.as_str(),
            to_json(&i.observation_ids)?,
            i.justification,
            to_json(&i.possible_explanations)?,
        ])?;
    }
    Ok(id)
}

pub(crate) fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| DataError::InvalidJson(e.to_string()))
}

pub(crate) fn from_json<T: serde::de::DeserializeOwned>(
    column: &'static str,
    text: &str,
) -> Result<T> {
    serde_json::from_str(text).map_err(|_| DataError::CorruptValue {
        column,
        value: text.to_owned(),
    })
}

fn observation_from_row(r: &Row<'_>) -> rusqlite::Result<Result<MileageObservation>> {
    let source: String = r.get(3)?;
    let quantity: String = r.get(4)?;
    let unit: String = r.get(6)?;
    let parsed = (|| {
        Ok((
            MileageSource::parse(&source)?,
            MileageQuantity::parse(&quantity)?,
            DistanceUnit::parse(&unit)?,
        ))
    })();
    let (source, quantity, unit) = match parsed {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    Ok(Ok(MileageObservation {
        id: r.get(0)?,
        vehicle_id: r.get(1)?,
        inspection_id: r.get(2)?,
        source,
        quantity,
        value: r.get(5)?,
        unit,
        km: r.get(7)?,
        observed_at: r.get(8)?,
        recorded_at: r.get(9)?,
        module: r.get(10)?,
        ecu_address: r.get(11)?,
        service: r.get(12)?,
        pid: r.get(13)?,
        vin: r.get(14)?,
        protocol: r.get(15)?,
        origin: r.get(16)?,
        raw_response: r.get(17)?,
        reference: r.get(18)?,
        notes: r.get(19)?,
        import_key: r.get(20)?,
        evidence_sha256: r.get(21)?,
    }))
}

fn analysis_from_row(r: &Row<'_>) -> rusqlite::Result<Result<MileageAnalysis>> {
    let classification: String = r.get(5)?;
    let used: String = r.get(9)?;
    let excluded: String = r.get(10)?;
    let limitations: String = r.get(11)?;
    let id: i64 = r.get(0)?;
    let vehicle_id: i64 = r.get(1)?;
    let analyzed_at: TimestampMs = r.get(2)?;
    let rules_version: u32 = r.get(3)?;
    let tolerance_km: u32 = r.get(4)?;
    let justification: String = r.get(6)?;
    let latest_km: Option<u32> = r.get(7)?;
    let latest_observation_id: Option<i64> = r.get(8)?;
    Ok((|| {
        let excluded: Vec<serde_json::Value> =
            from_json("mileage_analyses.observations_excluded", &excluded)?;
        let observations_excluded = excluded
            .iter()
            .map(|e| {
                Some(ExcludedObservation {
                    observation_id: e.get("observation_id")?.as_i64()?,
                    reason: e.get("reason")?.as_str()?.to_owned(),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| DataError::CorruptValue {
                column: "mileage_analyses.observations_excluded",
                value: serde_json::Value::Array(excluded.clone()).to_string(),
            })?;
        Ok(MileageAnalysis {
            id: Some(id),
            vehicle_id,
            analyzed_at,
            rules_version,
            tolerance_km,
            classification: MileageClassification::parse(&classification)?,
            justification,
            latest_km,
            latest_observation_id,
            observations_used: from_json("mileage_analyses.observations_used", &used)?,
            observations_excluded,
            inconsistencies: Vec::new(),
            limitations: from_json("mileage_analyses.limitations", &limitations)?,
        })
    })())
}

fn inconsistency_from_row(r: &Row<'_>) -> rusqlite::Result<Result<MileageInconsistency>> {
    let kind: String = r.get(0)?;
    let confidence: String = r.get(1)?;
    let ids: String = r.get(2)?;
    let justification: String = r.get(3)?;
    let explanations: String = r.get(4)?;
    Ok((|| {
        Ok(MileageInconsistency {
            kind: InconsistencyKind::parse(&kind)?,
            confidence: MileageConfidence::parse(&confidence)?,
            observation_ids: from_json("mileage_inconsistencies.observation_ids", &ids)?,
            justification,
            possible_explanations: from_json(
                "mileage_inconsistencies.possible_explanations",
                &explanations,
            )?,
        })
    })())
}

fn insert_dtcs(conn: &Connection, inspection_id: i64, dtcs: &[NewDtc]) -> Result<usize> {
    let mut stmt = conn.prepare(
        "INSERT INTO inspection_dtcs
             (inspection_id, code, kind, ecu_address, description, origin)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (inspection_id, code, kind, ecu_address) DO NOTHING",
    )?;
    let mut inserted = 0;
    for d in dtcs {
        let description = d
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        inserted += stmt.execute(params![
            inspection_id,
            normalize_dtc_code(&d.code)?,
            d.kind.as_str(),
            normalize_ecu_address(&d.ecu_address)?,
            description,
            d.origin.as_str(),
        ])?;
    }
    Ok(inserted)
}

fn insert_readings(
    conn: &Connection,
    inspection_id: i64,
    readings: &[NewReading],
) -> Result<usize> {
    let mut stmt = conn.prepare(
        "INSERT INTO inspection_readings (inspection_id, captured_at, ecu_address,
             service, pid, name, value, text_value, unit, raw_hex)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for r in readings {
        // NaN/infinity are not storable as REAL evidence: keep NULL.
        let value = r.value.filter(|v| v.is_finite());
        stmt.execute(params![
            inspection_id,
            r.captured_at,
            normalize_ecu_address(&r.ecu_address)?,
            r.service,
            r.pid,
            r.name.trim(),
            value,
            r.text_value,
            r.unit.trim(),
            normalize_hex("raw_hex", &r.raw_hex)?,
        ])?;
    }
    Ok(readings.len())
}

fn insert_ecu_info(conn: &Connection, inspection_id: i64, items: &[NewEcuInfo]) -> Result<usize> {
    let mut stmt = conn.prepare(
        "INSERT INTO ecu_info (inspection_id, ecu_address, key, value, raw_hex)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for e in items {
        stmt.execute(params![
            inspection_id,
            normalize_ecu_address(&e.ecu_address)?,
            e.key.trim(),
            e.value,
            normalize_hex("raw_hex", &e.raw_hex)?,
        ])?;
    }
    Ok(items.len())
}

fn insert_warnings(conn: &Connection, inspection_id: i64, warnings: &[String]) -> Result<usize> {
    let mut stmt =
        conn.prepare("INSERT INTO inspection_warnings (inspection_id, message) VALUES (?1, ?2)")?;
    let mut n = 0;
    for w in warnings.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        n += stmt.execute(params![inspection_id, w])?;
    }
    Ok(n)
}

fn require_in_progress(conn: &Connection, id: i64) -> Result<()> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM inspections WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?;
    let status = status.ok_or(DataError::NotFound {
        entity: "inspection",
        id,
    })?;
    match InspectionStatus::parse(&status)? {
        InspectionStatus::InProgress => Ok(()),
        other => Err(DataError::InspectionNotInProgress {
            id,
            status: other.as_str(),
        }),
    }
}

/// Validated vehicle fields.
struct NormalizedVehicle {
    plate: String,
    vin: Option<String>,
    make: String,
    model: String,
    model_year: Option<u16>,
    engine: String,
    fuel: Option<Fuel>,
    color: String,
    owner_name: String,
    owner_phone: String,
    notes: String,
    search_text: String,
}

impl NormalizedVehicle {
    fn new(input: &VehicleInput) -> Result<Self> {
        let plate = normalize_plate(&input.plate)?;
        let vin = normalize_optional_vin(input.vin.as_deref())?;
        if let Some(year) = input.model_year.filter(|y| !(1886..=2100).contains(y)) {
            return Err(DataError::InvalidModelYear(year));
        }
        let make = input.make.trim().to_owned();
        let model = input.model.trim().to_owned();
        let owner_name = input.owner_name.trim().to_owned();
        let search_text = fold_search(&format!(
            "{plate} {} {owner_name} {make} {model}",
            vin.as_deref().unwrap_or("")
        ));
        Ok(Self {
            plate,
            vin,
            make,
            model,
            model_year: input.model_year,
            engine: input.engine.trim().to_owned(),
            fuel: input.fuel,
            color: input.color.trim().to_owned(),
            owner_name,
            owner_phone: input.owner_phone.trim().to_owned(),
            notes: input.notes.trim().to_owned(),
            search_text,
        })
    }
}

fn check_unique(tx: &Transaction<'_>, v: &NormalizedVehicle, own_id: Option<i64>) -> Result<()> {
    let own = own_id.unwrap_or(-1);
    let plate_taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM vehicles WHERE plate = ?1 AND id <> ?2)",
        params![v.plate, own],
        |r| r.get(0),
    )?;
    if plate_taken {
        return Err(DataError::DuplicatePlate(v.plate.clone()));
    }
    if let Some(vin) = &v.vin {
        let vin_taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM vehicles WHERE vin = ?1 AND id <> ?2)",
            params![vin, own],
            |r| r.get(0),
        )?;
        if vin_taken {
            return Err(DataError::DuplicateVin(vin.clone()));
        }
    }
    Ok(())
}

/// `%text%` with LIKE wildcards escaped.
fn like_pattern(text: &str) -> String {
    let mut p = String::with_capacity(text.len() + 2);
    p.push('%');
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            p.push('\\');
        }
        p.push(c);
    }
    p.push('%');
    p
}

/// Row mappers return `rusqlite::Result<Result<T>>`: the outer error is a
/// SQLite type error, the inner one an invalid enum key.
fn vehicle_from_row(r: &Row<'_>) -> rusqlite::Result<Result<Vehicle>> {
    let fuel: Option<String> = r.get(7)?;
    let fuel = match fuel.as_deref().map(Fuel::parse).transpose() {
        Ok(f) => f,
        Err(e) => return Ok(Err(e)),
    };
    Ok(Ok(Vehicle {
        id: r.get(0)?,
        plate: r.get(1)?,
        vin: r.get(2)?,
        make: r.get(3)?,
        model: r.get(4)?,
        model_year: r.get(5)?,
        engine: r.get(6)?,
        fuel,
        color: r.get(8)?,
        owner_name: r.get(9)?,
        owner_phone: r.get(10)?,
        notes: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    }))
}

fn inspection_from_row(r: &Row<'_>) -> rusqlite::Result<Result<Inspection>> {
    let status: String = r.get(10)?;
    let status = match InspectionStatus::parse(&status) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    Ok(Ok(Inspection {
        id: r.get(0)?,
        vehicle_id: r.get(1)?,
        started_at: r.get(2)?,
        finished_at: r.get(3)?,
        odometer_km_reported: r.get(4)?,
        adapter_description: r.get(5)?,
        adapter_version: r.get(6)?,
        protocol: r.get(7)?,
        vin_read_from_ecu: r.get(8)?,
        mil_on: r.get(9)?,
        status,
        notes: r.get(11)?,
        transport: r.get(12)?,
        battery_voltage: r.get(13)?,
        dtc_count_reported: r.get(14)?,
    }))
}

fn reading_from_row(r: &Row<'_>) -> rusqlite::Result<Reading> {
    Ok(Reading {
        id: r.get(0)?,
        inspection_id: r.get(1)?,
        captured_at: r.get(2)?,
        ecu_address: r.get(3)?,
        service: r.get(4)?,
        pid: r.get(5)?,
        name: r.get(6)?,
        value: r.get(7)?,
        text_value: r.get(8)?,
        unit: r.get(9)?,
        raw_hex: r.get(10)?,
    })
}

fn dtc_from_row(r: &Row<'_>) -> rusqlite::Result<Result<Dtc>> {
    let kind: String = r.get(3)?;
    let origin: String = r.get(6)?;
    let (kind, origin) = match (DtcKind::parse(&kind), DtcOrigin::parse(&origin)) {
        (Ok(k), Ok(o)) => (k, o),
        (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
    };
    Ok(Ok(Dtc {
        id: r.get(0)?,
        inspection_id: r.get(1)?,
        code: r.get(2)?,
        kind,
        ecu_address: r.get(4)?,
        description: r.get(5)?,
        origin,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database created by the first release (schema 1) with data is
    /// upgraded in place, keeping the data.
    #[test]
    fn upgrades_schema_1_with_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute_batch(
                "INSERT INTO vehicles (id, plate, created_at, updated_at)
                     VALUES (1, 'ABC1234', 0, 0);
                 INSERT INTO inspections (id, vehicle_id, started_at, protocol, mil_on)
                     VALUES (7, 1, 1000, 'CAN', 1);",
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let detail = db.inspection_detail(7).unwrap();
        assert_eq!(detail.inspection.protocol, "CAN");
        assert_eq!(detail.inspection.mil_on, Some(true));
        assert_eq!(detail.inspection.transport, "");
        assert_eq!(detail.inspection.battery_voltage, None);
        assert_eq!(detail.inspection.dtc_count_reported, None);
        assert!(detail.warnings.is_empty());
    }

    /// `km init` on a schema 3 database (mileage stage) with a vehicle and
    /// mileage evidence: upgraded, and the evidence is kept intact.
    #[test]
    fn initialize_upgrades_schema_3_keeping_vehicles_and_mileage_evidence() {
        use crate::mileage::{DistanceUnit, MileageQuantity, MileageSource};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v3.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", true).unwrap();
            for sql in MIGRATIONS.iter().take(3) {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 3).unwrap();
            conn.execute_batch(
                "INSERT INTO vehicles (id, plate, vin, created_at, updated_at)
                     VALUES (1, 'ABC1234', '9BWZZZ377VT004251', 0, 0);",
            )
            .unwrap();
            let tx = conn.transaction().unwrap();
            let id = insert_observation(
                &tx,
                &NewMileageObservation {
                    vehicle_id: 1,
                    inspection_id: None,
                    source: MileageSource::HistoricalRecord,
                    quantity: MileageQuantity::Odometer,
                    value: 85_000.0,
                    unit: DistanceUnit::Km,
                    observed_at: Some(1_700_000_000_000),
                    module: String::new(),
                    ecu_address: String::new(),
                    service: None,
                    pid: None,
                    vin: None,
                    protocol: String::new(),
                    origin: "Revisão".into(),
                    raw_response: String::new(),
                    reference: "NF 4471".into(),
                    notes: String::new(),
                },
                None,
            )
            .unwrap();
            assert_eq!(id, Some(1));
            tx.commit().unwrap();
        }

        let (db, init) = Database::initialize(&path).unwrap();
        assert_eq!(
            (init.created, init.previous_version, init.version),
            (false, 3, SCHEMA_VERSION)
        );
        assert_eq!(db.vehicle(1).unwrap().plate, "ABC1234");
        let history = db.mileage_history(1).unwrap();
        assert_eq!(history.observations.len(), 1);
        let o = &history.observations[0];
        assert!(o.evidence_intact(), "evidence hash survives the upgrade");
        assert_eq!((o.km, o.reference.as_str()), (85_000, "NF 4471"));
        assert!(db.foreign_key_problems().unwrap().is_empty());
        drop(db);

        // Running it again changes nothing.
        let (db, again) = Database::initialize(&path).unwrap();
        assert_eq!(
            (again.created, again.previous_version),
            (false, SCHEMA_VERSION)
        );
        assert_eq!(db.mileage_history(1).unwrap().observations.len(), 1);
    }

    /// A database of the previous release (schema 2) with data gets the
    /// mileage tables; nothing it had is changed.
    #[test]
    fn upgrades_schema_2_with_data_to_mileage_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2.db");
        let before: Vec<(i64, Option<u32>, String)>;
        {
            let conn = Connection::open(&path).unwrap();
            for sql in MIGRATIONS.iter().take(2) {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 2).unwrap();
            conn.execute_batch(
                "INSERT INTO vehicles (id, plate, vin, created_at, updated_at)
                     VALUES (1, 'ABC1234', '9BWZZZ377VT004251', 0, 0);
                 INSERT INTO inspections (id, vehicle_id, started_at, odometer_km_reported,
                     protocol, transport)
                     VALUES (7, 1, 1000, 98765, 'CAN', 'USB');
                 INSERT INTO inspection_readings (inspection_id, captured_at, ecu_address,
                     service, pid, name, value, unit, raw_hex)
                     VALUES (7, 1001, '7E8', 1, 166, 'Odômetro', 98765.4, 'km', '000F11F6');",
            )
            .unwrap();
            before = snapshot(&conn);
        }
        let mut db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(snapshot(&db.conn), before);
        for table in [
            "mileage_observations",
            "mileage_analyses",
            "mileage_inconsistencies",
        ] {
            let n: i64 = db
                .conn
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table} starts empty: nothing is derived on upgrade");
        }
        // Old evidence can then be imported explicitly.
        let summary = db.import_inspection_mileage(7).unwrap();
        assert_eq!(summary.inserted.len(), 2);
        drop(db);
        let db = Database::open(&path).unwrap();
        assert_eq!(db.mileage_history(1).unwrap().observations.len(), 2);
    }

    fn snapshot(conn: &Connection) -> Vec<(i64, Option<u32>, String)> {
        conn.prepare(
            "SELECT i.id, i.odometer_km_reported, r.raw_hex FROM inspections i
             JOIN inspection_readings r ON r.inspection_id = i.id ORDER BY i.id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    /// A failing statement in the middle of an import leaves nothing behind.
    #[test]
    fn failed_import_rolls_back() {
        let mut db = Database::open_in_memory().unwrap();
        db.conn
            .execute_batch(
                "INSERT INTO vehicles (id, plate, created_at, updated_at)
                     VALUES (1, 'ABC1234', 0, 0);
                 INSERT INTO inspections (id, vehicle_id, started_at, odometer_km_reported)
                     VALUES (7, 1, 1000, 500);
                 INSERT INTO inspection_readings (inspection_id, captured_at, ecu_address,
                     service, pid, name, unit, raw_hex)
                     VALUES (7, 1001, '7E8', 1, 166, 'Odômetro', 'km', '00001388');
                 CREATE TRIGGER fail_on_electronic BEFORE INSERT ON mileage_observations
                 WHEN NEW.source = 'electronic'
                 BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
            )
            .unwrap();
        assert!(matches!(
            db.import_inspection_mileage(7),
            Err(DataError::Sqlite(_))
        ));
        let n: i64 = db
            .conn
            .query_row("SELECT count(*) FROM mileage_observations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            n, 0,
            "the inspection value inserted first must be rolled back"
        );
    }
}
