//! ECU calibration files (remap), stage 2: import, integrity, projects and
//! comparison. Read and analysis only.
//!
//! - [`image`]: strict readers of BIN, Intel HEX and S-record files.
//! - [`diff`]: byte comparison of two images by address.
//! - [`store`]: content-addressed store with a backup copy; stored files are
//!   never changed.
//! - [`model`]: projects with one original (ORI), modified files (MOD),
//!   stored comparisons and an append-only history (persistence in
//!   [`crate::Database`]).
//!
//! Out of scope, on purpose: reading or writing an ECU, correcting ECU
//! checksums (that only serves to flash modified files), and identifying
//! maps. Maps need definitions (XDF, A2L) tied to the exact software of a
//! file; no address, axis or scale is ever guessed.

pub mod diff;
pub mod image;
pub mod model;
pub mod store;

pub use diff::{DiffKind, DiffRegion, EXCERPT_BYTES, FirmwareDiff, MAX_REGIONS, compare};
pub use image::{
    FirmwareFormat, FirmwareImage, MAX_FILE_BYTES, Segment, detect_format, parse_firmware,
};
pub use model::{
    FileRole, NewProjectFile, NewRemapProject, ProjectFile, RemapComparison, RemapEvent,
    RemapEventKind, RemapFile, RemapProject, RemapProjectDetail, RemapProjectSummary,
    StoredFileCheck, StoredRegion, hex,
};
pub use store::{CopyStatus, FileStore, ObjectCheck};

pub(crate) mod db;

pub use db::default_store_dir;
