//! SQLite database: connection setup, versioned migrations and repository API.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::error::{DataError, Result};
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
];

/// Latest schema version known by this build.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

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
    conn: Connection,
}

const VEHICLE_COLUMNS: &str = "id, plate, vin, make, model, model_year, engine, fuel, color, \
     owner_name, owner_phone, notes, created_at, updated_at";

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
        Ok(())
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

    /// Deletes a vehicle **and its whole inspection history** (cascade), e.g.
    /// to honor an LGPD erasure request.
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
        require_in_progress(&self.conn, id)?;
        let vin = update
            .vin_read_from_ecu
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        self.conn.execute(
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
        require_in_progress(&self.conn, id)?;
        self.conn.execute(
            "UPDATE inspections SET status = ?2, finished_at = ?3 WHERE id = ?1",
            params![id, status.as_str(), now_ms()],
        )?;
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

        let mut stmt = self.conn.prepare(
            "SELECT id, inspection_id, captured_at, ecu_address, service, pid, name, value,
                 text_value, unit, raw_hex
             FROM inspection_readings WHERE inspection_id = ?1
             ORDER BY captured_at, id",
        )?;
        let readings = stmt
            .query_map([id], |r| {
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
            })?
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
}
