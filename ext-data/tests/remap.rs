//! ECU calibration files (remap, stage 2): readers, comparison, store and
//! projects. Fixed vectors were computed independently (Python) so the
//! readers are not checked only against the test's own writers.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;

use ext_data::remap::{
    CopyStatus, DiffKind, EXCERPT_BYTES, FileRole, FileStore, FirmwareFormat, FirmwareImage,
    MAX_FILE_BYTES, MAX_REGIONS, NewProjectFile, NewRemapProject, RemapEventKind, Segment, compare,
    detect_format, parse_firmware,
};
use ext_data::{DataError, Database, VehicleInput, crc32, sha256_hex};

// ------------------------------------------------------------- vectors --

/// 0x08000000: DE AD BE EF 01 02 (two records), start 0x08000101.
const HEX: &str = ":020000040800F2\n:04000000DEADBEEFC4\n:020004000102F7\n\
                   :0400000508000101ED\n:00000001FF\n";
/// Same data as [`HEX`], with a header and a count record.
const SREC: &str = "S00600004D444E1A\nS30908000000DEADBEEFB6\nS307080000040102E9\n\
                    S5030002FA\nS70508000101F0\n";
const DATA: [u8; 6] = [0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02];

fn parse(text: &str) -> ext_data::Result<FirmwareImage> {
    parse_firmware(text.as_bytes(), None, 0)
}

fn reason(result: ext_data::Result<FirmwareImage>) -> String {
    match result {
        Err(DataError::InvalidFirmware(reason)) => reason,
        other => panic!("expected InvalidFirmware, got {other:?}"),
    }
}

// --------------------------------------------------------- Intel HEX --

#[test]
fn intel_hex_with_extended_linear_address() {
    let image = parse(HEX).unwrap();
    assert_eq!(image.format, FirmwareFormat::IntelHex);
    assert_eq!(
        image.segments,
        vec![Segment {
            address: 0x0800_0000,
            data: DATA.to_vec()
        }]
    );
    assert_eq!(image.start_address, Some(0x0800_0101));
    // CRLF line ends and surrounding blank lines are accepted.
    let crlf = format!("\r\n{}\r\n", HEX.replace('\n', "\r\n"));
    assert_eq!(parse(&crlf).unwrap().segments, image.segments);
}

#[test]
fn intel_hex_extended_segment_address() {
    // Segment 0x1000 -> base 0x10000; data at offset 0x0010.
    let image = parse(":020000021000EC\n:02001000AABB89\n:00000001FF\n").unwrap();
    assert_eq!(image.layout(), vec![(0x1_0010, 2)]);
}

#[test]
fn intel_hex_rejections() {
    let cases = [
        (":04000000DEADBEEFC5\n:00000001FF\n", "checksum"),
        (":04000000DEADBEEFC4\n", "registro de fim"),
        (
            ":00000001FF\n:04000000DEADBEEFC4\n",
            "depois do registro de fim",
        ),
        ("04000000DEADBEEFC4\n:00000001FF\n", "começar com ':'"),
        (":04000000DEADBEEFC\n:00000001FF\n", "ímpar"),
        (":04000000DEADBXEFC4\n:00000001FF\n", "hexadecimal"),
        (":05000000DEADBEEFC3\n:00000001FF\n", "contador de bytes"),
        (":00000006FA\n:00000001FF\n", "desconhecido"),
        (":0100000401FA\n:00000001FF\n", "tamanho inválido"),
        // 4 bytes at 0xFFFE cross the 64 KiB boundary.
        (":04FFFE00DEADBEEFC7\n:00000001FF\n", "64 KiB"),
        // The same address written twice.
        (
            ":04000000DEADBEEFC4\n:0100020000FD\n:00000001FF\n",
            "sobrepostos",
        ),
        (":00000001FF\n", "nenhum dado"),
    ];
    for (text, expected) in cases {
        let why = reason(parse_firmware(
            text.as_bytes(),
            Some(FirmwareFormat::IntelHex),
            0,
        ));
        assert!(why.contains(expected), "{text:?}: {why}");
    }
    // Errors say the line.
    assert!(reason(parse(":00000001FF\n:04000000DEADBEEFC4\n")).starts_with("linha 2:"));
}

// ---------------------------------------------------------- S-record --

#[test]
fn srecord_with_header_count_and_start() {
    let image = parse(SREC).unwrap();
    assert_eq!(image.format, FirmwareFormat::SRecord);
    assert_eq!(image.layout(), vec![(0x0800_0000, 6)]);
    assert_eq!(image.segments[0].data, DATA);
    assert_eq!(image.header.as_deref(), Some("MDN"));
    assert_eq!(image.start_address, Some(0x0800_0101));
    // S2 (24-bit address) with S8.
    let s28 = parse("S205123456114D\nS804000000FB\n").unwrap();
    assert_eq!(s28.layout(), vec![(0x12_3456, 1)]);
}

#[test]
fn srecord_rejections() {
    let cases = [
        ("S30908000000DEADBEEFB7\nS9030000FC\n", "checksum"),
        ("S30908000000DEADBEEFB6\n", "término"),
        (
            "S9030000FC\nS10500040102F3\n",
            "depois do registro de término",
        ),
        ("S4030000FC\nS9030000FC\n", "S4"),
        ("X10500040102F3\nS9030000FC\n", "S0 a S9"),
        // Count record says 3 data records, the file has 1.
        ("S10500040102F3\nS5030003F9\nS9030000FC\n", "declara 3"),
        (
            "S10500040102F3\nS10500040102F3\nS9030000FC\n",
            "sobrepostos",
        ),
        ("S10200FD\nS9030000FC\n", "curto demais"),
    ];
    for (text, expected) in cases {
        let why = reason(parse_firmware(
            text.as_bytes(),
            Some(FirmwareFormat::SRecord),
            0,
        ));
        assert!(why.contains(expected), "{text:?}: {why}");
    }
}

// ------------------------------------------------------------ binary --

#[test]
fn binary_is_placed_at_the_base_address() {
    let image = parse_firmware(&DATA, None, 0x0800_0000).unwrap();
    assert_eq!(image.format, FirmwareFormat::Binary);
    assert_eq!(image.layout(), vec![(0x0800_0000, 6)]);
    assert_eq!(image.start_address, None);
    // Would end past 0xFFFFFFFF.
    assert!(reason(parse_firmware(&DATA, None, 0xFFFF_FFFE)).contains("0xFFFFFFFF"));
    assert!(reason(parse_firmware(&[], None, 0)).contains("vazio"));
}

#[test]
fn files_over_the_limit_are_refused() {
    let big = vec![0u8; MAX_FILE_BYTES + 1];
    assert!(reason(parse_firmware(&big, None, 0)).contains("limite"));
}

#[test]
fn the_three_formats_of_the_same_flash_are_identical() {
    let bin = parse_firmware(&DATA, Some(FirmwareFormat::Binary), 0x0800_0000).unwrap();
    for other in [parse(HEX).unwrap(), parse(SREC).unwrap()] {
        assert!(compare(&bin, &other).is_identical());
    }
}

#[test]
fn format_detection() {
    assert_eq!(detect_format(HEX.as_bytes()), FirmwareFormat::IntelHex);
    assert_eq!(detect_format(SREC.as_bytes()), FirmwareFormat::SRecord);
    assert_eq!(detect_format(&DATA), FirmwareFormat::Binary);
    assert_eq!(
        FirmwareFormat::from_name("S19"),
        Some(FirmwareFormat::SRecord)
    );
    assert_eq!(
        FirmwareFormat::from_name("ihex"),
        Some(FirmwareFormat::IntelHex)
    );
    assert_eq!(FirmwareFormat::from_name("zip"), None);
}

// -------------------------------------------------------- comparison --

fn image(segments: &[(u32, &[u8])]) -> FirmwareImage {
    FirmwareImage {
        format: FirmwareFormat::Binary,
        segments: segments
            .iter()
            .map(|(address, data)| Segment {
                address: *address,
                data: data.to_vec(),
            })
            .collect(),
        start_address: None,
        header: None,
    }
}

#[test]
fn comparison_groups_contiguous_changes() {
    let ori = image(&[(0x100, &[0, 1, 2, 3, 4, 5, 6, 7])]);
    let modified = image(&[(0x100, &[0, 9, 9, 3, 4, 5, 8, 7])]);
    let d = compare(&ori, &modified);
    assert_eq!(d.region_count, 2);
    assert_eq!(d.changed_bytes, 3);
    let r = &d.regions;
    assert_eq!(
        (r[0].start, r[0].len, r[0].kind),
        (0x101, 2, DiffKind::Changed)
    );
    assert_eq!(
        (r[0].original.clone(), r[0].modified.clone()),
        (vec![1, 2], vec![9, 9])
    );
    assert_eq!((r[1].start, r[1].len), (0x106, 1));
    assert!(!d.is_identical() && !d.is_truncated());
}

#[test]
fn comparison_separates_missing_regions() {
    // ORI has 0x00..0x04 and 0x10..0x12; MOD has 0x02..0x08 and nothing at 0x10.
    let ori = image(&[(0x00, &[1, 2, 3, 4]), (0x10, &[5, 6])]);
    let modified = image(&[(0x02, &[3, 0xFF, 7, 7, 7, 7])]);
    let d = compare(&ori, &modified);
    let kinds: Vec<_> = d.regions.iter().map(|r| (r.start, r.len, r.kind)).collect();
    assert_eq!(
        kinds,
        vec![
            (0x00, 2, DiffKind::OnlyInOriginal),
            (0x03, 1, DiffKind::Changed),
            (0x04, 4, DiffKind::OnlyInModified),
            (0x10, 2, DiffKind::OnlyInOriginal),
        ]
    );
    assert_eq!(
        (
            d.changed_bytes,
            d.only_in_original_bytes,
            d.only_in_modified_bytes
        ),
        (1, 4, 4)
    );
}

#[test]
fn comparison_excerpts_and_region_cap() {
    let ori = image(&[(0, &[0u8; 100])]);
    let modified = image(&[(0, &[1u8; 100])]);
    let d = compare(&ori, &modified);
    assert_eq!(d.regions[0].len, 100);
    assert_eq!(d.regions[0].original.len(), EXCERPT_BYTES);

    // Every other byte changed: more regions than kept, totals still exact.
    let n = MAX_REGIONS + 5;
    let a = vec![0u8; n * 2];
    let b: Vec<u8> = (0..n * 2).map(|i| u8::from(i % 2 == 0)).collect();
    let d = compare(&image(&[(0, &a)]), &image(&[(0, &b)]));
    assert_eq!(d.regions.len(), MAX_REGIONS);
    assert_eq!(d.region_count, n as u64);
    assert_eq!(d.changed_bytes, n as u64);
    assert!(d.is_truncated());
}

#[test]
fn comparison_at_the_top_of_the_address_space() {
    let ori = image(&[(0xFFFF_FFFC, &[1, 2, 3, 4])]);
    let modified = image(&[(0xFFFF_FFFC, &[1, 2, 3, 5])]);
    let d = compare(&ori, &modified);
    assert_eq!((d.regions[0].start, d.regions[0].len), (0xFFFF_FFFF, 1));
}

// ------------------------------------------------------------- store --

#[test]
fn store_keeps_two_read_only_copies_and_checks_reads() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileStore::open(dir.path()).unwrap();
    let sha = store.put(&DATA).unwrap();
    assert_eq!(sha, sha256_hex(&DATA));
    assert_eq!(store.get(&sha).unwrap(), DATA);
    assert!(store.check(&sha).unwrap().is_intact());
    // Same content again: nothing changes.
    assert_eq!(store.put(&DATA).unwrap(), sha);

    for kind in ["objects", "backup"] {
        let path = dir.path().join(kind).join(&sha[..2]).join(&sha);
        assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
    }
}

fn overwrite(path: &Path, bytes: &[u8]) {
    let mut p = std::fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    std::fs::set_permissions(path, p).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn store_reports_altered_and_missing_copies_and_never_replaces_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileStore::open(dir.path()).unwrap();
    let sha = store.put(&DATA).unwrap();
    let primary = dir.path().join("objects").join(&sha[..2]).join(&sha);
    let backup = dir.path().join("backup").join(&sha[..2]).join(&sha);

    overwrite(&primary, b"edited");
    let check = store.check(&sha).unwrap();
    assert_eq!(
        (check.primary, check.backup),
        (CopyStatus::Altered, CopyStatus::Intact)
    );
    match store.get(&sha) {
        Err(DataError::Integrity(m)) => assert!(m.contains("alterada") && m.contains("íntegra")),
        other => panic!("{other:?}"),
    }
    // Importing the same content again does not overwrite the altered copy.
    assert!(matches!(store.put(&DATA), Err(DataError::Integrity(_))));
    assert_eq!(std::fs::read(&primary).unwrap(), b"edited");

    overwrite(&backup, b"x");
    std::fs::remove_file(&backup).unwrap();
    assert_eq!(store.check(&sha).unwrap().backup, CopyStatus::Missing);
}

#[test]
fn store_refuses_ids_that_are_not_hashes() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileStore::open(dir.path()).unwrap();
    for bad in [
        "../../etc/passwd",
        "",
        &"A".repeat(64),
        &format!("{}/", "a".repeat(63)),
    ] {
        assert!(
            matches!(store.get(bad), Err(DataError::Integrity(_))),
            "{bad}"
        );
    }
}

// ---------------------------------------------------------- projects --

struct Fixture {
    db: Database,
    store: FileStore,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("mdn.db")).unwrap();
    let store = FileStore::open(dir.path().join("arquivos")).unwrap();
    Fixture {
        db,
        store,
        _dir: dir,
    }
}

fn project(f: &mut Fixture) -> i64 {
    f.db.create_remap_project(&NewRemapProject {
        name: "Amarok 2.0 — stage 1".into(),
        plate: "abc-1d23".into(),
        vin: Some("9bwzzz377vt004251".into()),
        ecu_manufacturer: "Bosch".into(),
        ecu_model: "EDC17C64".into(),
        responsible: "José".into(),
        ..Default::default()
    })
    .unwrap()
    .id
}

fn add(f: &mut Fixture, project: i64, role: FileRole, bytes: &[u8]) -> ext_data::Result<i64> {
    f.db.add_remap_file(
        project,
        &f.store,
        bytes,
        &NewProjectFile {
            role,
            original_name: "C:\\Clientes\\Joao\\leitura.bin".into(),
            format: None,
            base_address: 0x0800_0000,
            label: String::new(),
            responsible: "José".into(),
            notes: String::new(),
        },
    )
    .map(|file| file.id)
}

#[test]
fn project_without_registered_vehicle() {
    let mut f = fixture();
    let id = project(&mut f);
    let p = f.db.remap_project(id).unwrap();
    assert_eq!(p.data.plate, "ABC1D23");
    assert_eq!(p.data.vin.as_deref(), Some("9BWZZZ377VT004251"));
    assert_eq!(p.data.vehicle_id, None);
    let events = f.db.remap_events(id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, RemapEventKind::ProjectCreated);

    let empty = NewRemapProject::default();
    assert!(matches!(
        f.db.create_remap_project(&empty),
        Err(DataError::InvalidRemap(_))
    ));
    let bad_vin = NewRemapProject {
        name: "x".into(),
        vin: Some("123".into()),
        ..Default::default()
    };
    assert!(matches!(
        f.db.create_remap_project(&bad_vin),
        Err(DataError::InvalidVin(_))
    ));
    let missing_vehicle = NewRemapProject {
        name: "x".into(),
        vehicle_id: Some(99),
        ..Default::default()
    };
    assert!(matches!(
        f.db.create_remap_project(&missing_vehicle),
        Err(DataError::InvalidRemap(_))
    ));
}

#[test]
fn registered_vehicle_gives_plate_and_deleting_it_keeps_the_stored_files() {
    let mut f = fixture();
    let vehicle =
        f.db.create_vehicle(&VehicleInput {
            plate: "XYZ9A87".into(),
            ..Default::default()
        })
        .unwrap();
    let id =
        f.db.create_remap_project(&NewRemapProject {
            name: "Projeto".into(),
            vehicle_id: Some(vehicle.id),
            plate: "IGNORED".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    assert_eq!(f.db.remap_project(id).unwrap().data.plate, "XYZ9A87");
    add(&mut f, id, FileRole::Original, &DATA).unwrap();
    assert_eq!(f.db.remap_projects().unwrap()[0].plate, "XYZ9A87");

    // LGPD erasure of the vehicle removes its projects; the file content is
    // kept (it may be shared with other projects).
    f.db.delete_vehicle(vehicle.id).unwrap();
    assert!(f.db.remap_projects().unwrap().is_empty());
    assert_eq!(f.db.verify_remap_files(&f.store, None).unwrap().len(), 1);
}

#[test]
fn one_original_and_each_file_once() {
    let mut f = fixture();
    let id = project(&mut f);
    let ori = add(&mut f, id, FileRole::Original, &DATA).unwrap();
    let mut other = DATA;
    other[0] = 0;
    match add(&mut f, id, FileRole::Original, &other) {
        Err(DataError::InvalidRemap(m)) => assert!(m.contains(&format!("nº {ori}"))),
        r => panic!("{r:?}"),
    }
    let modified = add(&mut f, id, FileRole::Modified, &other).unwrap();
    assert!(matches!(
        add(&mut f, id, FileRole::Modified, &other),
        Err(DataError::InvalidRemap(_))
    ));

    let files = f.db.project_files(id).unwrap();
    assert_eq!(
        files.iter().map(|x| (x.id, x.role)).collect::<Vec<_>>(),
        vec![(ori, FileRole::Original), (modified, FileRole::Modified)]
    );
    // Only the file name is kept, not the folder of the person's computer.
    assert_eq!(files[0].original_name, "leitura.bin");
    assert_eq!(files[0].file.sha256, sha256_hex(&DATA));
    assert_eq!(files[0].file.crc32, crc32(&DATA));
    assert_eq!(files[0].file.segments, vec![(0x0800_0000, 6)]);

    // The same content in another project is stored once.
    let second = project(&mut f);
    add(&mut f, second, FileRole::Original, &DATA).unwrap();
    assert_eq!(f.db.verify_remap_files(&f.store, None).unwrap().len(), 2);
}

#[test]
fn rejected_file_changes_nothing() {
    let mut f = fixture();
    let id = project(&mut f);
    let broken = ":04000000DEADBEEFC5\n:00000001FF\n";
    assert!(matches!(
        add(&mut f, id, FileRole::Original, broken.as_bytes()),
        Err(DataError::InvalidFirmware(_))
    ));
    assert!(f.db.project_files(id).unwrap().is_empty());
    assert_eq!(f.db.remap_events(id).unwrap().len(), 1);
    assert!(f.db.verify_remap_files(&f.store, None).unwrap().is_empty());
}

#[test]
fn comparison_is_stored_with_its_history() {
    let mut f = fixture();
    let id = project(&mut f);
    add(&mut f, id, FileRole::Original, HEX.as_bytes()).unwrap();
    let mut changed = DATA;
    changed[2] = 0x00;
    let modified = add(&mut f, id, FileRole::Modified, &changed).unwrap();

    let c =
        f.db.compare_remap_files(id, modified, &f.store, "José")
            .unwrap();
    assert_eq!((c.region_count, c.changed_bytes), (1, 1));
    assert_eq!(c.regions[0].start, 0x0800_0002);
    assert_eq!(
        (
            c.regions[0].original.as_str(),
            c.regions[0].modified.as_str()
        ),
        ("BE", "00")
    );
    assert_eq!(f.db.remap_comparisons(id).unwrap(), vec![c.clone()]);

    let kinds: Vec<_> =
        f.db.remap_events(id)
            .unwrap()
            .iter()
            .map(|e| e.kind)
            .collect();
    assert_eq!(
        kinds,
        vec![
            RemapEventKind::ProjectCreated,
            RemapEventKind::FileAdded,
            RemapEventKind::FileAdded,
            RemapEventKind::ComparisonSaved
        ]
    );
    let summary = &f.db.remap_projects().unwrap()[0];
    assert_eq!((summary.files, summary.comparisons), (2, 1));
}

#[test]
fn comparison_needs_the_original_and_a_mod_of_the_same_project() {
    let mut f = fixture();
    let id = project(&mut f);
    let modified = add(&mut f, id, FileRole::Modified, &DATA).unwrap();
    assert!(matches!(
        f.db.compare_remap_files(id, modified, &f.store, ""),
        Err(DataError::InvalidRemap(_))
    ));
    let ori = add(&mut f, id, FileRole::Original, HEX.as_bytes()).unwrap();
    // The ORI is not a MOD; a file of another project is not accepted.
    assert!(f.db.compare_remap_files(id, ori, &f.store, "").is_err());
    let other = project(&mut f);
    let foreign = add(&mut f, other, FileRole::Modified, SREC.as_bytes()).unwrap();
    assert!(f.db.compare_remap_files(id, foreign, &f.store, "").is_err());
    assert!(f.db.remap_comparisons(id).unwrap().is_empty());
}

#[test]
fn altered_stored_file_stops_the_comparison() {
    let mut f = fixture();
    let id = project(&mut f);
    add(&mut f, id, FileRole::Original, &DATA).unwrap();
    let mut changed = DATA;
    changed[5] = 9;
    let modified = add(&mut f, id, FileRole::Modified, &changed).unwrap();
    let sha = sha256_hex(&DATA);
    overwrite(
        &f.store.root().join("objects").join(&sha[..2]).join(&sha),
        &changed,
    );

    assert!(matches!(
        f.db.compare_remap_files(id, modified, &f.store, ""),
        Err(DataError::Integrity(_))
    ));
    let checks = f.db.verify_remap_files(&f.store, Some(id)).unwrap();
    assert_eq!(checks[0].check.primary, CopyStatus::Altered);
    assert_eq!(checks[0].check.backup, CopyStatus::Intact);
    assert!(checks[1].check.is_intact());
}

#[test]
fn notes_are_the_only_way_to_complement_a_project() {
    let mut f = fixture();
    let id = project(&mut f);
    f.db.add_remap_note(id, "José", "Cliente pediu revisão do limitador.")
        .unwrap();
    assert!(f.db.add_remap_note(id, "José", "  ").is_err());
    assert!(f.db.add_remap_note(id, "José", &"x".repeat(4001)).is_err());
    let events = f.db.remap_events(id).unwrap();
    assert_eq!(events.last().unwrap().kind, RemapEventKind::Note);
}

#[test]
fn stored_rows_cannot_be_updated_or_files_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mdn.db");
    let store = FileStore::open(dir.path().join("arquivos")).unwrap();
    {
        let mut f = Fixture {
            db: Database::open(&path).unwrap(),
            store: store.clone(),
            _dir: tempfile::tempdir().unwrap(),
        };
        let id = project(&mut f);
        add(&mut f, id, FileRole::Original, &DATA).unwrap();
        let mut changed = DATA;
        changed[0] = 1;
        let m = add(&mut f, id, FileRole::Modified, &changed).unwrap();
        f.db.compare_remap_files(id, m, &store, "").unwrap();
    }
    let raw = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        "UPDATE remap_projects SET name = 'outro'",
        "UPDATE remap_files SET crc32 = 0",
        "UPDATE remap_project_files SET role = 'ori'",
        "UPDATE remap_comparisons SET changed_bytes = 0",
        "UPDATE remap_events SET detail = ''",
        "DELETE FROM remap_files",
    ] {
        let err = raw.execute(sql, []).unwrap_err().to_string();
        assert!(
            err.contains("append-only") || err.contains("never deleted"),
            "{sql}: {err}"
        );
    }
    drop(raw);

    // Reopened: everything is still there and intact.
    let db = Database::open(&path).unwrap();
    let projects = db.remap_projects().unwrap();
    assert_eq!(projects.len(), 1);
    let detail = db
        .remap_project_detail(projects[0].project.id, &store)
        .unwrap();
    assert_eq!(detail.files.len(), 2);
    assert_eq!(detail.comparisons.len(), 1);
    assert!(detail.integrity.iter().all(|c| c.check.is_intact()));
}

// ------------------------------------------------- mutation testing --

/// Deterministic xorshift (no dependency, same sequence on every run).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n as u64)).unwrap()
    }
}

fn check_invariants(image: &FirmwareImage) {
    assert!(!image.segments.is_empty());
    for pair in image.segments.windows(2) {
        assert!(
            pair[0].end() < u64::from(pair[1].address),
            "unsorted or adjacent"
        );
    }
    assert!(image.segments.iter().all(|s| !s.data.is_empty()));
    assert!(image.data_len() <= MAX_FILE_BYTES as u64);
}

/// 20 000 mutated inputs: the readers never panic, and whatever they
/// accept is a well-formed image. Not coverage-guided fuzzing (see
/// `ext-data/fuzz` for that), but it runs in every CI build.
#[test]
fn mutated_files_never_panic_and_accepted_ones_are_well_formed() {
    let seeds: [&[u8]; 3] = [HEX.as_bytes(), SREC.as_bytes(), &DATA];
    let alphabet = b":S0123456789ABCDEF\r\nXs";
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut accepted = 0;
    for i in 0..20_000 {
        let mut input = seeds[i % seeds.len()].to_vec();
        for _ in 0..=rng.below(4) {
            let pos = rng.below(input.len() + 1);
            let byte = alphabet[rng.below(alphabet.len())];
            match rng.below(4) {
                0 if pos < input.len() => input[pos] = byte,
                1 => input.insert(pos, byte),
                2 if pos < input.len() => {
                    input.remove(pos);
                }
                _ => input.truncate(pos),
            }
        }
        for format in [
            None,
            Some(FirmwareFormat::IntelHex),
            Some(FirmwareFormat::SRecord),
        ] {
            if let Ok(image) = parse_firmware(&input, format, 0) {
                check_invariants(&image);
                accepted += 1;
            }
        }
    }
    // Most mutations break a checksum; some (truncation to a binary, line
    // ends) are still valid.
    assert!(accepted > 0);
}

/// Random images written as Intel HEX and S-record (by the writers below)
/// read back to the same bytes at the same addresses.
#[test]
fn random_images_round_trip_through_both_text_formats() {
    let mut rng = Rng(42);
    for _ in 0..200 {
        let mut segments = Vec::new();
        let mut address = u32::try_from(rng.below(0x1_0000)).unwrap() * 16;
        for _ in 0..=rng.below(5) {
            let len = 1 + rng.below(300);
            let data: Vec<u8> = (0..len)
                .map(|_| u8::try_from(rng.below(256)).unwrap())
                .collect();
            segments.push((address, data));
            address += u32::try_from(len + 1 + rng.below(70_000)).unwrap();
        }
        let refs: Vec<(u32, &[u8])> = segments.iter().map(|(a, d)| (*a, d.as_slice())).collect();
        let expected = image(&refs);
        for text in [write_ihex(&segments), write_srec(&segments)] {
            let read = parse_firmware(text.as_bytes(), None, 0).unwrap();
            assert!(compare(&expected, &read).is_identical(), "{text}");
        }
    }
}

fn write_ihex(segments: &[(u32, Vec<u8>)]) -> String {
    let line = |kind: u8, offset: u16, data: &[u8]| {
        let mut rec = vec![u8::try_from(data.len()).unwrap()];
        rec.extend(offset.to_be_bytes());
        rec.push(kind);
        rec.extend(data);
        let sum = rec.iter().fold(0u8, |s, b| s.wrapping_add(*b));
        rec.push(sum.wrapping_neg());
        format!(":{}\n", ext_data::remap::hex(&rec).replace(' ', ""))
    };
    let mut out = String::new();
    for (address, data) in segments {
        for (i, chunk) in data.chunks(16).enumerate() {
            let a = address + u32::try_from(i * 16).unwrap();
            // A record must not cross a 64 KiB boundary: split it there.
            let room = usize::try_from(0x1_0000 - (a & 0xFFFF)).unwrap();
            let (first, second) = chunk.split_at(chunk.len().min(room));
            for (part_address, part) in [
                (a, first),
                (a + u32::try_from(first.len()).unwrap(), second),
            ] {
                if part.is_empty() {
                    continue;
                }
                let upper = u16::try_from(part_address >> 16).unwrap();
                out += &line(4, 0, &upper.to_be_bytes());
                out += &line(0, u16::try_from(part_address & 0xFFFF).unwrap(), part);
            }
        }
    }
    out + &line(1, 0, &[])
}

fn write_srec(segments: &[(u32, Vec<u8>)]) -> String {
    let line = |kind: u8, address: u32, data: &[u8]| {
        let mut rec = vec![u8::try_from(data.len() + 5).unwrap()];
        rec.extend(address.to_be_bytes());
        rec.extend(data);
        let sum = rec.iter().fold(0u8, |s, b| s.wrapping_add(*b));
        rec.push(!sum);
        format!("S{kind}{}\n", ext_data::remap::hex(&rec).replace(' ', ""))
    };
    let mut out = String::new();
    for (address, data) in segments {
        for (i, chunk) in data.chunks(32).enumerate() {
            out += &line(3, address + u32::try_from(i * 32).unwrap(), chunk);
        }
    }
    out + &line(7, 0, &[])
}
