//! PDF report of an ECU calibration (remap) project: the project and the
//! vehicle as informed, every stored file with its hashes, the state of the
//! stored copies, the comparisons ORI × MOD with their regions and the
//! history. It describes files and byte differences only: it interprets no
//! map and checks no ECU checksum.

use std::path::Path;

use super::{
    ACCENT, ATTENTION, BLACK, BODY_SIZE, Col, EM_DASH, FontId, Fonts, GRAY, Layout, MARGIN_X,
    finish_document_with, or_dash, workshop_header, workshop_name,
};
use crate::db::now_ms;
use crate::error::{DataError, Result};
use crate::format::{format_datetime_pt, format_thousands, format_utc_offset};
use crate::model::{TimestampMs, Workshop};
use crate::remap::{
    DiffKind, FileRole, ProjectFile, RemapComparison, RemapProjectDetail, StoredFileCheck,
};
use crate::validate::display_plate;

/// Footer of every page of the remap report.
pub const REMAP_DISCLAIMER: &str = "Este relatório descreve arquivos de calibração fornecidos \
     pela oficina e as diferenças de bytes entre eles. Não interpreta mapas, não verifica nem \
     corrige checksums da ECU e não substitui a avaliação técnica de um especialista qualificado.";

/// Regions listed per comparison; the totals always count all of them.
pub(crate) const MAX_PDF_REGIONS: usize = 300;
/// Memory ranges listed per file.
const MAX_PDF_SEGMENTS: usize = 12;

/// What the report cannot say. Printed in every report.
const LIMITATIONS: [&str; 6] = [
    "A comparação é feita byte a byte, por endereço de memória. O sistema não identifica \
     nem interpreta mapas (injeção, ignição, turbo, limitadores): isso exige definições \
     confiáveis do fabricante da ECU ou do driver de leitura, que não são usadas aqui.",
    "Os checksums internos da ECU não são verificados nem corrigidos. Um arquivo modificado \
     com checksum interno incorreto pode impedir o funcionamento do motor ou danificar a ECU.",
    "O MDN Scan não lê nem grava a ECU: os arquivos foram obtidos pela oficina com outra \
     ferramenta e apenas importados aqui, em modo somente leitura.",
    "SHA-256 e CRC-32 identificam cada arquivo exatamente como foi importado. Não comprovam \
     a origem do arquivo nem que ele foi lido deste veículo.",
    "Os arquivos originais são guardados sem alteração, em duas cópias somente leitura; os \
     registros do projeto não são editados nem apagados (apenas anotações são acrescentadas).",
    "Alterações de calibração podem afetar emissões, consumo, garantia, segurança e a \
     regularidade do veículo perante a legislação (no Brasil, PROCONVE e normas do CONTRAN). \
     A decisão e a responsabilidade pela aplicação são da oficina e do proprietário.",
];

/// Renders the report of a remap project as PDF bytes.
///
/// # Errors
/// [`DataError::Report`] if the embedded font cannot be processed.
pub fn render_remap_report_at(
    detail: &RemapProjectDetail,
    workshop: &Workshop,
    generated_at: TimestampMs,
) -> Result<Vec<u8>> {
    let fonts = Fonts::load()?;
    let tz = workshop.utc_offset_minutes;
    let project = &detail.project;
    let plate = if detail.plate.is_empty() {
        "não informada".to_owned()
    } else {
        display_plate(&detail.plate)
    };
    let running = format!(
        "{} — Calibração de ECU — Projeto nº {} — Placa {plate} (continuação)",
        workshop_name(workshop),
        project.id
    );
    let mut l = Layout::new(&fonts, running);
    workshop_header(&mut l, workshop);
    l.text(
        MARGIN_X,
        l.y,
        FontId::Bold,
        14.0,
        BLACK,
        "Relatório de Calibração de ECU (Remap)",
    );
    l.y -= Layout::line_height(14.0);
    l.paragraph(
        &format!(
            "Projeto nº {} · {} · Placa {plate} · Emitido em {} ({})",
            project.id,
            project.data.name,
            format_datetime_pt(generated_at, tz),
            format_utc_offset(tz)
        ),
        FontId::Regular,
        BODY_SIZE,
        GRAY,
    );

    project_section(&mut l, detail, &plate, tz);
    summary_section(&mut l, detail);
    files_section(&mut l, &detail.files, tz);
    integrity_section(&mut l, &detail.integrity);
    for comparison in &detail.comparisons {
        comparison_section(&mut l, comparison, &detail.files, tz);
    }
    history_section(&mut l, detail, tz);

    l.section("Limitações", 20.0);
    for item in LIMITATIONS {
        l.paragraph(&format!("• {item}"), FontId::Regular, BODY_SIZE, BLACK);
    }

    let title = format!("Calibração de ECU — projeto nº {} — {plate}", project.id);
    finish_document_with(&fonts, l, generated_at, tz, &title, REMAP_DISCLAIMER)
}

/// Renders the remap report (stamped now) and writes it to `path`.
///
/// # Errors
/// [`DataError::Report`] or [`DataError::Io`].
pub fn write_remap_report(
    detail: &RemapProjectDetail,
    workshop: &Workshop,
    path: impl AsRef<Path>,
) -> Result<()> {
    let bytes = render_remap_report_at(detail, workshop, now_ms())?;
    let path = path.as_ref();
    std::fs::write(path, bytes).map_err(|source| DataError::Io {
        path: path.to_owned(),
        source,
    })
}

fn address(a: u32) -> String {
    format!("0x{a:08X}")
}

fn bytes(n: u64) -> String {
    if n == 1 {
        "1 byte".to_owned()
    } else {
        format!("{} bytes", format_thousands(n))
    }
}

fn project_section(l: &mut Layout<'_>, detail: &RemapProjectDetail, plate: &str, tz: i32) {
    let p = &detail.project.data;
    let vehicle = detail.project.data.vehicle_id.map_or_else(
        || "Não vinculado ao cadastro (dados informados no projeto)".to_owned(),
        |id| format!("Veículo nº {id} do cadastro"),
    );
    l.section("Projeto e veículo (informado pela oficina)", 60.0);
    l.fields(&[
        ("Projeto", p.name.clone(), BLACK),
        (
            "Criado em",
            format_datetime_pt(detail.project.created_at, tz),
            BLACK,
        ),
        ("Responsável", or_dash(&p.responsible), BLACK),
        ("Cadastro", vehicle, BLACK),
        ("Placa", plate.to_owned(), BLACK),
        (
            "VIN",
            p.vin.clone().unwrap_or_else(|| "Não informado".to_owned()),
            BLACK,
        ),
        ("Veículo", or_dash(&p.vehicle_description), BLACK),
        ("Motor", or_dash(&p.engine), BLACK),
        ("ECU — fabricante", or_dash(&p.ecu_manufacturer), BLACK),
        ("ECU — modelo", or_dash(&p.ecu_model), BLACK),
        ("ECU — hardware", or_dash(&p.ecu_hardware), BLACK),
        ("ECU — software", or_dash(&p.ecu_software), BLACK),
    ]);
    if !p.notes.trim().is_empty() {
        l.fields(&[("Observações", p.notes.trim().to_owned(), BLACK)]);
    }
}

fn summary_section(l: &mut Layout<'_>, detail: &RemapProjectDetail) {
    let originals = detail
        .files
        .iter()
        .filter(|f| f.role == FileRole::Original)
        .count();
    let mods = detail.files.len() - originals;
    let damaged = detail
        .integrity
        .iter()
        .filter(|c| !c.check.is_intact())
        .count();
    let (integrity, color) = if detail.integrity.is_empty() {
        ("Nenhum arquivo armazenado".to_owned(), BLACK)
    } else if damaged == 0 {
        (
            "Todas as cópias conferem com o SHA-256 registrado".to_owned(),
            BLACK,
        )
    } else {
        (
            format!("{damaged} arquivo(s) com cópia ausente ou alterada (ver abaixo)"),
            ATTENTION,
        )
    };
    let last = detail.comparisons.last().map_or_else(
        || "Nenhuma comparação registrada".to_owned(),
        |c| {
            if c.is_identical() {
                format!("Comparação nº {}: arquivos idênticos", c.id)
            } else {
                format!(
                    "Comparação nº {}: {} região(ões) diferente(s); alterados: {}; só no ORI: \
                     {}; só no MOD: {}",
                    c.id,
                    format_thousands(c.region_count),
                    bytes(c.changed_bytes),
                    bytes(c.only_in_original_bytes),
                    bytes(c.only_in_modified_bytes)
                )
            }
        },
    );
    l.section("Resumo", 40.0);
    l.fields(&[
        (
            "Arquivos",
            format!("{originals} original (ORI), {mods} modificado(s) (MOD)"),
            BLACK,
        ),
        ("Integridade", integrity, color),
        ("Última comparação", last, BLACK),
    ]);
}

fn files_section(l: &mut Layout<'_>, files: &[ProjectFile], tz: i32) {
    l.section("Arquivos do projeto", 60.0);
    if files.is_empty() {
        l.paragraph(
            "Nenhum arquivo foi adicionado a este projeto.",
            FontId::Regular,
            BODY_SIZE,
            GRAY,
        );
        return;
    }
    for f in files {
        l.gap(4.0);
        l.ensure(80.0);
        l.paragraph(
            &format!(
                "Arquivo nº {} — {} — {}",
                f.id,
                f.role.label_pt(),
                or_dash(&f.original_name)
            ),
            FontId::Bold,
            BODY_SIZE,
            ACCENT,
        );
        let file = &f.file;
        let mut ranges: Vec<String> = file
            .segments
            .iter()
            .take(MAX_PDF_SEGMENTS)
            .map(|(start, len)| format!("{} ({})", address(*start), bytes(*len)))
            .collect();
        if file.segments.len() > MAX_PDF_SEGMENTS {
            ranges.push(format!(
                "e mais {} faixa(s)",
                file.segments.len() - MAX_PDF_SEGMENTS
            ));
        }
        let mut rows = vec![
            ("Formato", file.format.label_pt().to_owned(), BLACK),
            ("Tamanho do arquivo", bytes(file.size), BLACK),
            ("Bytes de dados", bytes(file.data_bytes), BLACK),
            ("Faixas de memória", ranges.join("; "), BLACK),
            ("SHA-256", file.sha256.clone(), BLACK),
            ("CRC-32", format!("{:08X}", file.crc32), BLACK),
            (
                "Adicionado em",
                format!(
                    "{} por {}",
                    format_datetime_pt(f.added_at, tz),
                    or_dash(&f.responsible)
                ),
                BLACK,
            ),
        ];
        if !f.label.trim().is_empty() {
            rows.push(("Rótulo", f.label.trim().to_owned(), BLACK));
        }
        if !f.notes.trim().is_empty() {
            rows.push(("Observações", f.notes.trim().to_owned(), BLACK));
        }
        l.fields(&rows);
    }
}

fn integrity_section(l: &mut Layout<'_>, checks: &[StoredFileCheck]) {
    l.section("Integridade das cópias armazenadas", 40.0);
    l.paragraph(
        "Cada arquivo é guardado em duas cópias somente leitura (principal e reserva). Na \
         emissão deste relatório, as duas foram lidas e o SHA-256 foi recalculado.",
        FontId::Regular,
        BODY_SIZE,
        GRAY,
    );
    if checks.is_empty() {
        return;
    }
    let cols = [
        Col {
            header: "SHA-256",
            width: 331.0,
        },
        Col {
            header: "Cópia principal",
            width: 90.0,
        },
        Col {
            header: "Cópia reserva",
            width: 90.28,
        },
    ];
    let rows: Vec<Vec<String>> = checks
        .iter()
        .map(|c| {
            vec![
                c.file.sha256.clone(),
                c.check.primary.label_pt().to_owned(),
                c.check.backup.label_pt().to_owned(),
            ]
        })
        .collect();
    l.table(&cols, &rows);
    if checks.iter().any(|c| !c.check.is_intact()) {
        l.gap(4.0);
        l.paragraph(
            "Atenção: há cópia ausente ou alterada. Nada foi corrigido automaticamente; \
             comparações com esse arquivo são recusadas até que a cópia seja restaurada \
             a partir da cópia íntegra.",
            FontId::Bold,
            BODY_SIZE,
            ATTENTION,
        );
    }
}

fn file_name(files: &[ProjectFile], id: i64) -> String {
    files.iter().find(|f| f.id == id).map_or_else(
        || format!("nº {id}"),
        |f| format!("nº {id} ({})", or_dash(&f.original_name)),
    )
}

fn comparison_section(l: &mut Layout<'_>, c: &RemapComparison, files: &[ProjectFile], tz: i32) {
    l.section(&format!("Comparação nº {}", c.id), 60.0);
    l.fields(&[
        ("Realizada em", format_datetime_pt(c.compared_at, tz), BLACK),
        ("Original (ORI)", file_name(files, c.original_id), BLACK),
        ("Modificado (MOD)", file_name(files, c.modified_id), BLACK),
        ("Bytes alterados", bytes(c.changed_bytes), BLACK),
        ("Só no ORI", bytes(c.only_in_original_bytes), BLACK),
        ("Só no MOD", bytes(c.only_in_modified_bytes), BLACK),
        (
            "Regiões diferentes",
            format_thousands(c.region_count),
            BLACK,
        ),
    ]);
    if c.is_identical() {
        l.gap(4.0);
        l.paragraph(
            "Os dois arquivos têm os mesmos bytes nos mesmos endereços.",
            FontId::Bold,
            BODY_SIZE,
            BLACK,
        );
        return;
    }
    l.gap(4.0);
    l.paragraph(
        "Trechos: até 16 bytes do início de cada região, em hexadecimal. Endereços como \
         gravados no arquivo (arquivos BIN começam no endereço base informado).",
        FontId::Regular,
        BODY_SIZE,
        GRAY,
    );
    let cols = [
        Col {
            header: "Início",
            width: 66.0,
        },
        Col {
            header: "Tamanho",
            width: 58.0,
        },
        Col {
            header: "Tipo",
            width: 81.0,
        },
        Col {
            header: "ORI",
            width: 153.0,
        },
        Col {
            header: "MOD",
            width: 153.28,
        },
    ];
    let rows: Vec<Vec<String>> = c
        .regions
        .iter()
        .take(MAX_PDF_REGIONS)
        .map(|r| {
            let kind = r
                .kind()
                .map_or_else(|_| r.kind.clone(), |k: DiffKind| k.label_pt().to_owned());
            let excerpt = |s: &str| {
                if s.is_empty() {
                    EM_DASH.to_owned()
                } else {
                    s.to_owned()
                }
            };
            vec![
                address(r.start),
                bytes(r.len),
                kind,
                excerpt(&r.original),
                excerpt(&r.modified),
            ]
        })
        .collect();
    l.table(&cols, &rows);
    let listed = rows.len() as u64;
    if c.region_count > listed {
        l.gap(4.0);
        l.paragraph(
            &format!(
                "{} região(ões) não listada(s) neste relatório. Os totais acima incluem \
                 todas; a lista completa gravada sai em `mdn-scan remap history --json`.",
                format_thousands(c.region_count - listed)
            ),
            FontId::Regular,
            BODY_SIZE,
            ATTENTION,
        );
    }
}

fn history_section(l: &mut Layout<'_>, detail: &RemapProjectDetail, tz: i32) {
    l.section("Histórico do projeto (somente acréscimos)", 40.0);
    let cols = [
        Col {
            header: "Data",
            width: 100.0,
        },
        Col {
            header: "Evento",
            width: 100.0,
        },
        Col {
            header: "Responsável",
            width: 90.0,
        },
        Col {
            header: "Detalhe",
            width: 221.28,
        },
    ];
    let rows: Vec<Vec<String>> = detail
        .events
        .iter()
        .map(|e| {
            vec![
                format_datetime_pt(e.at, tz),
                e.kind.label_pt().to_owned(),
                or_dash(&e.responsible),
                or_dash(&e.detail),
            ]
        })
        .collect();
    l.table(&cols, &rows);
}
