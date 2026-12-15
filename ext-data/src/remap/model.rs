//! Calibration projects: the original file (ORI), its modified versions
//! (MOD), the comparisons made and an append-only history.

use serde::{Deserialize, Serialize};

use crate::model::TimestampMs;

use super::diff::{DiffKind, DiffRegion, FirmwareDiff};
use super::image::FirmwareFormat;

/// Role of a file in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileRole {
    /// Original file (as read from the ECU, before any change). One per
    /// project.
    Original,
    /// Modified file.
    Modified,
}

text_enum!(FileRole, "remap_project_files.role" {
    Original => "ori",
    Modified => "mod",
});

impl FileRole {
    /// Name shown to the user.
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Original => "ORI (original)",
            Self::Modified => "MOD (modificado)",
        }
    }
}

/// Kind of history event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RemapEventKind {
    /// Project opened.
    ProjectCreated,
    /// File added to the project.
    FileAdded,
    /// Comparison stored.
    ComparisonSaved,
    /// Technical note.
    Note,
}

text_enum!(RemapEventKind, "remap_events.kind" {
    ProjectCreated => "project_created",
    FileAdded => "file_added",
    ComparisonSaved => "comparison_saved",
    Note => "note",
});

impl RemapEventKind {
    /// Name shown to the user.
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::ProjectCreated => "Projeto criado",
            Self::FileAdded => "Arquivo adicionado",
            Self::ComparisonSaved => "Comparação gravada",
            Self::Note => "Observação",
        }
    }
}

/// Data to open a project. The vehicle may be a registered one
/// (`vehicle_id`) or only identified by plate and/or VIN: no registration is
/// required. ECU fields are what the person identified (label, tool,
/// documentation); the files are not used to infer them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewRemapProject {
    /// Project name.
    pub name: String,
    /// Registered vehicle, if any.
    pub vehicle_id: Option<i64>,
    /// Plate, when the vehicle is not registered (normalized on save).
    pub plate: String,
    /// VIN, when known (normalized on save).
    pub vin: Option<String>,
    /// Make, model and year as informed.
    pub vehicle_description: String,
    /// Engine as informed.
    pub engine: String,
    /// ECU manufacturer (e.g. Bosch).
    pub ecu_manufacturer: String,
    /// ECU model (e.g. EDC17C64).
    pub ecu_model: String,
    /// Hardware part number.
    pub ecu_hardware: String,
    /// Software / calibration number.
    pub ecu_software: String,
    /// Person responsible for the calibration.
    pub responsible: String,
    /// Technical notes.
    pub notes: String,
}

/// Stored project (never edited; corrections are notes in the history).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapProject {
    /// Row id.
    pub id: i64,
    /// When it was opened.
    pub created_at: TimestampMs,
    /// Data given when it was opened.
    pub data: NewRemapProject,
}

/// One line of the project list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapProjectSummary {
    /// The project.
    pub project: RemapProject,
    /// Plate of the registered vehicle, or the one typed.
    pub plate: String,
    /// Number of files.
    pub files: i64,
    /// Number of stored comparisons.
    pub comparisons: i64,
    /// Time of the last history event.
    pub last_event_at: TimestampMs,
}

/// File content as stored (shared by every project that uses it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapFile {
    /// Row id.
    pub id: i64,
    /// SHA-256 of the file bytes: identity in the store.
    pub sha256: String,
    /// CRC-32 of the file bytes (reference for people).
    pub crc32: u32,
    /// File size in bytes.
    pub size: u64,
    /// How the file is read.
    pub format: FirmwareFormat,
    /// Base address (binary files).
    pub base_address: u32,
    /// Data bytes after reading the format.
    pub data_bytes: u64,
    /// `(address, length)` of each segment.
    pub segments: Vec<(u32, u64)>,
    /// First time this content was imported.
    pub first_imported_at: TimestampMs,
}

/// Data given when adding a file to a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectFile {
    /// ORI or MOD.
    pub role: FileRole,
    /// File name as received (only the name, no folder).
    pub original_name: String,
    /// Format; `None` detects it from the content.
    pub format: Option<FirmwareFormat>,
    /// Base address of a binary file.
    pub base_address: u32,
    /// Short label (e.g. "Stage 1 v2").
    pub label: String,
    /// Who added it.
    pub responsible: String,
    /// Notes.
    pub notes: String,
}

/// A file of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    /// Row id of the link (used to refer to the file in a project).
    pub id: i64,
    /// Project.
    pub project_id: i64,
    /// ORI or MOD.
    pub role: FileRole,
    /// File name as received.
    pub original_name: String,
    /// Label.
    pub label: String,
    /// Who added it.
    pub responsible: String,
    /// Notes.
    pub notes: String,
    /// When it was added.
    pub added_at: TimestampMs,
    /// Stored content.
    pub file: RemapFile,
}

/// A region as stored with a comparison (excerpts in hex).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRegion {
    /// First address.
    pub start: u32,
    /// Number of bytes.
    pub len: u64,
    /// `changed`, `only_in_original` or `only_in_modified`.
    pub kind: String,
    /// First bytes of the original side, in hex.
    pub original: String,
    /// First bytes of the modified side, in hex.
    pub modified: String,
}

impl StoredRegion {
    /// Kind, parsed.
    ///
    /// # Errors
    /// [`crate::DataError::CorruptValue`] for an unknown kind.
    pub fn kind(&self) -> crate::Result<DiffKind> {
        DiffKind::parse(&self.kind)
    }
}

impl From<&DiffRegion> for StoredRegion {
    fn from(r: &DiffRegion) -> Self {
        Self {
            start: r.start,
            len: r.len,
            kind: r.kind.as_str().to_owned(),
            original: hex(&r.original),
            modified: hex(&r.modified),
        }
    }
}

/// Bytes as uppercase hex pairs separated by spaces.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A comparison between the ORI and one MOD of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapComparison {
    /// Row id.
    pub id: i64,
    /// Project.
    pub project_id: i64,
    /// Project file (ORI).
    pub original_id: i64,
    /// Project file (MOD).
    pub modified_id: i64,
    /// When it was made.
    pub compared_at: TimestampMs,
    /// Bytes with different values.
    pub changed_bytes: u64,
    /// Bytes only in the ORI.
    pub only_in_original_bytes: u64,
    /// Bytes only in the MOD.
    pub only_in_modified_bytes: u64,
    /// Total regions.
    pub region_count: u64,
    /// Regions kept (at most [`super::diff::MAX_REGIONS`]).
    pub regions: Vec<StoredRegion>,
}

impl RemapComparison {
    /// True when the files have the same bytes at the same addresses.
    #[must_use]
    pub fn is_identical(&self) -> bool {
        self.region_count == 0
    }

    pub(crate) fn from_diff(project_id: i64, ori: i64, modified: i64, d: &FirmwareDiff) -> Self {
        Self {
            id: 0,
            project_id,
            original_id: ori,
            modified_id: modified,
            compared_at: 0,
            changed_bytes: d.changed_bytes,
            only_in_original_bytes: d.only_in_original_bytes,
            only_in_modified_bytes: d.only_in_modified_bytes,
            region_count: d.region_count,
            regions: d.regions.iter().map(StoredRegion::from).collect(),
        }
    }
}

/// One entry of the project history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapEvent {
    /// Row id.
    pub id: i64,
    /// Project.
    pub project_id: i64,
    /// When.
    pub at: TimestampMs,
    /// What.
    pub kind: RemapEventKind,
    /// Who (as typed).
    pub responsible: String,
    /// Description.
    pub detail: String,
}

/// Integrity of a stored file, for [`crate::Database::verify_remap_files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFileCheck {
    /// The file.
    pub file: RemapFile,
    /// State of both copies.
    pub check: super::store::ObjectCheck,
}

/// Everything the project report shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapProjectDetail {
    /// The project.
    pub project: RemapProject,
    /// Plate of the registered vehicle, or the one typed.
    pub plate: String,
    /// Files, ORI first.
    pub files: Vec<ProjectFile>,
    /// Stored comparisons, oldest first.
    pub comparisons: Vec<RemapComparison>,
    /// History, oldest first.
    pub events: Vec<RemapEvent>,
    /// Integrity of each file (same order as `files`).
    pub integrity: Vec<StoredFileCheck>,
}
