//! PDF inspection report (A4, pt-BR).
//!
//! Text uses the embedded Liberation Sans 2.1.5 font (SIL OFL 1.1, see
//! `assets/fonts/LICENSE-LiberationSans.txt`), subset to the glyphs used and
//! written as a CID font with a `ToUnicode` map, so accented Portuguese text
//! renders identically everywhere and can be copied/extracted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pdf_writer::types::{CidFontType, FontFlags, SystemInfo};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use skrifa::charmap::Charmap;
use skrifa::instance::{LocationRef, Size};
use skrifa::metrics::{GlyphMetrics, Metrics};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use subsetter::GlyphRemapper;

use crate::db::now_ms;
use crate::error::{DataError, Result};
use crate::format::{
    format_datetime_pt, format_decimal_pt, format_thousands, format_time_pt, format_utc_offset,
};
use crate::mileage::{
    DistanceUnit, MileageAnalysis, MileageClassification, MileageHistory, MileageObservation,
};
use crate::model::{
    InspectionDetail, InspectionStatus, TimestampMs, VinComparison, Workshop, ecu_info_label,
};
use crate::validate::display_plate;

mod remap;
pub use remap::{REMAP_DISCLAIMER, render_remap_report_at, write_remap_report};

/// Fixed disclaimer printed in the footer of every page.
pub const DISCLAIMER: &str = "Este relatório reflete os dados fornecidos pelos módulos \
     eletrônicos do veículo no instante da leitura. Não substitui a avaliação \
     técnica de um especialista qualificado.";

const REGULAR_TTF: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");
const BOLD_TTF: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Bold.ttf");

// A4 in points.
const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN_X: f32 = 42.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN_X;
const CONTENT_TOP: f32 = PAGE_H - 42.0;
/// Lowest y of the body; the footer lives below.
const CONTENT_BOTTOM: f32 = 96.0;

const BODY_SIZE: f32 = 9.5;
const TABLE_SIZE: f32 = 8.5;
const FOOTER_SIZE: f32 = 7.5;
const LEADING: f32 = 1.3;
const CELL_PAD: f32 = 3.0;

const EM_DASH: &str = "\u{2014}";

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rgb(f32, f32, f32);

const BLACK: Rgb = Rgb(0.0, 0.0, 0.0);
const GRAY: Rgb = Rgb(0.38, 0.38, 0.38);
const RULE: Rgb = Rgb(0.7, 0.7, 0.7);
const BAND: Rgb = Rgb(0.9, 0.92, 0.95);
const HEADER_FILL: Rgb = Rgb(0.82, 0.85, 0.9);
const ACCENT: Rgb = Rgb(0.11, 0.25, 0.45);
const ATTENTION: Rgb = Rgb(0.6, 0.33, 0.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FontId {
    Regular,
    Bold,
}

#[derive(Debug)]
enum Op {
    Text {
        x: f32,
        y: f32,
        font: FontId,
        size: f32,
        color: Rgb,
        text: String,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: Rgb,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        color: Rgb,
    },
}

struct Font {
    data: &'static [u8],
    charmap: Charmap<'static>,
    advances: GlyphMetrics<'static>,
    /// Face-wide metrics, in font units.
    metrics: Metrics,
    /// Font units to PDF glyph space (1/1000 em).
    scale: f32,
    /// Glyph drawn for characters the font lacks: the one for '?'.
    fallback: u16,
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Font")
            .field("len", &self.data.len())
            .finish()
    }
}

impl Font {
    fn load(data: &'static [u8]) -> Result<Self> {
        let font =
            FontRef::new(data).map_err(|e| DataError::Report(format!("embedded font: {e}")))?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        if metrics.units_per_em == 0 {
            return Err(DataError::Report(
                "embedded font: units per em is 0".to_owned(),
            ));
        }
        let charmap = font.charmap();
        let fallback = Self::glyph_id(&charmap, '?').unwrap_or(0);
        Ok(Self {
            data,
            charmap,
            advances: font.glyph_metrics(Size::unscaled(), LocationRef::default()),
            scale: 1000.0 / f32::from(metrics.units_per_em),
            metrics,
            fallback,
        })
    }

    /// Glyph of `c`, if the font has one. TrueType glyph ids are 16-bit,
    /// which is what the subsetter takes.
    fn glyph_id(charmap: &Charmap<'_>, c: char) -> Option<u16> {
        charmap.map(c).and_then(|g| u16::try_from(g.to_u32()).ok())
    }

    fn glyph(&self, c: char) -> u16 {
        Self::glyph_id(&self.charmap, c).unwrap_or(self.fallback)
    }

    fn has_glyph(&self, c: char) -> bool {
        Self::glyph_id(&self.charmap, c).is_some_and(|g| g != 0)
    }

    /// Advance of a glyph in 1/1000 em.
    fn advance(&self, g: u16) -> f32 {
        self.advances.advance_width(GlyphId::from(g)).unwrap_or(0.0) * self.scale
    }

    fn width(&self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|c| self.advance(self.glyph(c)))
            .sum::<f32>()
            * size
            / 1000.0
    }
}

#[derive(Debug)]
struct Fonts {
    regular: Font,
    bold: Font,
}

impl Fonts {
    fn load() -> Result<Self> {
        Ok(Self {
            regular: Font::load(REGULAR_TTF)?,
            bold: Font::load(BOLD_TTF)?,
        })
    }

    fn get(&self, id: FontId) -> &Font {
        match id {
            FontId::Regular => &self.regular,
            FontId::Bold => &self.bold,
        }
    }
}

/// Text as it will be drawn with `font` (see [`crate::pdf_text`]): emoji
/// removed, accents composed, missing characters shown by code point.
fn clean(font: &Font, text: &str) -> String {
    crate::pdf_text::prepare(text, |c| font.has_glyph(c))
}

/// Greedy word wrap; words wider than `max_w` are broken by character.
/// Always returns at least one line.
fn wrap(font: &Font, text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in clean(font, text).split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if font.width(&candidate, size) <= max_w {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // Break a word longer than the line.
            for c in word.chars() {
                line.push(c);
                if font.width(&line, size) > max_w && line.chars().count() > 1 {
                    line.pop();
                    lines.push(std::mem::take(&mut line));
                    line.push(c);
                }
            }
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Table column.
struct Col {
    header: &'static str,
    width: f32,
}

/// Page layout: produces drawing operations, page by page.
struct Layout<'f> {
    fonts: &'f Fonts,
    done: Vec<Vec<Op>>,
    current: Vec<Op>,
    /// Top of the next element.
    y: f32,
    running_header: String,
}

impl<'f> Layout<'f> {
    fn new(fonts: &'f Fonts, running_header: String) -> Self {
        Self {
            fonts,
            done: Vec::new(),
            current: Vec::new(),
            y: CONTENT_TOP,
            running_header,
        }
    }

    fn line_height(size: f32) -> f32 {
        size * LEADING
    }

    fn new_page(&mut self) {
        self.done.push(std::mem::take(&mut self.current));
        self.y = CONTENT_TOP;
        let header = self.running_header.clone();
        self.text(
            MARGIN_X,
            self.y,
            FontId::Regular,
            FOOTER_SIZE,
            GRAY,
            &header,
        );
        self.y -= Self::line_height(FOOTER_SIZE) + 2.0;
        self.rule(0.5);
        self.y -= 10.0;
    }

    /// Starts a new page when less than `h` is left.
    fn ensure(&mut self, h: f32) {
        if self.y - h < CONTENT_BOTTOM {
            self.new_page();
        }
    }

    /// Text with its top at `top`.
    fn text(&mut self, x: f32, top: f32, font: FontId, size: f32, color: Rgb, text: &str) {
        if text.is_empty() {
            return;
        }
        self.current.push(Op::Text {
            x,
            y: top - size * 0.93,
            font,
            size,
            color,
            text: clean(self.fonts.get(font), text),
        });
    }

    fn rule(&mut self, width: f32) {
        self.current.push(Op::Line {
            x1: MARGIN_X,
            y1: self.y,
            x2: PAGE_W - MARGIN_X,
            y2: self.y,
            width,
            color: RULE,
        });
    }

    fn paragraph(&mut self, text: &str, font: FontId, size: f32, color: Rgb) {
        let lh = Self::line_height(size);
        for line in wrap(self.fonts.get(font), text, size, CONTENT_W) {
            self.ensure(lh);
            self.text(MARGIN_X, self.y, font, size, color, &line);
            self.y -= lh;
        }
    }

    fn gap(&mut self, h: f32) {
        self.y -= h;
    }

    /// Section title on a band; kept together with at least `keep` points of
    /// content.
    fn section(&mut self, title: &str, keep: f32) {
        let h = 17.0;
        self.gap(8.0);
        self.ensure(h + keep);
        self.current.push(Op::Rect {
            x: MARGIN_X,
            y: self.y - h,
            w: CONTENT_W,
            h,
            fill: BAND,
        });
        self.text(
            MARGIN_X + 5.0,
            self.y - 4.0,
            FontId::Bold,
            10.5,
            ACCENT,
            title,
        );
        self.y -= h + 5.0;
    }

    /// Label/value rows (label in bold on the left). A label wider than its
    /// column wraps inside it instead of running into the value.
    fn fields(&mut self, rows: &[(&str, String, Rgb)]) {
        let label_w = 150.0;
        let gutter = 8.0;
        let value_w = CONTENT_W - label_w;
        let lh = Self::line_height(BODY_SIZE);
        for (label, value, color) in rows {
            let labels = wrap(&self.fonts.bold, label, BODY_SIZE, label_w - gutter);
            let values = wrap(&self.fonts.regular, value, BODY_SIZE, value_w);
            for i in 0..labels.len().max(values.len()) {
                self.ensure(lh);
                if let Some(label) = labels.get(i) {
                    self.text(MARGIN_X, self.y, FontId::Bold, BODY_SIZE, BLACK, label);
                }
                if let Some(value) = values.get(i) {
                    self.text(
                        MARGIN_X + label_w,
                        self.y,
                        FontId::Regular,
                        BODY_SIZE,
                        *color,
                        value,
                    );
                }
                self.y -= lh;
            }
        }
    }

    fn table_header(&mut self, cols: &[Col]) {
        let lh = Self::line_height(TABLE_SIZE);
        let h = lh + 2.0 * CELL_PAD;
        self.current.push(Op::Rect {
            x: MARGIN_X,
            y: self.y - h,
            w: CONTENT_W,
            h,
            fill: HEADER_FILL,
        });
        let mut x = MARGIN_X;
        for col in cols {
            self.text(
                x + CELL_PAD,
                self.y - CELL_PAD,
                FontId::Bold,
                TABLE_SIZE,
                BLACK,
                col.header,
            );
            x += col.width;
        }
        self.y -= h;
    }

    /// Table with wrapped cells; the header is repeated on every page.
    fn table(&mut self, cols: &[Col], rows: &[Vec<String>]) {
        let lh = Self::line_height(TABLE_SIZE);
        let header_h = lh + 2.0 * CELL_PAD;
        // Tallest row that fits on an empty page under the header.
        let max_lines = ((CONTENT_TOP - 30.0 - CONTENT_BOTTOM - header_h - 2.0 * CELL_PAD) / lh)
            .floor()
            .max(1.0) as usize;
        self.ensure(header_h + lh + 2.0 * CELL_PAD);
        self.table_header(cols);
        for (index, row) in rows.iter().enumerate() {
            let mut cells: Vec<Vec<String>> = cols
                .iter()
                .zip(row)
                .map(|(col, value)| {
                    wrap(
                        &self.fonts.regular,
                        value,
                        TABLE_SIZE,
                        col.width - 2.0 * CELL_PAD,
                    )
                })
                .collect();
            for cell in &mut cells {
                if cell.len() > max_lines {
                    cell.truncate(max_lines);
                    if let Some(last) = cell.last_mut() {
                        last.push('…');
                    }
                }
            }
            let n_lines = cells.iter().map(Vec::len).max().unwrap_or(1);
            let h = n_lines as f32 * lh + 2.0 * CELL_PAD;
            if self.y - h < CONTENT_BOTTOM {
                self.new_page();
                self.table_header(cols);
            }
            if index % 2 == 1 {
                self.current.push(Op::Rect {
                    x: MARGIN_X,
                    y: self.y - h,
                    w: CONTENT_W,
                    h,
                    fill: Rgb(0.965, 0.965, 0.965),
                });
            }
            let mut x = MARGIN_X;
            for (col, cell) in cols.iter().zip(&cells) {
                let mut top = self.y - CELL_PAD;
                for line in cell {
                    self.text(x + CELL_PAD, top, FontId::Regular, TABLE_SIZE, BLACK, line);
                    top -= lh;
                }
                x += col.width;
            }
            self.y -= h;
            self.current.push(Op::Line {
                x1: MARGIN_X,
                y1: self.y,
                x2: PAGE_W - MARGIN_X,
                y2: self.y,
                width: 0.3,
                color: RULE,
            });
        }
    }

    fn finish(mut self) -> Vec<Vec<Op>> {
        self.done.push(self.current);
        self.done
    }
}

fn or_dash(s: &str) -> String {
    if s.trim().is_empty() {
        EM_DASH.to_owned()
    } else {
        s.trim().to_owned()
    }
}

/// Renders the inspection report as PDF bytes, stamped with the current
/// time.
///
/// # Errors
/// [`DataError::Report`] if the embedded font cannot be processed.
pub fn render_inspection_report(detail: &InspectionDetail, workshop: &Workshop) -> Result<Vec<u8>> {
    render_inspection_report_at(detail, workshop, now_ms())
}

/// Renders the report and writes it to `path`.
///
/// # Errors
/// [`DataError::Report`] or [`DataError::Io`].
pub fn write_inspection_report(
    detail: &InspectionDetail,
    workshop: &Workshop,
    path: impl AsRef<Path>,
) -> Result<()> {
    let bytes = render_inspection_report(detail, workshop)?;
    let path = path.as_ref();
    std::fs::write(path, bytes).map_err(|source| DataError::Io {
        path: path.to_owned(),
        source,
    })
}

/// [`render_inspection_report`] with an explicit issue time (reproducible
/// output).
///
/// # Errors
/// [`DataError::Report`] if the embedded font cannot be processed.
pub fn render_inspection_report_at(
    detail: &InspectionDetail,
    workshop: &Workshop,
    generated_at: TimestampMs,
) -> Result<Vec<u8>> {
    let fonts = Fonts::load()?;
    let tz = workshop.utc_offset_minutes;
    let insp = &detail.inspection;
    let veh = &detail.vehicle;
    let plate = display_plate(&veh.plate);
    let workshop_name = workshop_name(workshop);

    let running = format!(
        "{workshop_name} — Relatório de diagnóstico — Placa {plate} — Inspeção nº {} (continuação)",
        insp.id
    );
    let mut l = Layout::new(&fonts, running);
    workshop_header(&mut l, workshop);
    l.text(
        MARGIN_X,
        l.y,
        FontId::Bold,
        14.0,
        BLACK,
        "Relatório de Diagnóstico Veicular (OBD-II)",
    );
    l.y -= Layout::line_height(14.0);
    l.paragraph(
        &format!(
            "Inspeção nº {} · Placa {plate} · Emitido em {} ({})",
            insp.id,
            format_datetime_pt(generated_at, tz),
            format_utc_offset(tz)
        ),
        FontId::Regular,
        BODY_SIZE,
        GRAY,
    );

    // Vehicle.
    let make_model = format!("{} {}", veh.make, veh.model);
    l.section("Veículo", 40.0);
    l.fields(&[
        ("Placa", plate.clone(), BLACK),
        ("Marca / modelo", or_dash(&make_model), BLACK),
        (
            "Ano modelo",
            veh.model_year
                .map_or_else(|| EM_DASH.to_owned(), |y| y.to_string()),
            BLACK,
        ),
        ("Motor", or_dash(&veh.engine), BLACK),
        (
            "Combustível",
            veh.fuel
                .map_or_else(|| EM_DASH.to_owned(), |f| f.label_pt().to_owned()),
            BLACK,
        ),
        ("Cor", or_dash(&veh.color), BLACK),
        ("Proprietário", or_dash(&veh.owner_name), BLACK),
        ("Telefone", or_dash(&veh.owner_phone), BLACK),
    ]);

    // Session.
    let adapter = [insp.adapter_description.trim(), insp.adapter_version.trim()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ");
    l.section("Sessão de diagnóstico", 40.0);
    l.fields(&[
        (
            "Início",
            format!(
                "{} ({})",
                format_datetime_pt(insp.started_at, tz),
                format_utc_offset(tz)
            ),
            BLACK,
        ),
        (
            "Término",
            insp.finished_at
                .map_or_else(|| EM_DASH.to_owned(), |t| format_datetime_pt(t, tz)),
            BLACK,
        ),
        ("Situação", insp.status.label_pt().to_owned(), BLACK),
        (
            "Odômetro (informado)",
            insp.odometer_km_reported.map_or_else(
                || "Não informado".to_owned(),
                |km| {
                    format!(
                        "{} km (valor informado pelo mecânico)",
                        format_thousands(km.into())
                    )
                },
            ),
            BLACK,
        ),
        ("Adaptador", or_dash(&adapter), BLACK),
        ("Conexão", or_dash(&insp.transport), BLACK),
        ("Protocolo", or_dash(&insp.protocol), BLACK),
        (
            "Tensão da bateria",
            insp.battery_voltage.map_or_else(
                || "Não medida".to_owned(),
                |v| format!("{} V (medida pelo adaptador)", format_decimal_pt(v)),
            ),
            BLACK,
        ),
    ]);

    // Identification and MIL.
    let comparison = detail.vin_comparison();
    let vin_color = match comparison {
        VinComparison::Match => BLACK,
        VinComparison::Divergent => ATTENTION,
        VinComparison::NotRead | VinComparison::NotRegistered => GRAY,
    };
    let vin_result = comparison.label_pt().to_owned();
    let mil = match insp.mil_on {
        Some(true) => "Acesa".to_owned(),
        Some(false) => "Apagada".to_owned(),
        None => "Não informado".to_owned(),
    };
    l.section("Identificação e luz de anomalia", 40.0);
    l.fields(&[
        (
            "VIN cadastrado",
            veh.vin
                .clone()
                .unwrap_or_else(|| "Não cadastrado".to_owned()),
            BLACK,
        ),
        (
            "VIN lido do módulo",
            insp.vin_read_from_ecu
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "Não lido".to_owned()),
            BLACK,
        ),
        ("Comparação", vin_result, vin_color),
        ("Luz de anomalia (MIL)", mil, BLACK),
        (
            "Códigos informados pelo módulo",
            insp.dtc_count_reported
                .map_or_else(|| EM_DASH.to_owned(), |n| n.to_string()),
            BLACK,
        ),
    ]);

    // DTCs.
    l.section("Códigos de falha (DTC)", 40.0);
    if detail.dtcs.is_empty() {
        let text = if insp.status == InspectionStatus::InProgress {
            "Nenhum código de falha registrado até agora."
        } else {
            "Nenhum código de falha registrado nesta leitura."
        };
        l.paragraph(text, FontId::Regular, BODY_SIZE, BLACK);
    } else {
        let rows: Vec<Vec<String>> = detail
            .dtcs
            .iter()
            .map(|d| {
                vec![
                    d.code.clone(),
                    d.kind.label_pt().to_owned(),
                    d.ecu_address.clone(),
                    d.description_text().to_owned(),
                ]
            })
            .collect();
        l.table(
            &[
                Col {
                    header: "Código",
                    width: 52.0,
                },
                Col {
                    header: "Tipo",
                    width: 70.0,
                },
                Col {
                    header: "Módulo",
                    width: 48.0,
                },
                Col {
                    header: "Descrição",
                    width: CONTENT_W - 170.0,
                },
            ],
            &rows,
        );
    }

    // Readings.
    l.section("Leituras", 40.0);
    if detail.readings.is_empty() {
        l.paragraph(
            "Nenhuma leitura registrada.",
            FontId::Regular,
            BODY_SIZE,
            BLACK,
        );
    } else {
        let rows: Vec<Vec<String>> = detail
            .readings
            .iter()
            .map(|r| {
                let text = r
                    .text_value
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty());
                let value = match (r.value, text) {
                    (Some(v), Some(t)) => format!("{} ({t})", format_decimal_pt(v)),
                    (Some(v), None) => format_decimal_pt(v),
                    (None, Some(t)) => t.to_owned(),
                    (None, None) => EM_DASH.to_owned(),
                };
                vec![
                    format_time_pt(r.captured_at, tz),
                    r.ecu_address.clone(),
                    format!("{:02X} / {:02X}", r.service, r.pid),
                    or_dash(&r.name),
                    value,
                    r.unit.clone(),
                ]
            })
            .collect();
        l.table(
            &[
                Col {
                    header: "Horário",
                    width: 52.0,
                },
                Col {
                    header: "Módulo",
                    width: 48.0,
                },
                Col {
                    header: "Serv. / PID",
                    width: 58.0,
                },
                Col {
                    header: "Parâmetro",
                    width: CONTENT_W - 318.0,
                },
                Col {
                    header: "Valor",
                    width: 105.0,
                },
                Col {
                    header: "Unidade",
                    width: 55.0,
                },
            ],
            &rows,
        );
    }

    // ECU identification.
    if !detail.ecu_info.is_empty() {
        l.section("Identificação dos módulos", 40.0);
        let rows: Vec<Vec<String>> = detail
            .ecu_info
            .iter()
            .map(|e| {
                vec![
                    e.ecu_address.clone(),
                    ecu_info_label(&e.key).to_owned(),
                    or_dash(&e.value),
                ]
            })
            .collect();
        l.table(
            &[
                Col {
                    header: "Módulo",
                    width: 55.0,
                },
                Col {
                    header: "Informação",
                    width: 200.0,
                },
                Col {
                    header: "Valor",
                    width: CONTENT_W - 255.0,
                },
            ],
            &rows,
        );
    }

    // Scan warnings.
    if !detail.warnings.is_empty() {
        l.section("Avisos da leitura", 20.0);
        for warning in &detail.warnings {
            l.paragraph(&format!("• {warning}"), FontId::Regular, BODY_SIZE, GRAY);
        }
    }

    // Notes.
    l.section("Observações", 20.0);
    let notes = insp.notes.trim();
    l.paragraph(
        if notes.is_empty() {
            "Sem observações."
        } else {
            notes
        },
        FontId::Regular,
        BODY_SIZE,
        BLACK,
    );

    let title = format!(
        "Relatório de diagnóstico — {plate} — inspeção nº {}",
        insp.id
    );
    finish_document(&fonts, l, generated_at, tz, &title)
}

/// Name at the top of the reports: the workshop's when registered; otherwise
/// the report is generic and carries the program's name.
fn workshop_name(workshop: &Workshop) -> String {
    if workshop.name.trim().is_empty() {
        "MDN Scan".to_owned()
    } else {
        workshop.name.trim().to_owned()
    }
}

/// Workshop name, address, phone and technician, then a rule.
fn workshop_header(l: &mut Layout<'_>, workshop: &Workshop) {
    l.text(
        MARGIN_X,
        l.y,
        FontId::Bold,
        15.0,
        ACCENT,
        &workshop_name(workshop),
    );
    l.y -= Layout::line_height(15.0);
    for line in [workshop.address.trim(), workshop.phone.trim()] {
        if !line.is_empty() {
            l.paragraph(line, FontId::Regular, BODY_SIZE, GRAY);
        }
    }
    if !workshop.technician_name.trim().is_empty() {
        l.paragraph(
            &format!("Técnico responsável: {}", workshop.technician_name.trim()),
            FontId::Regular,
            BODY_SIZE,
            GRAY,
        );
    }
    l.gap(4.0);
    l.rule(1.0);
    l.gap(10.0);
}

/// Adds the footer (disclaimer, issue date, page numbers) to every page and
/// writes the PDF.
fn finish_document(
    fonts: &Fonts,
    l: Layout<'_>,
    generated_at: TimestampMs,
    tz: i32,
    title: &str,
) -> Result<Vec<u8>> {
    finish_document_with(fonts, l, generated_at, tz, title, DISCLAIMER)
}

/// [`finish_document`] with another footer disclaimer (reports that do not
/// come from a reading of the vehicle's modules).
fn finish_document_with(
    fonts: &Fonts,
    l: Layout<'_>,
    generated_at: TimestampMs,
    tz: i32,
    title: &str,
    disclaimer: &str,
) -> Result<Vec<u8>> {
    let mut pages = l.finish();
    let total = pages.len();
    let footer_lines = wrap(&fonts.regular, disclaimer, FOOTER_SIZE, CONTENT_W);
    let issued = format!(
        "Emitido em {} ({}) · MDN Scan {}",
        format_datetime_pt(generated_at, tz),
        format_utc_offset(tz),
        crate::version()
    );
    for (index, page) in pages.iter_mut().enumerate() {
        add_footer(page, fonts, &footer_lines, &issued, index + 1, total);
    }
    write_pdf(fonts, &pages, title)
}

// ------------------------------------------------------ mileage report --

/// Renders the mileage integrity report of a vehicle as PDF bytes.
///
/// The report keeps three kinds of content apart: **electronic evidence**
/// (values read from modules, with their raw bytes), **declared information**
/// (values typed by people or taken from documents) and the **system
/// inference** (classification and findings of the rules), which is never
/// presented as a proof of tampering.
///
/// # Errors
/// [`DataError::Report`] if the embedded font cannot be processed.
pub fn render_mileage_report_at(
    history: &MileageHistory,
    analysis: &MileageAnalysis,
    workshop: &Workshop,
    generated_at: TimestampMs,
) -> Result<Vec<u8>> {
    let fonts = Fonts::load()?;
    let tz = workshop.utc_offset_minutes;
    let veh = &history.vehicle;
    let plate = display_plate(&veh.plate);
    let running = format!(
        "{} — Integridade de quilometragem — Placa {plate} (continuação)",
        workshop_name(workshop)
    );
    let mut l = Layout::new(&fonts, running);
    workshop_header(&mut l, workshop);
    l.text(
        MARGIN_X,
        l.y,
        FontId::Bold,
        14.0,
        BLACK,
        "Relatório de Integridade de Quilometragem",
    );
    l.y -= Layout::line_height(14.0);
    let number = analysis.id.map_or_else(
        || "Análise não gravada".to_owned(),
        |id| format!("Análise nº {id}"),
    );
    l.paragraph(
        &format!(
            "{number} · Placa {plate} · Emitido em {} ({})",
            format_datetime_pt(generated_at, tz),
            format_utc_offset(tz)
        ),
        FontId::Regular,
        BODY_SIZE,
        GRAY,
    );

    mileage_vehicle_section(&mut l, history, &plate);
    mileage_analysis_section(&mut l, analysis, tz);
    mileage_evidence_sections(&mut l, history, tz);
    mileage_modules_section(&mut l, history);
    mileage_findings_section(&mut l, analysis);
    mileage_limitations_section(&mut l, analysis);

    l.section("Conclusão (inferência do sistema)", 30.0);
    l.paragraph(
        &format!(
            "{}. {} Esta conclusão foi obtida por regras automáticas (versão {}) aplicadas \
             aos registros acima; não é laudo pericial nem prova de adulteração e deve ser \
             confirmada por inspeção física do veículo e dos documentos.",
            analysis.classification.label_pt(),
            analysis.justification,
            analysis.rules_version
        ),
        FontId::Regular,
        BODY_SIZE,
        BLACK,
    );

    let title = format!("Integridade de quilometragem — {plate}");
    finish_document(&fonts, l, generated_at, tz, &title)
}

/// Renders the mileage report (stamped now) and writes it to `path`.
///
/// # Errors
/// [`DataError::Report`] or [`DataError::Io`].
pub fn write_mileage_report(
    history: &MileageHistory,
    analysis: &MileageAnalysis,
    workshop: &Workshop,
    path: impl AsRef<Path>,
) -> Result<()> {
    let bytes = render_mileage_report_at(history, analysis, workshop, now_ms())?;
    let path = path.as_ref();
    std::fs::write(path, bytes).map_err(|source| DataError::Io {
        path: path.to_owned(),
        source,
    })
}

/// Value as given (one decimal when it has one) and unit; miles also in km.
fn mileage_value(o: &MileageObservation) -> String {
    let unit = o.unit.as_str();
    let tenths = (o.value * 10.0).round();
    let text = if tenths % 10.0 == 0.0 {
        format!("{} {unit}", format_thousands(u64::from(o.km_as_given())))
    } else {
        format!(
            "{},{} {unit}",
            format_thousands(u64::from(o.km_as_given())),
            (tenths % 10.0).abs()
        )
    };
    if o.unit == DistanceUnit::Mi {
        format!("{text} ({} km)", format_thousands(u64::from(o.km)))
    } else {
        text
    }
}

fn observed(o: &MileageObservation, tz: i32) -> String {
    o.observed_at
        .map_or_else(|| "Sem data".to_owned(), |t| format_datetime_pt(t, tz))
}

fn mileage_vehicle_section(l: &mut Layout<'_>, history: &MileageHistory, plate: &str) {
    let veh = &history.vehicle;
    let make_model = format!("{} {}", veh.make, veh.model);
    l.section("Veículo", 40.0);
    l.fields(&[
        ("Placa", plate.to_owned(), BLACK),
        ("Marca / modelo", or_dash(&make_model), BLACK),
        (
            "Ano modelo",
            veh.model_year
                .map_or_else(|| EM_DASH.to_owned(), |y| y.to_string()),
            BLACK,
        ),
        (
            "VIN cadastrado",
            veh.vin
                .clone()
                .unwrap_or_else(|| "Não cadastrado".to_owned()),
            BLACK,
        ),
    ]);
}

fn mileage_analysis_section(l: &mut Layout<'_>, a: &MileageAnalysis, tz: i32) {
    let color = match a.classification {
        MileageClassification::Consistent | MileageClassification::InsufficientData => BLACK,
        _ => ATTENTION,
    };
    l.section("Resultado da análise (inferência do sistema)", 40.0);
    l.fields(&[
        (
            "Data da análise",
            format!(
                "{} ({})",
                format_datetime_pt(a.analyzed_at, tz),
                format_utc_offset(tz)
            ),
            BLACK,
        ),
        (
            "Classificação",
            a.classification.label_pt().to_owned(),
            color,
        ),
        (
            "Quilometragem mais recente",
            a.latest_km.map_or_else(
                || "Nenhum registro com data".to_owned(),
                |km| {
                    format!(
                        "{} km (registro nº {})",
                        format_thousands(u64::from(km)),
                        a.latest_observation_id.unwrap_or_default()
                    )
                },
            ),
            BLACK,
        ),
        (
            "Registros comparados",
            a.observations_used.len().to_string(),
            BLACK,
        ),
        (
            "Regras",
            format!(
                "versão {}, tolerância de {} km",
                a.rules_version, a.tolerance_km
            ),
            BLACK,
        ),
    ]);
    l.paragraph(&a.justification, FontId::Regular, BODY_SIZE, BLACK);
}

fn mileage_evidence_sections(l: &mut Layout<'_>, history: &MileageHistory, tz: i32) {
    let (electronic, declared): (Vec<&MileageObservation>, Vec<&MileageObservation>) = history
        .observations
        .iter()
        .partition(|o| !o.source.is_declared());

    l.section("Evidências eletrônicas (lidas dos módulos)", 40.0);
    if electronic.is_empty() {
        l.paragraph(
            "Nenhuma leitura eletrônica registrada.",
            FontId::Regular,
            BODY_SIZE,
            GRAY,
        );
    } else {
        let rows: Vec<Vec<String>> = electronic
            .iter()
            .map(|o| {
                vec![
                    o.id.to_string(),
                    observed(o, tz),
                    mileage_value(o),
                    format!(
                        "{} (PID {:02X})",
                        o.quantity.label_pt(),
                        o.pid.unwrap_or_default()
                    ),
                    o.module_label(),
                    o.raw_response.clone(),
                    o.confidence().label_pt().to_owned(),
                ]
            })
            .collect();
        l.table(
            &[
                Col {
                    header: "Nº",
                    width: 28.0,
                },
                Col {
                    header: "Data",
                    width: 72.0,
                },
                Col {
                    header: "Valor",
                    width: 70.0,
                },
                Col {
                    header: "Grandeza",
                    width: 110.0,
                },
                Col {
                    header: "Módulo",
                    width: 62.0,
                },
                Col {
                    header: "Resposta bruta",
                    width: 109.0,
                },
                Col {
                    header: "Confiança",
                    width: CONTENT_W - 451.0,
                },
            ],
            &rows,
        );
    }

    l.section("Informações declaradas (pessoas e documentos)", 40.0);
    if declared.is_empty() {
        l.paragraph(
            "Nenhum valor declarado registrado.",
            FontId::Regular,
            BODY_SIZE,
            GRAY,
        );
    } else {
        let rows: Vec<Vec<String>> = declared
            .iter()
            .map(|o| {
                vec![
                    o.id.to_string(),
                    observed(o, tz),
                    mileage_value(o),
                    o.source.label_pt().to_owned(),
                    or_dash(&o.origin),
                    or_dash(&o.reference),
                    o.confidence().label_pt().to_owned(),
                ]
            })
            .collect();
        l.table(
            &[
                Col {
                    header: "Nº",
                    width: 28.0,
                },
                Col {
                    header: "Data",
                    width: 72.0,
                },
                Col {
                    header: "Valor",
                    width: 70.0,
                },
                Col {
                    header: "Fonte",
                    width: 90.0,
                },
                Col {
                    header: "Origem",
                    width: 95.0,
                },
                Col {
                    header: "Referência",
                    width: 96.0,
                },
                Col {
                    header: "Confiança",
                    width: CONTENT_W - 451.0,
                },
            ],
            &rows,
        );
    }
    l.paragraph(
        "Confiança: Alta = leitura eletrônica com data cuja resposta bruta confere com o \
         valor; Média = valor com data informado em inspeção ou com documento de referência; \
         Baixa = demais casos. É uma categoria com critérios fixos, não uma probabilidade.",
        FontId::Regular,
        FOOTER_SIZE,
        GRAY,
    );
}

fn mileage_modules_section(l: &mut Layout<'_>, history: &MileageHistory) {
    let mut modules: BTreeMap<String, (usize, BTreeSet<String>)> = BTreeMap::new();
    for o in &history.observations {
        let entry = modules.entry(o.module_label()).or_default();
        entry.0 += 1;
        if !o.protocol.trim().is_empty() {
            entry.1.insert(o.protocol.trim().to_owned());
        }
    }
    l.section("Módulos e origens", 20.0);
    if modules.is_empty() {
        l.paragraph("Nenhum registro.", FontId::Regular, BODY_SIZE, GRAY);
    }
    for (module, (count, protocols)) in &modules {
        let protocols = if protocols.is_empty() {
            String::new()
        } else {
            format!(
                " — protocolo: {}",
                protocols.iter().cloned().collect::<Vec<_>>().join(", ")
            )
        };
        l.paragraph(
            &format!("• {module}: {count} registro(s){protocols}"),
            FontId::Regular,
            BODY_SIZE,
            BLACK,
        );
    }
}

fn mileage_findings_section(l: &mut Layout<'_>, a: &MileageAnalysis) {
    l.section("Inconsistências encontradas (inferência do sistema)", 30.0);
    if a.inconsistencies.is_empty() {
        l.paragraph(
            "Nenhuma inconsistência encontrada pelas regras.",
            FontId::Regular,
            BODY_SIZE,
            BLACK,
        );
    }
    for f in &a.inconsistencies {
        let ids = f
            .observation_ids
            .iter()
            .map(|id| format!("nº {id}"))
            .collect::<Vec<_>>()
            .join(", ");
        l.paragraph(
            &format!(
                "{} — registros {ids} — confiança {}",
                f.kind.label_pt(),
                f.confidence.label_pt().to_lowercase()
            ),
            FontId::Bold,
            BODY_SIZE,
            ATTENTION,
        );
        l.paragraph(&f.justification, FontId::Regular, BODY_SIZE, BLACK);
        if !f.possible_explanations.is_empty() {
            l.paragraph(
                &format!(
                    "Possíveis explicações legítimas: {}.",
                    f.possible_explanations.join("; ")
                ),
                FontId::Regular,
                BODY_SIZE,
                GRAY,
            );
        }
        l.gap(3.0);
    }
    if !a.observations_excluded.is_empty() {
        l.section("Registros fora da comparação", 20.0);
        for e in &a.observations_excluded {
            l.paragraph(
                &format!("• Registro nº {}: {}", e.observation_id, e.reason),
                FontId::Regular,
                BODY_SIZE,
                BLACK,
            );
        }
    }
}

fn mileage_limitations_section(l: &mut Layout<'_>, a: &MileageAnalysis) {
    l.section("Limitações", 20.0);
    for item in &a.limitations {
        l.paragraph(&format!("• {item}"), FontId::Regular, BODY_SIZE, BLACK);
    }
}

fn add_footer(
    page: &mut Vec<Op>,
    fonts: &Fonts,
    lines: &[String],
    issued: &str,
    n: usize,
    total: usize,
) {
    let lh = FOOTER_SIZE * LEADING;
    let mut y = CONTENT_BOTTOM - 10.0;
    page.push(Op::Line {
        x1: MARGIN_X,
        y1: y,
        x2: PAGE_W - MARGIN_X,
        y2: y,
        width: 0.5,
        color: RULE,
    });
    y -= 6.0;
    for line in lines {
        page.push(Op::Text {
            x: MARGIN_X,
            y: y - FOOTER_SIZE * 0.93,
            font: FontId::Regular,
            size: FOOTER_SIZE,
            color: GRAY,
            text: line.clone(),
        });
        y -= lh;
    }
    y -= 3.0;
    page.push(Op::Text {
        x: MARGIN_X,
        y: y - FOOTER_SIZE * 0.93,
        font: FontId::Regular,
        size: FOOTER_SIZE,
        color: GRAY,
        text: issued.to_owned(),
    });
    let page_label = format!("Página {n} de {total}");
    let w = fonts.bold.width(&page_label, FOOTER_SIZE);
    page.push(Op::Text {
        x: PAGE_W - MARGIN_X - w,
        y: y - FOOTER_SIZE * 0.93,
        font: FontId::Bold,
        size: FOOTER_SIZE,
        color: GRAY,
        text: page_label,
    });
}

/// Glyphs used by one font: subset remapping and Unicode mapping.
struct GlyphSet {
    remapper: GlyphRemapper,
    /// new glyph id -> character (for ToUnicode).
    unicode: BTreeMap<u16, char>,
}

impl GlyphSet {
    fn collect(font: &Font, id: FontId, pages: &[Vec<Op>]) -> Self {
        let mut old: BTreeMap<u16, char> = BTreeMap::new();
        for op in pages.iter().flatten() {
            if let Op::Text { font: f, text, .. } = op
                && *f == id
            {
                for c in text.chars() {
                    // A character drawn with the fallback glyph is extracted
                    // as what is visible ('?'), never as the original one, so
                    // copying text gives what the page shows. (Text is
                    // prepared first, so the fallback is a last resort.)
                    let drawn = if font.has_glyph(c) { c } else { '?' };
                    old.entry(font.glyph(c)).or_insert(drawn);
                }
            }
        }
        let mut remapper = GlyphRemapper::new();
        let mut unicode = BTreeMap::new();
        for (gid, c) in old {
            let new = remapper.remap(gid);
            if gid != 0 {
                unicode.insert(new, c);
            }
        }
        Self { remapper, unicode }
    }

    fn encode(&self, font: &Font, text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() * 2);
        for c in text.chars() {
            let new = self.remapper.get(font.glyph(c)).unwrap_or(0);
            out.extend_from_slice(&new.to_be_bytes());
        }
        out
    }
}

fn write_pdf(fonts: &Fonts, pages: &[Vec<Op>], title: &str) -> Result<Vec<u8>> {
    let mut next = 1;
    let mut alloc = || {
        let r = Ref::new(next);
        next += 1;
        r
    };
    let catalog_id = alloc();
    let tree_id = alloc();
    let info_id = alloc();
    let font_ids = [
        (FontId::Regular, alloc(), b"F1"),
        (FontId::Bold, alloc(), b"F2"),
    ];
    let page_ids: Vec<(Ref, Ref)> = pages.iter().map(|_| (alloc(), alloc())).collect();

    let mut pdf = Pdf::new();
    pdf.catalog(catalog_id).pages(tree_id);
    pdf.document_info(info_id)
        .title(TextStr(title))
        .creator(TextStr("MDN Scan"))
        .producer(TextStr("MDN Scan ext-data"));
    pdf.pages(tree_id)
        .kids(page_ids.iter().map(|(p, _)| *p))
        .count(i32::try_from(page_ids.len()).unwrap_or(i32::MAX));

    let sets: Vec<GlyphSet> = font_ids
        .iter()
        .map(|(id, _, _)| GlyphSet::collect(fonts.get(*id), *id, pages))
        .collect();

    for ((id, type0_ref, _), set) in font_ids.iter().zip(&sets) {
        let font = fonts.get(*id);
        let (cid_ref, desc_ref, file_ref, cmap_ref) = (alloc(), alloc(), alloc(), alloc());
        let base: &[u8] = match id {
            FontId::Regular => b"MDNAAA+LiberationSans",
            FontId::Bold => b"MDNAAB+LiberationSans-Bold",
        };
        let system_info = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };
        pdf.type0_font(*type0_ref)
            .base_font(Name(base))
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid_ref)
            .to_unicode(cmap_ref);

        let widths: Vec<f32> = set
            .remapper
            .remapped_gids()
            .map(|old| font.advance(old))
            .collect();
        let mut cid = pdf.cid_font(cid_ref);
        cid.subtype(CidFontType::Type2)
            .base_font(Name(base))
            .system_info(system_info)
            .font_descriptor(desc_ref)
            .cid_to_gid_map_predefined(Name(b"Identity"));
        cid.widths().consecutive(0, widths);
        cid.finish();

        let s = font.scale;
        let m = &font.metrics;
        // Font::load refused a font without a head table (units per em 0),
        // so the bounds are always there.
        let bbox = m.bounds.unwrap_or_default();
        let cap = m.cap_height.unwrap_or(m.ascent);
        pdf.font_descriptor(desc_ref)
            .name(Name(base))
            .flags(FontFlags::NON_SYMBOLIC)
            .bbox(Rect::new(
                bbox.x_min * s,
                bbox.y_min * s,
                bbox.x_max * s,
                bbox.y_max * s,
            ))
            .italic_angle(m.italic_angle)
            .ascent(m.ascent * s)
            .descent(m.descent * s)
            .cap_height(cap * s)
            .stem_v(if *id == FontId::Bold { 140.0 } else { 80.0 })
            .font_file2(file_ref);

        let subset = subsetter::subset(font.data, 0, &set.remapper)
            .map_err(|e| DataError::Report(format!("font subset: {e:?}")))?;
        pdf.stream(file_ref, &subset).pair(
            Name(b"Length1"),
            i32::try_from(subset.len()).unwrap_or(i32::MAX),
        );

        let mut cmap = pdf_writer::types::UnicodeCmap::new(Name(b"MDN-UCS"), system_info);
        for (gid, c) in &set.unicode {
            cmap.pair(*gid, *c);
        }
        pdf.cmap(cmap_ref, &cmap.finish());
    }

    for (ops, (page_ref, content_ref)) in pages.iter().zip(&page_ids) {
        let mut content = Content::new();
        for op in ops {
            match op {
                Op::Rect { x, y, w, h, fill } => {
                    content
                        .set_fill_rgb(fill.0, fill.1, fill.2)
                        .rect(*x, *y, *w, *h)
                        .fill_nonzero();
                }
                Op::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width,
                    color,
                } => {
                    content
                        .set_stroke_rgb(color.0, color.1, color.2)
                        .set_line_width(*width)
                        .move_to(*x1, *y1)
                        .line_to(*x2, *y2)
                        .stroke();
                }
                Op::Text {
                    x,
                    y,
                    font,
                    size,
                    color,
                    text,
                } => {
                    let (index, name) = match font {
                        FontId::Regular => (0, Name(b"F1")),
                        FontId::Bold => (1, Name(b"F2")),
                    };
                    let Some(set) = sets.get(index) else { continue };
                    let bytes = set.encode(fonts.get(*font), text);
                    content
                        .begin_text()
                        .set_fill_rgb(color.0, color.1, color.2)
                        .set_font(name, *size)
                        .next_line(*x, *y)
                        .show(Str(&bytes))
                        .end_text();
                }
            }
        }
        let data = content.finish();
        pdf.stream(*content_ref, &data);

        let mut page = pdf.page(*page_ref);
        page.media_box(Rect::new(0.0, 0.0, PAGE_W, PAGE_H))
            .parent(tree_id)
            .contents(*content_ref);
        let mut resources = page.resources();
        let mut fonts_dict = resources.fonts();
        for (_, type0_ref, name) in &font_ids {
            fonts_dict.pair(Name(*name), *type0_ref);
        }
    }

    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// Values ttf-parser read from the embedded fonts before the move to
    /// skrifa (RUSTSEC-2026-0192). A change here moves or resizes text in
    /// every report.
    #[test]
    fn embedded_font_metrics_are_unchanged() {
        // (font, head bbox, advance of 'A', advance of '?', width of a 10 pt
        // line), advances and bbox in font units.
        for (data, bbox, adv_a, adv_q, line) in [
            (
                REGULAR_TTF,
                [-1114.0, -621.0, 2666.0, 2007.0],
                1366.0,
                1139.0,
                189.55078,
            ),
            (
                BOLD_TTF,
                [-987.0, -771.0, 2671.0, 2116.0],
                1479.0,
                1251.0,
                201.69435,
            ),
        ] {
            let font = Font::load(data).unwrap();
            let m = &font.metrics;
            assert_eq!(m.units_per_em, 2048);
            assert!(close(font.scale, 1000.0 / 2048.0));
            assert!(close(m.ascent, 1854.0) && close(m.descent, -434.0));
            assert_eq!(m.cap_height, Some(1409.0));
            assert!(close(m.italic_angle, 0.0));
            let b = m.bounds.unwrap();
            assert_eq!([b.x_min, b.y_min, b.x_max, b.y_max], bbox);
            assert_eq!(font.glyph('A'), 36);
            assert_eq!(font.fallback, 34);
            assert!(close(font.advance(font.glyph('A')), adv_a * font.scale));
            assert!(close(font.advance(font.glyph('?')), adv_q * font.scale));
            assert!(close(
                font.width("Relatório de diagnóstico — ÁÉÍÓÚçãõ€ 漢🚗", 10.0),
                line
            ));
        }
    }

    #[test]
    fn portuguese_text_has_glyphs_and_the_rest_falls_back_to_question_mark() {
        let font = Font::load(REGULAR_TTF).unwrap();
        for c in "ÁÀÂÃÉÊÍÓÔÕÚÜÇáàâãéêíóôõúüç°ºª€—–“”".chars()
        {
            assert_ne!(font.glyph(c), font.fallback, "{c:?} has no glyph");
        }
        // Not in Liberation Sans, and a Unicode noncharacter.
        for c in ['漢', '🚗', '\u{FFFF}'] {
            assert_eq!(font.glyph(c), font.fallback, "{c:?}");
        }
    }

    /// After preparation nothing is drawn with the fallback glyph: every
    /// character that reaches the page has its own glyph in the real font,
    /// and the technical symbols of a diagnosis are kept as they are.
    #[test]
    fn prepared_text_never_needs_the_fallback_glyph() {
        let fonts = Fonts::load().unwrap();
        let technical = "± ≤ ≥ ≠ ≈ Ω µ ° ‰ € ½ ¼ ¾ ² ³ × ÷ → ← ↑ ↓ • … — – “ ” ‘ ’ § º ª ©";
        let hostile = "🚗👍🏽 漢字 ✅ ⚠\u{FE0F} 🇧🇷 \u{FFFD} \u{FFFF} \u{10FFFF} ℃ \u{7} a\u{0303}";
        for font in [&fonts.regular, &fonts.bold] {
            assert_eq!(clean(font, technical), technical);
            for text in [technical, hostile] {
                let prepared = clean(font, text);
                for c in prepared.chars() {
                    assert!(font.has_glyph(c), "{c:?} in {prepared:?}");
                }
            }
        }
    }

    #[test]
    fn long_labels_wrap_inside_their_column() {
        let fonts = Fonts::load().unwrap();
        let mut layout = Layout::new(&fonts, String::new());
        layout.fields(&[
            (
                "Códigos informados pelo módulo de controle do motor",
                "—".to_owned(),
                BLACK,
            ),
            ("Placa", "ABC1D23".to_owned(), BLACK),
        ]);
        let pages = layout.finish();
        let mut labels = 0;
        for op in pages.iter().flatten() {
            if let Op::Text {
                x,
                font: FontId::Bold,
                size,
                text,
                ..
            } = op
                && close(*x, MARGIN_X)
            {
                labels += 1;
                let right = x + fonts.bold.width(text, *size);
                assert!(
                    right <= MARGIN_X + 150.0 - 8.0 + 0.01,
                    "{text:?} ends at {right}"
                );
            }
        }
        // The long label took more than one line; the short one did not wrap.
        assert!(labels >= 3, "{labels}");
    }

    /// The page number is right-aligned with the font it is drawn in.
    #[test]
    fn page_number_ends_at_the_right_margin() {
        let fonts = Fonts::load().unwrap();
        let mut page = Vec::new();
        add_footer(&mut page, &fonts, &[], "Emitido", 12, 34);
        let Some(Op::Text {
            x,
            font,
            size,
            text,
            ..
        }) = page.last()
        else {
            panic!("no page number");
        };
        assert_eq!(text, "Página 12 de 34");
        let right = x + fonts.get(*font).width(text, *size);
        assert!(close(right, PAGE_W - MARGIN_X), "ends at {right}");
    }

    #[test]
    fn a_broken_font_is_an_error_not_a_panic() {
        assert!(Font::load(&[]).is_err());
        assert!(Font::load(b"not a font at all").is_err());
        assert!(Font::load(REGULAR_TTF.get(..64).unwrap()).is_err());
    }
}
