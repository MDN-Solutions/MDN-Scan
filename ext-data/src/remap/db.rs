//! Persistence of calibration projects (migration 4).
//!
//! Every operation that writes runs in one transaction together with its
//! history event, so a project never has an event without the change or the
//! other way round. Rows are never updated (SQLite triggers enforce it).

use std::path::Path;

use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::db::{Database, from_json, now_ms, to_json};
use crate::digest::crc32;
use crate::error::{DataError, Result};
use crate::validate::{normalize_optional_vin, normalize_plate};

use super::diff::compare;
use super::image::{FirmwareFormat, FirmwareImage, parse_firmware};
use super::model::{
    FileRole, NewProjectFile, NewRemapProject, ProjectFile, RemapComparison, RemapEvent,
    RemapEventKind, RemapFile, RemapProject, RemapProjectDetail, RemapProjectSummary,
    StoredFileCheck, StoredRegion,
};
use super::store::FileStore;

/// Longest free-text field accepted (names, notes).
const MAX_TEXT: usize = 4000;

const PROJECT_COLUMNS: &str = "p.id, p.created_at, p.name, p.vehicle_id, p.plate, p.vin, \
     p.vehicle_description, p.engine, p.ecu_manufacturer, p.ecu_model, p.ecu_hardware, \
     p.ecu_software, p.responsible, p.notes";

const FILE_COLUMNS: &str = "f.id, f.sha256, f.crc32, f.size, f.format, f.base_address, \
     f.data_bytes, f.segments, f.first_imported_at";

const COMPARISON_COLUMNS: &str = "id, project_id, original_id, modified_id, compared_at, \
     changed_bytes, only_in_original_bytes, only_in_modified_bytes, region_count, regions";

impl Database {
    /// Opens a calibration project (and its first history event).
    ///
    /// # Errors
    /// [`DataError::InvalidRemap`] (empty name, text too long, vehicle not
    /// found), [`DataError::InvalidPlate`], [`DataError::InvalidVin`],
    /// SQLite errors.
    pub fn create_remap_project(&mut self, input: &NewRemapProject) -> Result<RemapProject> {
        let data = self.normalized_project(input)?;
        let created_at = now_ms();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO remap_projects (name, vehicle_id, plate, vin, vehicle_description, \
             engine, ecu_manufacturer, ecu_model, ecu_hardware, ecu_software, responsible, \
             notes, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                data.name,
                data.vehicle_id,
                data.plate,
                data.vin,
                data.vehicle_description,
                data.engine,
                data.ecu_manufacturer,
                data.ecu_model,
                data.ecu_hardware,
                data.ecu_software,
                data.responsible,
                data.notes,
                created_at
            ],
        )?;
        let id = tx.last_insert_rowid();
        add_event(
            &tx,
            id,
            RemapEventKind::ProjectCreated,
            &data.responsible,
            &format!("Projeto \"{}\" criado.", data.name),
        )?;
        tx.commit()?;
        Ok(RemapProject {
            id,
            created_at,
            data,
        })
    }

    fn normalized_project(&self, input: &NewRemapProject) -> Result<NewRemapProject> {
        let mut data = input.clone();
        for field in [
            &mut data.name,
            &mut data.vehicle_description,
            &mut data.engine,
            &mut data.ecu_manufacturer,
            &mut data.ecu_model,
            &mut data.ecu_hardware,
            &mut data.ecu_software,
            &mut data.responsible,
            &mut data.notes,
        ] {
            *field = checked_text(field)?;
        }
        if data.name.is_empty() {
            return Err(refused("o projeto precisa de um nome"));
        }
        if let Some(vehicle_id) = data.vehicle_id {
            // A registered vehicle carries its own plate and VIN.
            let vehicle = self.vehicle(vehicle_id).map_err(|e| match e {
                DataError::NotFound { .. } => {
                    refused(&format!("o veículo nº {vehicle_id} não está cadastrado"))
                }
                other => other,
            })?;
            data.plate = vehicle.plate;
            data.vin = vehicle.vin;
        } else {
            data.plate = match data.plate.trim() {
                "" => String::new(),
                plate => normalize_plate(plate)?,
            };
            data.vin = normalize_optional_vin(data.vin.as_deref())?;
        }
        Ok(data)
    }

    /// Project by id.
    ///
    /// # Errors
    /// [`DataError::NotFound`], SQLite errors.
    pub fn remap_project(&self, id: i64) -> Result<RemapProject> {
        self.conn
            .query_row(
                &format!("SELECT {PROJECT_COLUMNS} FROM remap_projects p WHERE p.id = ?1"),
                [id],
                project_from_row,
            )
            .optional()?
            .ok_or(DataError::NotFound {
                entity: "remap_project",
                id,
            })?
    }

    /// Every project, most recent activity first (the history of analysed
    /// vehicles and ECUs).
    ///
    /// # Errors
    /// SQLite errors, [`DataError::CorruptValue`].
    pub fn remap_projects(&self) -> Result<Vec<RemapProjectSummary>> {
        let sql = format!(
            "SELECT {PROJECT_COLUMNS}, \
               coalesce(v.plate, p.plate), \
               (SELECT count(*) FROM remap_project_files WHERE project_id = p.id), \
               (SELECT count(*) FROM remap_comparisons WHERE project_id = p.id), \
               (SELECT max(at) FROM remap_events WHERE project_id = p.id) AS last \
             FROM remap_projects p LEFT JOIN vehicles v ON v.id = p.vehicle_id \
             ORDER BY last DESC, p.id DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(project_from_row(row)?.map(|project| RemapProjectSummary {
                project,
                plate: row.get(14).unwrap_or_default(),
                files: row.get(15).unwrap_or_default(),
                comparisons: row.get(16).unwrap_or_default(),
                last_event_at: row.get::<_, Option<i64>>(17).ok().flatten().unwrap_or(0),
            }))
        })?;
        rows.map(|r| r?).collect()
    }

    /// Reads `bytes` as a calibration file, stores them (both copies) and
    /// adds the file to the project. The original bytes are kept exactly as
    /// received; the same content imported again is stored once.
    ///
    /// # Errors
    /// [`DataError::InvalidFirmware`] (file rejected by its reader),
    /// [`DataError::InvalidRemap`] (second ORI, file already in the project,
    /// text too long), [`DataError::Integrity`], [`DataError::Io`], SQLite.
    pub fn add_remap_file(
        &mut self,
        project_id: i64,
        store: &FileStore,
        bytes: &[u8],
        input: &NewProjectFile,
    ) -> Result<ProjectFile> {
        self.remap_project(project_id)?;
        let image = parse_firmware(bytes, input.format, input.base_address)?;
        let base_address = match image.format {
            FirmwareFormat::Binary => input.base_address,
            _ => 0,
        };
        let name = file_name_only(&input.original_name);
        let label = checked_text(&input.label)?;
        let responsible = checked_text(&input.responsible)?;
        let notes = checked_text(&input.notes)?;
        // Into the store first: if the database step fails, the stored copy
        // is only an unused file, never a row pointing to nothing.
        let sha256 = store.put(bytes)?;
        let now = now_ms();

        let tx = self.conn.transaction()?;
        let file_id = upsert_file(&tx, &sha256, bytes, &image, base_address, now)?;
        refuse_duplicate(&tx, project_id, file_id, input.role)?;
        tx.execute(
            "INSERT INTO remap_project_files (project_id, file_id, role, original_name, label, \
             responsible, notes, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                project_id,
                file_id,
                input.role.as_str(),
                name,
                label,
                responsible,
                notes,
                now
            ],
        )?;
        let link_id = tx.last_insert_rowid();
        add_event(
            &tx,
            project_id,
            RemapEventKind::FileAdded,
            &responsible,
            &format!(
                "{} adicionado: arquivo nº {link_id} \"{name}\" ({}, {} bytes, SHA-256 {sha256}).",
                input.role.label_pt(),
                image.format.label_pt(),
                bytes.len()
            ),
        )?;
        tx.commit()?;
        self.project_file(link_id)
    }

    /// A file of a project, by the id of its link.
    ///
    /// # Errors
    /// [`DataError::NotFound`], SQLite errors.
    pub fn project_file(&self, id: i64) -> Result<ProjectFile> {
        self.query_project_files("l.id = ?1", id)?
            .into_iter()
            .next()
            .ok_or(DataError::NotFound {
                entity: "remap_project_file",
                id,
            })
    }

    /// Files of a project: the ORI first, then the MODs in the order added.
    ///
    /// # Errors
    /// SQLite errors, [`DataError::CorruptValue`].
    pub fn project_files(&self, project_id: i64) -> Result<Vec<ProjectFile>> {
        self.query_project_files("l.project_id = ?1", project_id)
    }

    fn query_project_files(&self, filter: &str, value: i64) -> Result<Vec<ProjectFile>> {
        let sql = format!(
            "SELECT l.id, l.project_id, l.role, l.original_name, l.label, l.responsible, \
             l.notes, l.added_at, {FILE_COLUMNS} \
             FROM remap_project_files l JOIN remap_files f ON f.id = l.file_id \
             WHERE {filter} ORDER BY l.role = 'mod', l.id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([value], project_file_from_row)?;
        rows.map(|r| r?).collect()
    }

    /// Reads a project file back from the store (hash checked) and parses it
    /// as it was imported.
    ///
    /// # Errors
    /// [`DataError::Integrity`], [`DataError::Io`],
    /// [`DataError::InvalidFirmware`].
    pub fn load_project_image(store: &FileStore, file: &ProjectFile) -> Result<FirmwareImage> {
        let bytes = store.get(&file.file.sha256)?;
        parse_firmware(&bytes, Some(file.file.format), file.file.base_address)
    }

    /// Compares the project's ORI with the MOD `modified_id` and stores the
    /// result (and its history event).
    ///
    /// # Errors
    /// [`DataError::InvalidRemap`] (no ORI, file not a MOD of this project),
    /// [`DataError::Integrity`] (a stored copy changed), SQLite errors.
    pub fn compare_remap_files(
        &mut self,
        project_id: i64,
        modified_id: i64,
        store: &FileStore,
        responsible: &str,
    ) -> Result<RemapComparison> {
        let files = self.project_files(project_id)?;
        let original = files
            .iter()
            .find(|f| f.role == FileRole::Original)
            .ok_or_else(|| refused("o projeto ainda não tem o arquivo original (ORI)"))?;
        let modified = files
            .iter()
            .find(|f| f.id == modified_id && f.role == FileRole::Modified)
            .ok_or_else(|| {
                refused(&format!(
                    "o arquivo nº {modified_id} não é um MOD do projeto nº {project_id}"
                ))
            })?;
        let diff = compare(
            &Self::load_project_image(store, original)?,
            &Self::load_project_image(store, modified)?,
        );
        let mut comparison =
            RemapComparison::from_diff(project_id, original.id, modified.id, &diff);
        comparison.compared_at = now_ms();
        let responsible = checked_text(responsible)?;

        let tx = self.conn.transaction()?;
        comparison.id = insert_comparison(&tx, &comparison)?;
        add_event(
            &tx,
            project_id,
            RemapEventKind::ComparisonSaved,
            &responsible,
            &comparison_summary(&comparison),
        )?;
        tx.commit()?;
        Ok(comparison)
    }

    /// Stored comparisons of a project, oldest first.
    ///
    /// # Errors
    /// SQLite errors, [`DataError::CorruptValue`].
    pub fn remap_comparisons(&self, project_id: i64) -> Result<Vec<RemapComparison>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COMPARISON_COLUMNS} FROM remap_comparisons WHERE project_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map([project_id], comparison_from_row)?;
        rows.map(|r| r?).collect()
    }

    /// Adds a technical note to the history (the only way to correct or
    /// complement a project: nothing is edited).
    ///
    /// # Errors
    /// [`DataError::InvalidRemap`] (empty or too long), SQLite errors.
    pub fn add_remap_note(&mut self, project_id: i64, responsible: &str, text: &str) -> Result<()> {
        self.remap_project(project_id)?;
        let text = checked_text(text)?;
        if text.is_empty() {
            return Err(refused("a observação está vazia"));
        }
        let responsible = checked_text(responsible)?;
        let tx = self.conn.transaction()?;
        add_event(&tx, project_id, RemapEventKind::Note, &responsible, &text)?;
        tx.commit()?;
        Ok(())
    }

    /// History of a project, oldest first.
    ///
    /// # Errors
    /// SQLite errors, [`DataError::CorruptValue`].
    pub fn remap_events(&self, project_id: i64) -> Result<Vec<RemapEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project_id, at, kind, responsible, detail FROM remap_events \
             WHERE project_id = ?1 ORDER BY at, id",
        )?;
        let rows = stmt.query_map([project_id], |row| {
            Ok(
                RemapEventKind::parse(&row.get::<_, String>(3)?).map(|kind| RemapEvent {
                    id: row.get(0).unwrap_or_default(),
                    project_id: row.get(1).unwrap_or_default(),
                    at: row.get(2).unwrap_or_default(),
                    kind,
                    responsible: row.get(4).unwrap_or_default(),
                    detail: row.get(5).unwrap_or_default(),
                }),
            )
        })?;
        rows.map(|r| r?).collect()
    }

    /// Checks both stored copies of every file in the database (or only of
    /// one project).
    ///
    /// # Errors
    /// SQLite errors, [`DataError::Io`].
    pub fn verify_remap_files(
        &self,
        store: &FileStore,
        project_id: Option<i64>,
    ) -> Result<Vec<StoredFileCheck>> {
        let sql = format!(
            "SELECT {FILE_COLUMNS} FROM remap_files f WHERE ?1 IS NULL OR f.id IN \
             (SELECT file_id FROM remap_project_files WHERE project_id = ?1) ORDER BY f.id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([project_id], |row| file_from_row(row, 0))?;
        let files: Vec<RemapFile> = rows.map(|r| r?).collect::<Result<_>>()?;
        files
            .into_iter()
            .map(|file| {
                let check = store.check(&file.sha256)?;
                Ok(StoredFileCheck { file, check })
            })
            .collect()
    }

    /// Everything the project report shows, including a fresh integrity
    /// check of its files.
    ///
    /// # Errors
    /// As the functions it calls.
    pub fn remap_project_detail(
        &self,
        project_id: i64,
        store: &FileStore,
    ) -> Result<RemapProjectDetail> {
        let project = self.remap_project(project_id)?;
        let plate = match project.data.vehicle_id {
            Some(id) => self.vehicle(id)?.plate,
            None => project.data.plate.clone(),
        };
        let files = self.project_files(project_id)?;
        let integrity = files
            .iter()
            .map(|f| {
                Ok(StoredFileCheck {
                    file: f.file.clone(),
                    check: store.check(&f.file.sha256)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(RemapProjectDetail {
            project,
            plate,
            files,
            comparisons: self.remap_comparisons(project_id)?,
            events: self.remap_events(project_id)?,
            integrity,
        })
    }
}

// ------------------------------------------------------------ helpers --

fn refused(reason: &str) -> DataError {
    DataError::InvalidRemap(reason.to_owned())
}

/// Trimmed text, refused when longer than [`MAX_TEXT`] characters.
fn checked_text(text: &str) -> Result<String> {
    let text = text.trim();
    if text.chars().count() > MAX_TEXT {
        return Err(refused(&format!("texto com mais de {MAX_TEXT} caracteres")));
    }
    Ok(text.to_owned())
}

/// Only the last component of a path: the folder of the person's computer
/// is not stored.
fn file_name_only(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(255)
        .collect()
}

fn add_event(
    tx: &Transaction<'_>,
    project_id: i64,
    kind: RemapEventKind,
    responsible: &str,
    detail: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO remap_events (project_id, at, kind, responsible, detail) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![project_id, now_ms(), kind.as_str(), responsible, detail],
    )?;
    Ok(())
}

/// Row of `remap_files` for this content and reading, inserted if new.
fn upsert_file(
    tx: &Transaction<'_>,
    sha256: &str,
    bytes: &[u8],
    image: &FirmwareImage,
    base_address: u32,
    now: i64,
) -> Result<i64> {
    let format = image.format.as_str();
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM remap_files WHERE sha256 = ?1 AND format = ?2 AND base_address = ?3",
            params![sha256, format, base_address],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO remap_files (sha256, crc32, size, format, base_address, data_bytes, \
         segments, first_imported_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            sha256,
            crc32(bytes),
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            format,
            base_address,
            i64::try_from(image.data_len()).unwrap_or(i64::MAX),
            to_json(&image.layout())?,
            now
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn refuse_duplicate(
    tx: &Transaction<'_>,
    project_id: i64,
    file_id: i64,
    role: FileRole,
) -> Result<()> {
    let existing: Option<(i64, String)> = tx
        .query_row(
            "SELECT id, role FROM remap_project_files WHERE project_id = ?1 \
             AND (file_id = ?2 OR (role = 'ori' AND ?3 = 'ori'))",
            params![project_id, file_id, role.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match existing {
        None => Ok(()),
        Some((id, existing_role)) if existing_role == "ori" && role == FileRole::Original => {
            Err(refused(&format!(
                "o projeto já tem um arquivo original (nº {id}); o ORI não é substituído. \
                 Abra outro projeto se o original estiver errado"
            )))
        }
        Some((id, _)) => Err(refused(&format!(
            "este mesmo arquivo já está no projeto (nº {id})"
        ))),
    }
}

fn insert_comparison(tx: &Transaction<'_>, c: &RemapComparison) -> Result<i64> {
    let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    tx.execute(
        "INSERT INTO remap_comparisons (project_id, original_id, modified_id, compared_at, \
         changed_bytes, only_in_original_bytes, only_in_modified_bytes, region_count, regions) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            c.project_id,
            c.original_id,
            c.modified_id,
            c.compared_at,
            count(c.changed_bytes),
            count(c.only_in_original_bytes),
            count(c.only_in_modified_bytes),
            count(c.region_count),
            to_json(&c.regions)?
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn comparison_summary(c: &RemapComparison) -> String {
    if c.is_identical() {
        return format!(
            "Comparação nº {}: MOD nº {} idêntico ao ORI nº {}.",
            c.id, c.modified_id, c.original_id
        );
    }
    format!(
        "Comparação nº {}: ORI nº {} × MOD nº {}: {} região(ões), {} byte(s) alterado(s), {} só \
         no ORI, {} só no MOD.",
        c.id,
        c.original_id,
        c.modified_id,
        c.region_count,
        c.changed_bytes,
        c.only_in_original_bytes,
        c.only_in_modified_bytes
    )
}

// ------------------------------------------------------------- rows --

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Result<RemapProject>> {
    Ok(Ok(RemapProject {
        id: row.get(0)?,
        created_at: row.get(1)?,
        data: NewRemapProject {
            name: row.get(2)?,
            vehicle_id: row.get(3)?,
            plate: row.get(4)?,
            vin: row.get(5)?,
            vehicle_description: row.get(6)?,
            engine: row.get(7)?,
            ecu_manufacturer: row.get(8)?,
            ecu_model: row.get(9)?,
            ecu_hardware: row.get(10)?,
            ecu_software: row.get(11)?,
            responsible: row.get(12)?,
            notes: row.get(13)?,
        },
    }))
}

/// `remap_files` columns ([`FILE_COLUMNS`]) starting at `first`.
fn file_from_row(row: &Row<'_>, first: usize) -> rusqlite::Result<Result<RemapFile>> {
    let int = |i: usize| row.get::<_, i64>(first + i);
    let format: String = row.get(first + 4)?;
    let segments: String = row.get(first + 7)?;
    let file = (|| {
        Ok(RemapFile {
            id: int(0)?,
            sha256: row.get(first + 1)?,
            crc32: u32::try_from(int(2)?).unwrap_or_default(),
            size: u64::try_from(int(3)?).unwrap_or_default(),
            format: FirmwareFormat::parse(&format)?,
            base_address: u32::try_from(int(5)?).unwrap_or_default(),
            data_bytes: u64::try_from(int(6)?).unwrap_or_default(),
            segments: from_json("remap_files.segments", &segments)?,
            first_imported_at: int(8)?,
        })
    })();
    Ok(file)
}

fn project_file_from_row(row: &Row<'_>) -> rusqlite::Result<Result<ProjectFile>> {
    let role: String = row.get(2)?;
    let file = file_from_row(row, 8)?;
    Ok((|| {
        Ok(ProjectFile {
            id: row.get(0)?,
            project_id: row.get(1)?,
            role: FileRole::parse(&role)?,
            original_name: row.get(3)?,
            label: row.get(4)?,
            responsible: row.get(5)?,
            notes: row.get(6)?,
            added_at: row.get(7)?,
            file: file?,
        })
    })())
}

fn comparison_from_row(row: &Row<'_>) -> rusqlite::Result<Result<RemapComparison>> {
    let count = |i: usize| -> rusqlite::Result<u64> {
        Ok(u64::try_from(row.get::<_, i64>(i)?).unwrap_or_default())
    };
    let regions: String = row.get(9)?;
    Ok(Ok(RemapComparison {
        id: row.get(0)?,
        project_id: row.get(1)?,
        original_id: row.get(2)?,
        modified_id: row.get(3)?,
        compared_at: row.get(4)?,
        changed_bytes: count(5)?,
        only_in_original_bytes: count(6)?,
        only_in_modified_bytes: count(7)?,
        region_count: count(8)?,
        regions: match from_json::<Vec<StoredRegion>>("remap_comparisons.regions", &regions) {
            Ok(r) => r,
            Err(e) => return Ok(Err(e)),
        },
    }))
}

/// Default store folder for a database file: `<name>-arquivos-ecu` next to it.
#[must_use]
pub fn default_store_dir(db_path: &Path) -> std::path::PathBuf {
    let stem = db_path
        .file_stem()
        .map_or_else(|| "mdn-scan".into(), |s| s.to_string_lossy());
    db_path.with_file_name(format!("{stem}-arquivos-ecu"))
}
