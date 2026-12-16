//! Backup of the local database: export to a single file, import with
//! validation, and the periodic reminder.
//!
//! Calibration (remap) files live in a folder outside the database, so they
//! are not part of the exported file; [`BackupStatus::remap_files`] lets the
//! caller say so.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, MAIN_DB, OpenFlags, OptionalExtension, params};

use crate::db::{Database, SCHEMA_VERSION, invalid_database, open_error, quick_check};
use crate::error::{DataError, Result};
use crate::format::format_datetime_pt;
use crate::model::TimestampMs;

const DAY_MS: i64 = 86_400_000;
/// Longest accepted interval between reminders, in days.
pub const MAX_REMINDER_DAYS: u16 = 365;

type NoProgress = fn(rusqlite::backup::Progress);

/// When the last backup was made and whether a new one is due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupStatus {
    /// Last successful export; `None` when there was none.
    pub last_backup_at: Option<TimestampMs>,
    /// Interval of the reminder, in days; 0 turns it off.
    pub reminder_days: u16,
    /// The interval has passed since the last backup (or, without one,
    /// since the first vehicle was registered).
    pub due: bool,
    /// Calibration files recorded, whose contents are not in the backup.
    pub remap_files: i64,
}

impl BackupStatus {
    /// Reminder for the user, or `None` when no backup is due.
    #[must_use]
    pub fn reminder_pt(&self, utc_offset_minutes: i32) -> Option<String> {
        self.due.then(|| match self.last_backup_at {
            Some(at) => format!(
                "o último backup foi feito em {}",
                format_datetime_pt(at, utc_offset_minutes)
            ),
            None => "este banco ainda não tem backup".to_owned(),
        })
    }
}

/// What [`Database::import_backup`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupImport {
    /// Schema version of the imported file, before it was migrated.
    pub source_version: i64,
    /// Vehicles now in the database.
    pub vehicles: i64,
    /// Inspections now in the database.
    pub inspections: i64,
    /// Copy of the data that was replaced.
    pub previous_data: PathBuf,
}

fn refused(reason: impl Into<String>) -> DataError {
    DataError::Backup(reason.into())
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> DataError + '_ {
    move |source| DataError::Io {
        path: path.to_owned(),
        source,
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    PathBuf::from(name)
}

/// Working file created by this process, removed (with SQLite's side files)
/// when dropped.
struct Partial(PathBuf);

impl Partial {
    fn create(path: PathBuf) -> Result<Self> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io_error(&path))?;
        Ok(Self(path))
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            // Most of them do not exist: nothing to report.
            let _ = std::fs::remove_file(with_suffix(&self.0, suffix));
        }
    }
}

/// Everything in the schema: type, name, table and SQL. No name is skipped,
/// so nothing can hide behind the `sqlite_` prefix; the indexes SQLite creates
/// for constraints are the same in every database made by the migrations.
fn schema(conn: &Connection) -> rusqlite::Result<Vec<[String; 4]>> {
    conn.prepare(
        "SELECT type, name, tbl_name, COALESCE(sql, '') FROM sqlite_master
         ORDER BY type, name, tbl_name, sql",
    )?
    .query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?
    .collect()
}

impl Database {
    /// Exports the whole database to a new single file, readable by
    /// [`Database::import_backup`], and records the date for the reminder.
    /// The file only appears at `path` after it was written and checked.
    ///
    /// # Errors
    /// [`DataError::Backup`] when `path` already exists (it is never
    /// overwritten), [`DataError::Io`] and SQLite errors.
    pub fn export_backup(&self, path: impl AsRef<Path>, now: TimestampMs) -> Result<()> {
        self.write_copy(path.as_ref(), now)?;
        self.conn.execute(
            "UPDATE backup_state SET last_backup_at = ?1 WHERE id = 1",
            [now],
        )?;
        Ok(())
    }

    fn write_copy(&self, path: &Path, now: TimestampMs) -> Result<()> {
        if path.symlink_metadata().is_ok() {
            return Err(refused(format!(
                "o arquivo {} já existe; escolha outro nome",
                path.display()
            )));
        }
        let partial = Partial::create(with_suffix(path, ".partial"))?;
        self.conn
            .backup(MAIN_DB, &partial.0, None::<NoProgress>)
            .map_err(|e| open_error(&partial.0, e))?;
        {
            let copy = Connection::open(&partial.0)?;
            // Not WAL: everything must be in this one file.
            let _mode: String =
                copy.pragma_update_and_check(None, "journal_mode", "DELETE", |r| r.get(0))?;
            copy.execute(
                "UPDATE backup_state SET last_backup_at = ?1 WHERE id = 1",
                [now],
            )?;
            // Free pages may still hold erased records (owner, phone...).
            copy.execute_batch("VACUUM")?;
            let problems = quick_check(&copy)?;
            if !problems.is_empty() {
                return Err(invalid_database(&partial.0, &problems.join("; ")));
            }
        }
        // Windows only flushes handles opened for writing.
        OpenOptions::new()
            .write(true)
            .open(&partial.0)
            .and_then(|f: File| f.sync_all())
            .map_err(io_error(&partial.0))?;
        std::fs::rename(&partial.0, path).map_err(io_error(path))
    }

    /// Replaces all the data with the contents of a backup.
    ///
    /// The file is only read. It is validated and migrated in a separate
    /// copy, the current data is saved to `previous_data`, and only then is
    /// the database replaced, in a single SQLite transaction: after any error
    /// the current data is unchanged.
    ///
    /// # Errors
    /// [`DataError::InvalidDatabase`] (not an MDN Scan database, corrupted,
    /// unexpected tables), [`DataError::SchemaTooNew`], [`DataError::Backup`]
    /// (same file, `previous_data` exists), I/O and SQLite errors.
    pub fn import_backup(
        &mut self,
        source: impl AsRef<Path>,
        previous_data: impl AsRef<Path>,
        now: TimestampMs,
    ) -> Result<BackupImport> {
        let (source, previous_data) = (source.as_ref(), previous_data.as_ref());
        let resolved = source.canonicalize().map_err(io_error(source))?;
        if !resolved.is_file() {
            return Err(refused(format!("{} não é um arquivo", source.display())));
        }
        let current = self.conn.path().filter(|p| !p.is_empty());
        if current.and_then(|p| Path::new(p).canonicalize().ok()) == Some(resolved) {
            return Err(refused("o arquivo informado é o próprio banco em uso"));
        }

        let staged = Partial::create(with_suffix(previous_data, ".import"))?;
        let source_version = stage(source, &staged.0)?;

        self.write_copy(previous_data, now)?;
        self.conn.restore(MAIN_DB, &staged.0, None::<NoProgress>)?;

        let count = |sql: &str| self.conn.query_row(sql, [], |r| r.get(0));
        Ok(BackupImport {
            source_version,
            vehicles: count("SELECT COUNT(*) FROM vehicles")?,
            inspections: count("SELECT COUNT(*) FROM inspections")?,
            previous_data: previous_data.to_owned(),
        })
    }

    /// Date of the last backup and whether a new one is due at `now`.
    ///
    /// # Errors
    /// SQLite errors.
    pub fn backup_status(&self, now: TimestampMs) -> Result<BackupStatus> {
        let (last_backup_at, reminder_days): (Option<TimestampMs>, u16) = self.conn.query_row(
            "SELECT last_backup_at, reminder_days FROM backup_state WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let first_vehicle: Option<TimestampMs> = self
            .conn
            .query_row(
                "SELECT created_at FROM vehicles ORDER BY created_at LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let due = reminder_days > 0
            && first_vehicle.is_some_and(|first| {
                now.saturating_sub(last_backup_at.unwrap_or(first))
                    >= i64::from(reminder_days) * DAY_MS
            });
        let remap_files = self
            .conn
            .query_row("SELECT COUNT(*) FROM remap_files", [], |r| r.get(0))?;
        Ok(BackupStatus {
            last_backup_at,
            reminder_days,
            due,
            remap_files,
        })
    }

    /// Sets the interval of the backup reminder, in days; 0 turns it off.
    ///
    /// # Errors
    /// [`DataError::Backup`] above [`MAX_REMINDER_DAYS`], or SQLite errors.
    pub fn set_backup_reminder_days(&self, days: u16) -> Result<()> {
        if days > MAX_REMINDER_DAYS {
            return Err(refused(format!(
                "o intervalo do lembrete deve ser de 0 (desligado) a {MAX_REMINDER_DAYS} dias"
            )));
        }
        self.conn.execute(
            "UPDATE backup_state SET reminder_days = ?1 WHERE id = 1",
            params![days],
        )?;
        Ok(())
    }
}

/// Copies `source` to `staged`, validates it and migrates the copy to the
/// current schema. Returns the version found in `source`.
fn stage(source: &Path, staged: &Path) -> Result<i64> {
    // Errors must name the file the person chose, not the working copy.
    let in_source = |e: rusqlite::Error| match open_error(source, e) {
        DataError::Sqlite(e) => invalid_database(source, &e.to_string()),
        other => other,
    };
    let version = {
        let conn = Connection::open_with_flags(
            source,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(in_source)?;
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(in_source)?;
        if version > SCHEMA_VERSION {
            return Err(DataError::SchemaTooNew {
                found: version,
                supported: SCHEMA_VERSION,
            });
        }
        if version < 1 {
            return Err(invalid_database(source, "não foi criado pelo MDN Scan"));
        }
        let problems = quick_check(&conn).map_err(in_source)?;
        if !problems.is_empty() {
            return Err(invalid_database(source, &problems.join("; ")));
        }
        conn.backup(MAIN_DB, staged, None::<NoProgress>)
            .map_err(in_source)?;
        version
    };
    let (migrated, _) = Database::initialize(staged).map_err(|e| match e {
        DataError::InvalidDatabase { reason, .. } => invalid_database(source, &reason),
        DataError::Sqlite(e) => in_source(e),
        other => other,
    })?;
    // Same tables and triggers as a new database: a file of another program,
    // or one whose append-only protections were removed, is refused.
    if schema(&migrated.conn)? != schema(&Database::open_in_memory()?.conn)? {
        return Err(invalid_database(
            source,
            "as tabelas não são as que o MDN Scan cria",
        ));
    }
    // Erased records left in a file of an older version are not imported.
    migrated.conn.execute_batch("VACUUM")?;
    Ok(version)
}
