//! Integration tests: PDF inspection report.

// Test-only crate: helpers outside #[test] functions (fixtures, PDF parser)
// may panic like the tests themselves (see clippy.toml).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ext_data::{
    DISCLAIMER, Database, MANUFACTURER_DTC_TEXT, NO_DESCRIPTION_TEXT, VehicleInput, Workshop,
    render_inspection_report, render_inspection_report_at, write_inspection_report,
};

const ISSUED_AT: i64 = 1_797_183_000_000; // 13/12/2026 14:30 (UTC-3)

fn render(n_readings: usize) -> Vec<u8> {
    let mut db = Database::open_in_memory().unwrap();
    let id = common::sample(&mut db, n_readings);
    let detail = db.inspection_detail(id).unwrap();
    render_inspection_report_at(&detail, &db.workshop().unwrap(), ISSUED_AT).unwrap()
}

#[test]
fn report_is_a_pdf_with_portuguese_text() {
    let pdf = render(6);
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 1000);
    assert!(
        pdf.len() < 200_000,
        "fonts must be subset ({} bytes)",
        pdf.len()
    );

    let text = common::extract_flat(&pdf);
    for expected in [
        // Workshop header.
        "Auto Mecânica Conceição",
        "Rua das Acácias, 123 — São João da Boa Vista/SP",
        "Técnico responsável: José Ávila",
        "Relatório de Diagnóstico Veicular (OBD-II)",
        // Vehicle.
        "ABC1D23",
        "Volkswagen Gol 1.0 Trendline",
        "João Conceição",
        "Flex",
        // Session.
        "13/12/2026 14:05",
        "Emitido em 13/12/2026 14:30",
        "123.456 km (valor informado pelo mecânico)",
        "ELM327 Bluetooth · ELM327 v1.5",
        "ISO 15765-4 CAN (11 bit, 500 kbaud)",
        "Concluída",
        // VIN and MIL.
        "9BWZZZ377VT004251",
        "9BWZZZ377VT004252",
        "Divergência — verificar",
        "Luz de anomalia (MIL) Acesa",
        // DTCs.
        "P0133 Armazenado 7E8 Sensor de oxigênio (banco 1, sensor 1) — resposta lenta",
        "P1234 Pendente",
        MANUFACTURER_DTC_TEXT,
        "P0420 Permanente",
        NO_DESCRIPTION_TEXT,
        // Readings and ECU identification.
        "Rotação do motor",
        "812,5",
        "Temperatura do líquido de arrefecimento",
        "°C",
        "01 / 0C",
        "Identificação de calibração (CAL ID)",
        "030906032CF",
        // Notes and footer.
        "Proprietário relata falhas na aceleração e consumo elevado; verificação após troca da sonda lambda.",
        DISCLAIMER,
        "Página 1 de ",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    // The comparison never accuses.
    let lower = text.to_lowercase();
    for word in ["fraude", "adulter", "clonad"] {
        assert!(!lower.contains(word), "{word}");
    }
}

#[test]
fn long_tables_are_paginated() {
    let pdf = render(150);
    let pages = common::extract_pages(&pdf);
    assert!(pages.len() >= 3, "{} pages", pages.len());
    let total = pages.len();
    for (i, page) in pages.iter().enumerate() {
        let flat = page.replace('\n', " ");
        assert!(flat.contains(DISCLAIMER), "disclaimer on page {}", i + 1);
        assert!(flat.contains(&format!("Página {} de {total}", i + 1)));
        if i > 0 {
            assert!(
                flat.contains("(continuação)"),
                "running header on page {}",
                i + 1
            );
        }
    }
    // The readings table header is repeated on continuation pages.
    let with_header = pages.iter().filter(|p| p.contains("Serv. / PID\n")).count();
    assert!(with_header >= 2, "{with_header}");
    // Every reading is present.
    let all = pages.join("\n");
    assert_eq!(all.matches("Rotação do motor").count(), 75);
}

#[test]
fn report_handles_minimal_data() {
    let mut db = Database::open_in_memory().unwrap();
    let v = db
        .create_vehicle(&VehicleInput {
            plate: "abc1234".into(),
            ..VehicleInput::default()
        })
        .unwrap();
    let insp = db
        .start_inspection(&ext_data::NewInspection {
            vehicle_id: v.id,
            ..Default::default()
        })
        .unwrap();
    let detail = db.inspection_detail(insp.id).unwrap();
    let pdf = render_inspection_report(&detail, &Workshop::default()).unwrap();
    let text = common::extract_flat(&pdf);
    for expected in [
        "Oficina não cadastrada",
        "ABC-1234",
        "Em andamento",
        "Odômetro (informado) Não informado",
        "VIN não lido do módulo",
        "Luz de anomalia (MIL) Não informado",
        "Nenhum código de falha registrado até agora.",
        "Nenhuma leitura registrada.",
        "Sem observações.",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
}

#[test]
fn report_survives_hostile_text() {
    let mut db = Database::open_in_memory().unwrap();
    let id = common::sample(&mut db, 1);
    let mut detail = db.inspection_detail(id).unwrap();
    // Control characters, glyphs missing from the font, PDF delimiters and a
    // very long unbreakable word.
    detail.inspection.notes = format!(
        "linha 1\nlinha 2\t(fim) \\ \u{7}bell 漢字 🚗 {}",
        "X".repeat(3000)
    );
    let pdf = render_inspection_report_at(&detail, &common::workshop(), ISSUED_AT).unwrap();
    let text = common::extract_flat(&pdf);
    assert!(text.contains("(fim) \\"));
    assert!(text.contains("linha 2"));
}

#[test]
fn write_to_file() {
    let mut db = Database::open_in_memory().unwrap();
    let id = common::sample(&mut db, 3);
    let detail = db.inspection_detail(id).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relatório.pdf");
    write_inspection_report(&detail, &common::workshop(), &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    assert!(
        write_inspection_report(
            &detail,
            &common::workshop(),
            dir.path().join("no/such/dir.pdf")
        )
        .is_err()
    );
}

/// Cross-check with poppler's `pdftotext` when it is installed (skipped
/// otherwise, e.g. on Windows CI).
#[test]
fn pdftotext_extracts_accents() {
    let pdf = render(4);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.pdf");
    std::fs::write(&path, &pdf).unwrap();
    let Ok(out) = std::process::Command::new("pdftotext")
        .arg("-enc")
        .arg("UTF-8")
        .arg(&path)
        .arg("-")
        .output()
    else {
        eprintln!("pdftotext not installed, skipping");
        return;
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    // ç ã é õ ê á all appear in these words.
    for expected in [
        "Conceição",
        "Técnico responsável",
        "Acácias",
        "Divergência — verificar",
        "Observações",
        "Armazenado",
        "Pendente",
        "Permanente",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    assert!(text.contains("Não substitui"));
}

/// Unicode end to end: what is extracted from the PDF (ToUnicode) is exactly
/// what is drawn. Portuguese and technical symbols are kept, decomposed
/// accents are composed, emoji are removed, missing characters appear by code
/// point and a real '?' stays '?'.
#[test]
fn unicode_text_is_drawn_and_extracted_faithfully() {
    let mut db = Database::open_in_memory().unwrap();
    let id = common::sample(&mut db, 1);
    let mut detail = db.inspection_detail(id).unwrap();
    detail.inspection.notes = [
        "🚗 Cliente: \"o carro está ok?\" 👍🏽",
        "NFD: Concei\u{0063}\u{0327}a\u{0303}o, VOC\u{0045}\u{0302}",
        "Sonda: 0,45 V ± 0,1; ≤ 90 ℃; 2,5 Ω; 1ª/2º; µs; ½; €; ‰",
        "Módulo 漢字 e bytes inválidos \u{FFFD}",
        "Feito ✅ ⚠\u{FE0F} 🇧🇷",
    ]
    .join("\n");
    let pdf = render_inspection_report_at(&detail, &common::workshop(), ISSUED_AT).unwrap();
    let text = common::extract_flat(&pdf);
    for expected in [
        "Cliente: \"o carro está ok?\"",
        "NFD: Conceição, VOCÊ",
        "Sonda: 0,45 V ± 0,1; ≤ 90 °C; 2,5 Ω; 1ª/2º; µs; ½; €; ‰",
        "Módulo [U+6F22][U+5B57] e bytes inválidos [U+FFFD]",
        "Feito",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    for absent in [
        '🚗', '👍', '✅', '⚠', '🇧', '\u{FE0F}', '\u{0327}', '\u{0303}', '漢',
    ] {
        assert!(!text.contains(absent), "{absent:?} must not reach the PDF");
    }
    // The only '?' in the extracted text are real question marks.
    assert_eq!(text.matches('?').count(), 1, "{text}");
}
