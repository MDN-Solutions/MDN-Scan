//! Byte comparison of two calibration images, by address.
//!
//! Comparing by address (not by file offset) is what makes an Intel HEX file
//! and a BIN file of the same flash comparable, and it keeps a region that
//! exists in only one file apart from a changed region.

use super::image::{FirmwareImage, Segment};

/// Bytes of each side kept as an excerpt of a region (enough to recognise a
/// changed value; the full content is in the stored files).
pub const EXCERPT_BYTES: usize = 16;

/// Most regions kept in a [`FirmwareDiff`]; the totals still count all.
pub const MAX_REGIONS: usize = 10_000;

/// What happened to a range of addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffKind {
    /// Present in both files, with different bytes.
    Changed,
    /// Present only in the original file.
    OnlyInOriginal,
    /// Present only in the modified file.
    OnlyInModified,
}

text_enum!(DiffKind, "remap_comparisons.regions" {
    Changed => "changed",
    OnlyInOriginal => "only_in_original",
    OnlyInModified => "only_in_modified",
});

impl DiffKind {
    /// Name shown to the user.
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Changed => "Alterado",
            Self::OnlyInOriginal => "Só no original",
            Self::OnlyInModified => "Só no modificado",
        }
    }
}

/// Contiguous addresses with the same [`DiffKind`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRegion {
    /// First address.
    pub start: u32,
    /// Number of bytes.
    pub len: u64,
    /// Kind of difference.
    pub kind: DiffKind,
    /// First bytes of the original side (empty when absent).
    pub original: Vec<u8>,
    /// First bytes of the modified side (empty when absent).
    pub modified: Vec<u8>,
}

/// Result of [`compare`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FirmwareDiff {
    /// Regions in address order (at most [`MAX_REGIONS`]).
    pub regions: Vec<DiffRegion>,
    /// Total number of regions (may exceed `regions.len()`).
    pub region_count: u64,
    /// Bytes present in both files with different values.
    pub changed_bytes: u64,
    /// Bytes present only in the original.
    pub only_in_original_bytes: u64,
    /// Bytes present only in the modified file.
    pub only_in_modified_bytes: u64,
}

impl FirmwareDiff {
    /// True when both images have the same bytes at the same addresses.
    #[must_use]
    pub fn is_identical(&self) -> bool {
        self.region_count == 0
    }

    /// True when some regions were left out of `regions`.
    #[must_use]
    pub fn is_truncated(&self) -> bool {
        self.region_count > self.regions.len() as u64
    }
}

/// Compares `original` and `modified` address by address.
#[must_use]
pub fn compare(original: &FirmwareImage, modified: &FirmwareImage) -> FirmwareDiff {
    let mut out = Builder::default();
    // Intervals come in address order, so the cursors only move forward.
    let mut a = Cursor::new(&original.segments);
    let mut b = Cursor::new(&modified.segments);
    for (start, end) in union(&original.segments, &modified.segments) {
        // Walk the interval in steps where neither side starts or stops.
        let mut address = start;
        while address < end {
            let next = a.next_change(address).min(b.next_change(address)).min(end);
            match (a.slice(address, next), b.slice(address, next)) {
                (Some(x), Some(y)) => out.both(address, x, y),
                (Some(x), None) => out.one(address, DiffKind::OnlyInOriginal, x),
                (None, Some(y)) => out.one(address, DiffKind::OnlyInModified, y),
                (None, None) => out.close(),
            }
            address = next;
        }
        out.close();
    }
    out.finish()
}

/// Sorted, merged `[start, end)` intervals covered by either side.
fn union(a: &[Segment], b: &[Segment]) -> Vec<(u64, u64)> {
    let mut all: Vec<(u64, u64)> = a
        .iter()
        .chain(b)
        .map(|s| (u64::from(s.address), s.end()))
        .collect();
    all.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (start, end) in all {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// Position in the sorted segments of one image.
struct Cursor<'a> {
    segments: &'a [Segment],
    index: usize,
}

impl<'a> Cursor<'a> {
    fn new(segments: &'a [Segment]) -> Self {
        Self { segments, index: 0 }
    }

    /// Segment containing `address` or the next one after it.
    fn seek(&mut self, address: u64) -> Option<&'a Segment> {
        while let Some(s) = self.segments.get(self.index) {
            if s.end() > address {
                return Some(s);
            }
            self.index += 1;
        }
        None
    }

    /// Next address where this side starts or stops having data.
    fn next_change(&mut self, address: u64) -> u64 {
        match self.seek(address) {
            Some(s) if u64::from(s.address) <= address => s.end(),
            Some(s) => u64::from(s.address),
            None => u64::MAX,
        }
    }

    /// Bytes of `[from, to)`, if this side has data there (the caller only
    /// asks for ranges that do not cross a segment boundary).
    fn slice(&mut self, from: u64, to: u64) -> Option<&'a [u8]> {
        let s = self.seek(from)?;
        let start = from.checked_sub(u64::from(s.address))?;
        let start = usize::try_from(start).ok()?;
        let end = usize::try_from(to - from).ok()?.checked_add(start)?;
        s.data.get(start..end)
    }
}

/// Accumulates regions.
#[derive(Default)]
struct Builder {
    diff: FirmwareDiff,
    open: Option<DiffRegion>,
}

impl Builder {
    fn both(&mut self, address: u64, x: &[u8], y: &[u8]) {
        for (offset, (&a, &b)) in (0u64..).zip(x.iter().zip(y)) {
            if a == b {
                self.close();
            } else {
                self.push(address + offset, DiffKind::Changed, Some(a), Some(b));
            }
        }
    }

    fn one(&mut self, address: u64, kind: DiffKind, bytes: &[u8]) {
        for (offset, &byte) in (0u64..).zip(bytes) {
            let (a, b) = match kind {
                DiffKind::OnlyInOriginal => (Some(byte), None),
                _ => (None, Some(byte)),
            };
            self.push(address + offset, kind, a, b);
        }
    }

    fn push(&mut self, address: u64, kind: DiffKind, a: Option<u8>, b: Option<u8>) {
        match &mut self.diff {
            d if kind == DiffKind::Changed => d.changed_bytes += 1,
            d if kind == DiffKind::OnlyInOriginal => d.only_in_original_bytes += 1,
            d => d.only_in_modified_bytes += 1,
        }
        if let Some(region) = &mut self.open
            && region.kind == kind
            && u64::from(region.start) + region.len == address
        {
            region.len += 1;
            extend_excerpt(&mut region.original, a);
            extend_excerpt(&mut region.modified, b);
            return;
        }
        self.close();
        // Addresses come from segments, which are below 2^32.
        let Ok(start) = u32::try_from(address) else {
            return;
        };
        let mut region = DiffRegion {
            start,
            len: 1,
            kind,
            original: Vec::new(),
            modified: Vec::new(),
        };
        extend_excerpt(&mut region.original, a);
        extend_excerpt(&mut region.modified, b);
        self.open = Some(region);
    }

    fn close(&mut self) {
        if let Some(region) = self.open.take() {
            self.diff.region_count += 1;
            if self.diff.regions.len() < MAX_REGIONS {
                self.diff.regions.push(region);
            }
        }
    }

    fn finish(mut self) -> FirmwareDiff {
        self.close();
        self.diff
    }
}

fn extend_excerpt(excerpt: &mut Vec<u8>, byte: Option<u8>) {
    if let Some(byte) = byte
        && excerpt.len() < EXCERPT_BYTES
    {
        excerpt.push(byte);
    }
}
