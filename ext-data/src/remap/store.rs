//! Content-addressed store of calibration files, with a backup copy.
//!
//! A file is stored under its SHA-256, twice: `objects/ab/abcd…` and
//! `backup/ab/abcd…`. The store never changes a stored file:
//!
//! - a new file is written to a temporary name, flushed to disk and then
//!   linked under its final name, which fails if the name exists, so an
//!   existing file is never replaced;
//! - an existing copy is accepted only if its content still has the expected
//!   hash; otherwise the import stops and the copy is left as found, for
//!   inspection;
//! - stored copies are marked read-only;
//! - every read checks the hash again.
//!
//! The store does not repair anything by itself: [`FileStore::check`] tells
//! which copy is intact, and restoring is a decision for the person.
//! Read-only permissions and hashes detect accidents and edits; they do not
//! stop someone with access to the folder from deleting it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::digest::sha256_hex;
use crate::error::{DataError, Result};

const PRIMARY: &str = "objects";
const BACKUP: &str = "backup";

/// State of one copy of a stored file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyStatus {
    /// Present, with the expected SHA-256.
    Intact,
    /// Not found.
    Missing,
    /// Present, but its content no longer has the expected SHA-256.
    Altered,
}

impl CopyStatus {
    /// Name shown to the user.
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Intact => "íntegra",
            Self::Missing => "ausente",
            Self::Altered => "alterada",
        }
    }
}

/// Result of [`FileStore::check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectCheck {
    /// Main copy.
    pub primary: CopyStatus,
    /// Backup copy.
    pub backup: CopyStatus,
}

impl ObjectCheck {
    /// True when both copies are intact.
    #[must_use]
    pub fn is_intact(self) -> bool {
        self.primary == CopyStatus::Intact && self.backup == CopyStatus::Intact
    }
}

/// Folder holding the calibration files.
#[derive(Debug, Clone)]
pub struct FileStore {
    root: PathBuf,
}

impl FileStore {
    /// Opens (and creates, if needed) the store at `root`.
    ///
    /// # Errors
    /// [`DataError::Io`] if the folders cannot be created.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        for dir in [PRIMARY, BACKUP] {
            let path = root.join(dir);
            fs::create_dir_all(&path).map_err(|source| DataError::Io { path, source })?;
        }
        Ok(Self { root })
    }

    /// Folder of the store.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Stores `bytes` (both copies) and returns their SHA-256. Storing the
    /// same content again only checks the copies already there.
    ///
    /// # Errors
    /// [`DataError::Io`]; [`DataError::Integrity`] if an existing copy
    /// with this name no longer has this content.
    pub fn put(&self, bytes: &[u8]) -> Result<String> {
        let sha = sha256_hex(bytes);
        for kind in [PRIMARY, BACKUP] {
            self.put_copy(kind, &sha, bytes)?;
        }
        Ok(sha)
    }

    /// Content stored under `sha256`, after checking the hash of the main
    /// copy.
    ///
    /// # Errors
    /// [`DataError::Integrity`] if the copy is missing or altered (the
    /// message says whether the backup is intact); [`DataError::Io`].
    pub fn get(&self, sha256: &str) -> Result<Vec<u8>> {
        let path = self.path(PRIMARY, sha256)?;
        match fs::read(&path) {
            Ok(bytes) if sha256_hex(&bytes) == sha256 => Ok(bytes),
            Ok(_) => Err(self.damaged(sha256, CopyStatus::Altered)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(self.damaged(sha256, CopyStatus::Missing))
            }
            Err(source) => Err(DataError::Io { path, source }),
        }
    }

    /// State of both copies of `sha256`.
    ///
    /// # Errors
    /// [`DataError::Integrity`] if `sha256` is not a SHA-256 in hex;
    /// [`DataError::Io`] for errors other than a missing file.
    pub fn check(&self, sha256: &str) -> Result<ObjectCheck> {
        Ok(ObjectCheck {
            primary: self.copy_status(PRIMARY, sha256)?,
            backup: self.copy_status(BACKUP, sha256)?,
        })
    }

    fn damaged(&self, sha256: &str, primary: CopyStatus) -> DataError {
        let backup = self
            .copy_status(BACKUP, sha256)
            .unwrap_or(CopyStatus::Missing);
        DataError::Integrity(format!(
            "a cópia principal do arquivo {sha256} está {}; a cópia de backup está {}",
            primary.label_pt(),
            backup.label_pt()
        ))
    }

    fn copy_status(&self, kind: &str, sha256: &str) -> Result<CopyStatus> {
        let path = self.path(kind, sha256)?;
        match fs::read(&path) {
            Ok(bytes) if sha256_hex(&bytes) == sha256 => Ok(CopyStatus::Intact),
            Ok(_) => Ok(CopyStatus::Altered),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(CopyStatus::Missing),
            Err(source) => Err(DataError::Io { path, source }),
        }
    }

    /// `<root>/<kind>/<first two digits>/<sha256>`. Only a well-formed hash
    /// becomes a path, so a value read from the database cannot point
    /// outside the store.
    fn path(&self, kind: &str, sha256: &str) -> Result<PathBuf> {
        let valid = sha256.len() == 64
            && sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let Some(prefix) = sha256.get(..2).filter(|_| valid) else {
            return Err(DataError::Integrity(format!(
                "identificador de arquivo inválido: {sha256:?}"
            )));
        };
        Ok(self.root.join(kind).join(prefix).join(sha256))
    }

    fn put_copy(&self, kind: &str, sha: &str, bytes: &[u8]) -> Result<()> {
        let path = self.path(kind, sha)?;
        match self.copy_status(kind, sha)? {
            CopyStatus::Intact => return Ok(()),
            CopyStatus::Altered => {
                return Err(DataError::Integrity(format!(
                    "já existe uma cópia de {sha} em {} com outro conteúdo; ela não foi \
                     substituída",
                    path.display()
                )));
            }
            CopyStatus::Missing => {}
        }
        let io = |path: &Path| {
            let path = path.to_owned();
            move |source| DataError::Io { path, source }
        };
        let dir = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(dir).map_err(io(dir))?;
        let tmp = dir.join(format!(".{sha}.{}.tmp", std::process::id()));
        let linked = write_synced(&tmp, bytes).and_then(|()| {
            // A hard link fails if the name exists: never replaces a file.
            fs::hard_link(&tmp, &path)
        });
        // The temporary name is removed whether the link worked or not (it
        // is still writable here, so Windows lets it be deleted).
        let _ = fs::remove_file(&tmp);
        linked.map_err(io(&path))?;
        set_read_only(&path).map_err(io(&path))?;
        sync_dir(dir);
        Ok(())
    }
}

/// Writes `bytes` to a new file and flushes it to disk.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn set_read_only(path: &Path) -> std::io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions)
}

/// Flushes the directory entry of a new file (POSIX); best effort.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}
