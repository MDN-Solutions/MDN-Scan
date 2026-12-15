//! End-to-end tests of the `mdn-scan-remap` program and of the remap PDF.
//! Synthetic calibration files only; temporary folders only.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ext_data::remap::{FileStore, MAX_REGIONS};
use ext_data::{Database, REMAP_DISCLAIMER, render_remap_report_at, sha256_hex};
use serde_json::Value;

const REMAP: &str = env!("CARGO_BIN_EXE_mdn-scan-remap");

/// 0x08000000: DE AD BE EF 01 02, start 0x08000101 (vectors checked with
/// Python, see tests/remap.rs).
const HEX: &str = ":020000040800F2\n:04000000DEADBEEFC4\n:020004000102F7\n\
                   :0400000508000101ED\n:00000001FF\n";
/// The same bytes with byte 2 changed and one byte appended.
const MOD_BIN: [u8; 7] = [0xDE, 0xAD, 0x00, 0xEF, 0x01, 0x02, 0x07];

struct Env {
    dir: tempfile::TempDir,
    db: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("oficina").join("mdn.db");
        Self { dir, db }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn store(&self) -> PathBuf {
        self.db.with_file_name("mdn-arquivos-ecu")
    }

    /// Runs with `--db`; the environment variables are cleared.
    fn run(&self, args: &[&str]) -> Output {
        Command::new(REMAP)
            .args(args)
            .arg("--db")
            .arg(&self.db)
            .env_remove("MDN_SCAN_DB")
            .env_remove("MDN_SCAN_STORE")
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?}: {}", text(&o));
        String::from_utf8(o.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        serde_json::from_str(&self.ok(&all)).unwrap()
    }

    /// Database + project 1 with ORI (HEX) nº 1 and MOD (BIN) nº 2.
    fn project(&self) {
        self.ok(&["init"]);
        self.ok(&[
            "new",
            "--name",
            "Amarok 2.0 — stage 1",
            "--plate",
            "abc-1d23",
            "--vin",
            "9BWZZZ377VT004251",
            "--vehicle",
            "VW Amarok 2.0 TDI 2019",
            "--engine",
            "2.0 BiTDI",
            "--ecu-manufacturer",
            "Bosch",
            "--ecu-model",
            "EDC17C64",
            "--ecu-hardware",
            "0281019000",
            "--ecu-software",
            "1037541778",
            "--responsible",
            "José Ávila",
            "--notes",
            "Cliente relata perda de potência.",
        ]);
        let ori = self.file("leitura-original.hex", HEX.as_bytes());
        let modified = self.file("arquivo-mod.bin", &MOD_BIN);
        self.ok(&[
            "import",
            "--project",
            "1",
            "--role",
            "ori",
            "--file",
            &ori,
            "--responsible",
            "José Ávila",
        ]);
        self.ok(&[
            "import",
            "--project",
            "1",
            "--role",
            "mod",
            "--file",
            &modified,
            "--base",
            "0x08000000",
            "--label",
            "Stage 1",
        ]);
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// Structural check of a PDF: header, trailer, `startxref` pointing at the
/// cross-reference table, and every in-use entry of that table pointing
/// exactly at its `N 0 obj`.
fn assert_pdf_structure(pdf: &[u8]) {
    assert!(pdf.starts_with(b"%PDF-1."), "header");
    let tail = String::from_utf8_lossy(&pdf[pdf.len().saturating_sub(64)..]).to_string();
    assert!(tail.trim_end().ends_with("%%EOF"), "trailer: {tail:?}");
    let start: usize = tail
        .split("startxref")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .expect("startxref");
    let xref = String::from_utf8_lossy(&pdf[start..]).to_string();
    assert!(
        xref.starts_with("xref"),
        "startxref points at {:?}",
        &xref[..20]
    );
    let mut lines = xref.lines().skip(1);
    let header = lines.next().unwrap();
    let mut parts = header.split_whitespace();
    let first: usize = parts.next().unwrap().parse().unwrap();
    let count: usize = parts.next().unwrap().parse().unwrap();
    assert!(count > 5, "{count} objects");
    for (i, line) in lines.take(count).enumerate() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.get(2) != Some(&"n") {
            continue;
        }
        let offset: usize = fields[0].parse().unwrap();
        let expected = format!("{} 0 obj", first + i);
        assert!(
            pdf[offset..].starts_with(expected.as_bytes()),
            "xref entry {} points at the wrong place",
            first + i
        );
    }
}

/// Also checked with poppler's `pdftotext` when it is installed.
fn pdftotext(path: &Path) -> Option<String> {
    // The default output encoding is not UTF-8 on Windows.
    let out = Command::new("pdftotext")
        .args(["-enc", "UTF-8"])
        .arg(path)
        .arg("-")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).unwrap())
}

// ------------------------------------------------------------- basics --

#[test]
fn help_version_and_usage_errors() {
    let o = Command::new(REMAP).arg("--help").output().unwrap();
    assert!(o.status.success());
    let help = text(&o);
    assert!(help.starts_with("Uso: mdn-scan remap <comando>"));
    for cmd in [
        "inspect", "diff", "init", "new", "list", "import", "compare", "history", "note", "verify",
        "report",
    ] {
        assert!(
            help.contains(&format!("  {cmd} ")),
            "{cmd} missing from help"
        );
    }
    assert!(help.contains("nada é gravado na ECU"));

    let o = Command::new(REMAP).arg("--version").output().unwrap();
    assert_eq!(
        text(&o),
        format!("mdn-scan-remap {}\n", env!("CARGO_PKG_VERSION"))
    );

    let env = Env::new();
    for (args, expected) in [
        (vec![], "informe um comando"),
        (vec!["bogus"], "comando desconhecido: bogus"),
        (
            vec!["list", "--frobnicate"],
            "opção desconhecida: --frobnicate",
        ),
        (vec!["inspect"], "informe o arquivo"),
        (vec!["inspect", "a", "b"], "argumento inesperado: b"),
        (
            vec!["inspect", "a", "--format", "zip"],
            "formato desconhecido: zip",
        ),
        (vec!["inspect", "a", "--base", "0xZZ"], "endereço inválido"),
        (vec!["import", "--project", "0"], "número inválido"),
        (
            vec!["import", "--project", "1", "--role", "x"],
            "papel inválido",
        ),
        (vec!["import", "--project", "1"], "--role"),
        (vec!["compare", "--project", "1"], "--mod"),
        (vec!["report", "--project", "1"], "--output"),
        (vec!["new"], "--name"),
    ] {
        let o = env.run(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", text(&o));
        assert!(text(&o).contains(expected), "{args:?}: {}", text(&o));
    }
    assert!(!env.db.exists(), "usage errors never create the database");
}

#[test]
fn inspect_and_diff_work_without_a_database() {
    let env = Env::new();
    let hex = env.file("a.hex", HEX.as_bytes());
    let bin = env.file("b.bin", &MOD_BIN);

    let v = env.json(&["inspect", &hex]);
    assert_eq!(v["format"], "intel_hex");
    assert_eq!(v["data_bytes"], 6);
    assert_eq!(v["sha256"], sha256_hex(HEX.as_bytes()));
    assert_eq!(v["segments"][0]["start"], 0x0800_0000_u32);
    assert_eq!(v["start_address"], 0x0800_0101_u32);
    let out = env.ok(&["inspect", &hex]);
    assert!(
        out.contains("Formato: Intel HEX") && out.contains("0x08000000"),
        "{out}"
    );

    let v = env.json(&["diff", &hex, &bin, "--base", "0x08000000"]);
    let d = &v["diff"];
    assert_eq!(d["identical"], false);
    assert_eq!(d["changed_bytes"], 1);
    assert_eq!(d["only_in_modified_bytes"], 1);
    assert_eq!(d["regions"][0]["start"], 0x0800_0002_u32);
    assert_eq!(d["regions"][0]["original"], "BE");
    assert_eq!(d["regions"][0]["modified"], "00");
    assert_eq!(d["regions"][1]["kind"], "only_in_modified");

    // Same flash in two formats: identical.
    let same = env.file("c.bin", &[0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02]);
    let out = env.ok(&["diff", &hex, &same, "--base", "0x08000000"]);
    assert!(out.contains("Arquivos idênticos"), "{out}");

    // Broken record: data error (1), with the line.
    let broken = env.file("d.hex", b":04000000DEADBEEFC5\n:00000001FF\n");
    let o = env.run(&["inspect", &broken]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("linha 1: checksum"), "{}", text(&o));
    let o = env.run(&["inspect", env.dir.path().to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(!env.db.exists());
}

// ---------------------------------------------------------- projects --

/// S-record S0 text with control characters.
fn srec_with_header(header: &[u8]) -> String {
    let mut bytes = vec![u8::try_from(header.len() + 3).unwrap(), 0, 0];
    bytes.extend_from_slice(header);
    let sum = bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    bytes.push(!sum);
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!("S0{hex}\nS30908000000DEADBEEFB6\nS70508000000F2\n")
}

/// The header of a calibration file cannot control the terminal nor forge
/// output lines; JSON keeps the original text, escaped.
#[test]
fn file_header_cannot_control_the_terminal() {
    let env = Env::new();
    let header = "EDC\u{1b}[2J\u{7f}\u{9b}1A\r\nSHA-256: falso";
    let path = env.file("h.srec", srec_with_header(header.as_bytes()).as_bytes());

    let out = env.ok(&["inspect", &path]);
    assert!(!out.chars().any(|c| c.is_control() && c != '\n'), "{out:?}");
    assert!(
        out.contains(r"Cabeçalho: EDC\u001b[2J\u007f\u009b1A\u000d\u000aSHA-256: falso"),
        "{out}"
    );

    let raw = env.ok(&["inspect", &path, "--json"]);
    assert!(!raw.chars().any(|c| c.is_control() && c != '\n'), "{raw:?}");
    let json: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json["header"], header);
}

#[test]
fn full_project_flow_with_history_and_report() {
    let env = Env::new();
    env.project();
    assert!(env.store().join("objects").is_dir());
    assert!(env.store().join("backup").is_dir());

    let c = env.json(&[
        "compare",
        "--project",
        "1",
        "--mod",
        "2",
        "--responsible",
        "José",
    ]);
    assert_eq!(c["id"], 1);
    assert_eq!(c["changed_bytes"], 1);
    assert_eq!(c["region_count"], 2);
    env.ok(&[
        "note",
        "--project",
        "1",
        "--text",
        "Cliente aprovou o arquivo.",
        "--responsible",
        "José",
    ]);

    let h = env.json(&["history", "--project", "1"]);
    assert_eq!(h["project"]["plate"], "ABC1D23");
    assert_eq!(h["project"]["ecu_model"], "EDC17C64");
    assert_eq!(h["files"][0]["role"], "ori");
    assert_eq!(h["files"][0]["original_name"], "leitura-original.hex");
    assert_eq!(h["files"][1]["role"], "mod");
    assert_eq!(h["files"][1]["base_address"], 0x0800_0000_u32);
    let kinds: Vec<&str> = h["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "project_created",
            "file_added",
            "file_added",
            "comparison_saved",
            "note"
        ]
    );
    let out = env.ok(&["history", "--project", "1"]);
    assert!(out.contains("Projeto nº 1 — Amarok 2.0 — stage 1"), "{out}");

    let list = env.json(&["list"]);
    assert_eq!(list[0]["files"], 2);
    assert_eq!(list[0]["comparisons"], 1);

    let v = env.json(&["verify"]);
    assert_eq!(
        (v["files"].as_u64(), v["damaged"].as_u64()),
        (Some(2), Some(0))
    );

    let pdf_path = env.dir.path().join("relatorios").join("remap.pdf");
    std::fs::create_dir_all(pdf_path.parent().unwrap()).unwrap();
    let out = env.ok(&[
        "report",
        "--project",
        "1",
        "--output",
        pdf_path.to_str().unwrap(),
    ]);
    assert!(out.contains("gravado em"), "{out}");
    let pdf = std::fs::read(&pdf_path).unwrap();
    assert_pdf_structure(&pdf);
    assert!(
        pdf.len() < 200_000,
        "fonts are subset ({} bytes)",
        pdf.len()
    );

    let text = common::extract_flat(&pdf);
    for expected in [
        "Relatório de Calibração de ECU (Remap)",
        "Projeto nº 1 · Amarok 2.0 — stage 1 · Placa ABC1D23",
        "José Ávila",
        "9BWZZZ377VT004251",
        "VW Amarok 2.0 TDI 2019",
        "2.0 BiTDI",
        "Bosch",
        "EDC17C64",
        "0281019000",
        "1037541778",
        "Cliente relata perda de potência.",
        "1 original (ORI), 1 modificado(s) (MOD)",
        "Todas as cópias conferem com o SHA-256 registrado",
        "Arquivo nº 1 — ORI (original) — leitura-original.hex",
        "Arquivo nº 2 — MOD (modificado) — arquivo-mod.bin",
        "Intel HEX",
        "Binário (BIN)",
        "Stage 1",
        &sha256_hex(HEX.as_bytes()),
        &sha256_hex(&MOD_BIN),
        "0x08000000 (6 bytes)",
        "Comparação nº 1",
        "0x08000002",
        "Alterado",
        "Só no modificado",
        "Cliente aprovou o arquivo.",
        "Comparação gravada",
        "não identifica nem interpreta mapas",
        "checksums internos da ECU não são verificados nem corrigidos",
        "PROCONVE",
        REMAP_DISCLAIMER,
        "Página 1 de ",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    if let Some(poppler) = pdftotext(&pdf_path) {
        assert!(
            poppler.contains("Relatório de Calibração de ECU"),
            "{poppler}"
        );
        assert!(poppler.contains(&sha256_hex(&MOD_BIN)), "{poppler}");
    } else {
        eprintln!("pdftotext not installed: poppler cross-check skipped");
    }
}

#[test]
fn rules_of_the_project_are_kept_by_the_cli() {
    let env = Env::new();
    env.project();
    let other = env.file("outro.bin", &[1, 2, 3]);
    // A second ORI is refused; nothing is added.
    let o = env.run(&[
        "import",
        "--project",
        "1",
        "--role",
        "ori",
        "--file",
        &other,
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("o ORI não é substituído"), "{}", text(&o));
    // Comparing the ORI with itself, or a missing file, is refused.
    let o = env.run(&["compare", "--project", "1", "--mod", "1"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let o = env.run(&["compare", "--project", "1", "--mod", "99"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    // A project that does not exist.
    let o = env.run(&[
        "import",
        "--project",
        "7",
        "--role",
        "mod",
        "--file",
        &other,
    ]);
    assert_eq!(o.status.code(), Some(1));
    // An invalid file stores nothing.
    let broken = env.file("x.hex", b":04000000DEADBEEFC5\n:00000001FF\n");
    let o = env.run(&[
        "import",
        "--project",
        "1",
        "--role",
        "mod",
        "--file",
        &broken,
    ]);
    assert_eq!(o.status.code(), Some(1));
    let h = env.json(&["history", "--project", "1"]);
    assert_eq!(h["files"].as_array().unwrap().len(), 2);
    assert_eq!(env.json(&["verify"])["files"], 2);
}

#[test]
fn commands_that_read_never_create_the_database_or_the_store() {
    let env = Env::new();
    for args in [
        vec!["list"],
        vec!["history", "--project", "1"],
        vec!["verify"],
        vec!["new", "--name", "x"],
        vec!["report", "--project", "1", "--output", "x.pdf"],
    ] {
        let o = env.run(&args);
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        assert!(text(&o).contains("remap init"), "{}", text(&o));
        assert!(!env.db.exists(), "{args:?}");
    }
    env.ok(&["init"]);
    std::fs::remove_dir_all(env.store()).unwrap();
    let o = env.run(&["verify"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("pasta de arquivos de calibração não encontrada"));
    assert!(!env.store().exists(), "verify does not create the store");
}

#[test]
fn environment_variables_choose_database_and_store() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("env.db");
    let store = dir.path().join("arquivos-em-outro-lugar");
    let hex = dir.path().join("a.hex");
    std::fs::write(&hex, HEX).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(REMAP)
            .args(args)
            .env("MDN_SCAN_DB", &db)
            .env("MDN_SCAN_STORE", &store)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {}", text(&o));
    };
    run(&["init"]);
    run(&["new", "--name", "Via ambiente"]);
    run(&[
        "import",
        "--project",
        "1",
        "--role",
        "ori",
        "--file",
        hex.to_str().unwrap(),
    ]);
    let sha = sha256_hex(HEX.as_bytes());
    assert!(store.join("objects").join(&sha[..2]).join(&sha).is_file());
    assert!(store.join("backup").join(&sha[..2]).join(&sha).is_file());
    assert!(!dir.path().join("env-arquivos-ecu").exists());
}

#[test]
fn altered_copy_is_reported_and_blocks_comparisons() {
    let env = Env::new();
    env.project();
    let sha = sha256_hex(HEX.as_bytes());
    let primary = env.store().join("objects").join(&sha[..2]).join(&sha);
    let mut perms = std::fs::metadata(&primary).unwrap().permissions();
    assert!(perms.readonly(), "stored copies are read-only");
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&primary, perms).unwrap();
    std::fs::write(&primary, b"alterado").unwrap();

    let o = env.run(&["verify"]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("principal: alterada"), "{out}");
    assert!(out.contains("nada foi corrigido"), "{out}");

    let o = env.run(&["compare", "--project", "1", "--mod", "2"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("integridade"), "{}", text(&o));

    // The report is still produced and says so.
    let pdf = env.dir.path().join("r.pdf");
    let out = env.ok(&[
        "report",
        "--project",
        "1",
        "--output",
        pdf.to_str().unwrap(),
    ]);
    assert!(out.contains("Atenção: 1 arquivo(s)"), "{out}");
    let text = common::extract_flat(&std::fs::read(&pdf).unwrap());
    assert!(
        text.contains("1 arquivo(s) com cópia ausente ou alterada"),
        "{text}"
    );
    assert!(text.contains("alterada"), "{text}");
    assert!(
        text.contains("Nada foi corrigido automaticamente"),
        "{text}"
    );
}

// ------------------------------------------------------------ report --

/// Many regions: the PDF lists the first ones, says how many were left
/// out and keeps the totals exact; tables run over several pages.
#[test]
fn large_comparison_is_paginated_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(dir.path().join("mdn.db")).unwrap();
    let store = FileStore::open(dir.path().join("arquivos")).unwrap();
    let project = db
        .create_remap_project(&ext_data::remap::NewRemapProject {
            name: "Muitas regiões".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    let n = 1_000usize;
    let ori = vec![0u8; n * 2];
    let modified: Vec<u8> = (0..n * 2).map(|i| u8::from(i % 2 == 0)).collect();
    let add = |db: &mut Database, role, bytes: &[u8]| {
        db.add_remap_file(
            project,
            &store,
            bytes,
            &ext_data::remap::NewProjectFile {
                role,
                original_name: "f.bin".into(),
                format: None,
                base_address: 0,
                label: String::new(),
                responsible: String::new(),
                notes: String::new(),
            },
        )
        .unwrap()
        .id
    };
    add(&mut db, ext_data::remap::FileRole::Original, &ori);
    let m = add(&mut db, ext_data::remap::FileRole::Modified, &modified);
    let c = db.compare_remap_files(project, m, &store, "").unwrap();
    assert_eq!(c.region_count, n as u64);
    assert!(n < MAX_REGIONS);

    let detail = db.remap_project_detail(project, &store).unwrap();
    let pdf = render_remap_report_at(&detail, &common::workshop(), 1_765_000_000_000).unwrap();
    assert_pdf_structure(&pdf);
    let pages = common::extract_pages(&pdf);
    assert!(pages.len() > 5, "{} pages", pages.len());
    let text = common::extract_flat(&pdf);
    assert!(text.contains("700 região(ões) não listada(s)"), "{text}");
    assert!(text.contains(&format!("Página {} de {}", pages.len(), pages.len())));
    // The last listed region is the 300th (0x0000_0256 = 2 × 299).
    assert!(text.contains("0x00000256"));
    assert!(!text.contains("0x00000258"));
}
