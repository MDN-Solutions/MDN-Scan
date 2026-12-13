//! Shared test fixtures and a minimal text extractor for the PDFs produced by
//! ext-data (uncompressed streams, Type0 fonts with a ToUnicode `bfchar` map).
#![allow(dead_code)]

use std::collections::HashMap;

use ext_data::{
    Database, DtcKind, DtcOrigin, Fuel, InspectionUpdate, NewDtc, NewEcuInfo, NewInspection,
    NewReading, VehicleInput, Workshop,
};

pub fn workshop() -> Workshop {
    Workshop {
        name: "Auto Mecânica Conceição".into(),
        address: "Rua das Acácias, 123 — São João da Boa Vista/SP".into(),
        phone: "(19) 3623-0000".into(),
        technician_name: "José Ávila".into(),
        utc_offset_minutes: -180,
    }
}

pub fn vehicle_input(plate: &str) -> VehicleInput {
    VehicleInput {
        plate: plate.into(),
        vin: Some("9BWZZZ377VT004251".into()),
        make: "Volkswagen".into(),
        model: "Gol 1.0 Trendline".into(),
        model_year: Some(2019),
        engine: "1.0 12V MPI".into(),
        fuel: Some(Fuel::Flex),
        color: "Prata".into(),
        owner_name: "João Conceição".into(),
        owner_phone: "(19) 99999-0000".into(),
        notes: String::new(),
    }
}

/// Database with one vehicle and one completed inspection with DTCs,
/// `n_readings` readings and ECU info. Returns (db, inspection id).
pub fn sample(db: &mut Database, n_readings: usize) -> i64 {
    db.save_workshop(&workshop()).unwrap();
    let v = db.create_vehicle(&vehicle_input("abc1d23")).unwrap();
    let start = 1_797_181_509_000; // 13/12/2026 14:05:09 (UTC-3)
    let insp = db
        .start_inspection_at(
            &NewInspection {
                vehicle_id: v.id,
                odometer_km_reported: Some(123_456),
                adapter_description: "ELM327 Bluetooth".into(),
                adapter_version: "ELM327 v1.5".into(),
                protocol: String::new(),
                notes: String::new(),
            },
            start,
        )
        .unwrap();
    db.update_inspection(
        insp.id,
        &InspectionUpdate {
            odometer_km_reported: Some(123_456),
            protocol: "ISO 15765-4 CAN (11 bit, 500 kbaud)".into(),
            vin_read_from_ecu: Some("9BWZZZ377VT004252".into()),
            mil_on: Some(true),
            notes: "Proprietário relata falhas na aceleração e consumo elevado; verificação após troca da sonda lambda.".into(),
        },
    )
    .unwrap();
    db.add_dtcs(
        insp.id,
        &[
            NewDtc {
                code: "P0133".into(),
                kind: DtcKind::Stored,
                ecu_address: "7E8".into(),
                description: Some("Sensor de oxigênio (banco 1, sensor 1) — resposta lenta".into()),
                origin: DtcOrigin::Generic,
            },
            NewDtc {
                code: "P1234".into(),
                kind: DtcKind::Pending,
                ecu_address: "7E8".into(),
                description: None,
                origin: DtcOrigin::Manufacturer,
            },
            NewDtc {
                code: "P0420".into(),
                kind: DtcKind::Permanent,
                ecu_address: "7E8".into(),
                description: None,
                origin: DtcOrigin::Generic,
            },
        ],
    )
    .unwrap();
    let readings: Vec<NewReading> = (0..n_readings)
        .map(|i| NewReading {
            captured_at: start + 1000 * i as i64,
            ecu_address: "7E8".into(),
            service: 0x01,
            pid: if i % 2 == 0 { 0x0C } else { 0x05 },
            name: if i % 2 == 0 {
                "Rotação do motor".into()
            } else {
                "Temperatura do líquido de arrefecimento".into()
            },
            value: Some(if i % 2 == 0 { 812.5 } else { 91.0 }),
            text_value: None,
            unit: if i % 2 == 0 {
                "rpm".into()
            } else {
                "°C".into()
            },
            raw_hex: "41 0C 0C B2".into(),
        })
        .collect();
    db.add_readings(insp.id, &readings).unwrap();
    db.add_ecu_info(
        insp.id,
        &[
            NewEcuInfo {
                ecu_address: "7E8".into(),
                key: "vin".into(),
                value: "9BWZZZ377VT004252".into(),
                raw_hex: "49 02 01 39 42 57".into(),
            },
            NewEcuInfo {
                ecu_address: "7E8".into(),
                key: "calibration_id".into(),
                value: "030906032CF".into(),
                raw_hex: "".into(),
            },
        ],
    )
    .unwrap();
    db.finish_inspection(insp.id).unwrap();
    insp.id
}

// ------------------------------------------------------------ PDF parsing --

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// Object number -> raw body (between `obj` and `endobj`).
fn objects(pdf: &[u8]) -> HashMap<u32, Vec<u8>> {
    let mut out = HashMap::new();
    let mut pos = 0;
    while let Some(start) = find(pdf, b" 0 obj", pos) {
        // Object number: digits before " 0 obj" at line start.
        let line_start = pdf[..start]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |p| p + 1);
        let num: Option<u32> = std::str::from_utf8(&pdf[line_start..start])
            .ok()
            .and_then(|s| s.trim().parse().ok());
        let body_start = start + b" 0 obj".len();
        let end = find(pdf, b"endobj", body_start).expect("endobj");
        if let Some(num) = num {
            out.insert(num, pdf[body_start..end].to_vec());
        }
        pos = end;
    }
    out
}

fn stream_data(body: &[u8]) -> &[u8] {
    let s = find(body, b"stream\n", 0).expect("stream") + b"stream\n".len();
    let e = find(body, b"\nendstream", s).expect("endstream");
    &body[s..e]
}

/// Value of `/Key N 0 R` in a dictionary body.
fn ref_after(body: &str, key: &str) -> Option<u32> {
    let i = body.find(key)? + key.len();
    body[i..].split_whitespace().next()?.parse().ok()
}

fn parse_cmap(data: &[u8]) -> HashMap<u16, String> {
    let text = String::from_utf8_lossy(data);
    let mut map = HashMap::new();
    let mut in_chars = false;
    for line in text.lines() {
        if line.ends_with("beginbfchar") {
            in_chars = true;
        } else if line == "endbfchar" {
            in_chars = false;
        } else if in_chars {
            let parts: Vec<&str> = line
                .split(['<', '>', ' '])
                .filter(|s| !s.is_empty())
                .collect();
            let gid = u16::from_str_radix(parts[0], 16).unwrap();
            let units: Vec<u16> = (0..parts[1].len() / 4)
                .map(|i| u16::from_str_radix(&parts[1][i * 4..i * 4 + 4], 16).unwrap())
                .collect();
            map.insert(gid, String::from_utf16(&units).unwrap());
        }
    }
    map
}

/// Decodes a literal `( ... )` string starting at `data[0] == b'('`.
fn literal(data: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut i = 1;
    let mut depth = 1;
    while i < data.len() {
        let b = data[i];
        match b {
            b'\\' => {
                let n = data[i + 1];
                if n.is_ascii_digit() {
                    let mut v = 0u32;
                    let mut k = 0;
                    while k < 3 && data[i + 1 + k].is_ascii_digit() {
                        v = v * 8 + u32::from(data[i + 1 + k] - b'0');
                        k += 1;
                    }
                    out.push(v as u8);
                    i += 1 + k;
                    continue;
                }
                out.push(match n {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'f' => 12,
                    other => other,
                });
                i += 2;
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return (out, i + 1);
                }
            }
            _ => {}
        }
        out.push(b);
        i += 1;
    }
    panic!("unterminated string");
}

/// Text of each page, one shown string per line.
pub fn extract_pages(pdf: &[u8]) -> Vec<String> {
    let objs = objects(pdf);
    let mut nums: Vec<&u32> = objs.keys().collect();
    nums.sort();
    let mut pages = Vec::new();
    for num in nums {
        let body = String::from_utf8_lossy(&objs[num]).to_string();
        if !body.contains("/Type /Page") || body.contains("/Type /Pages") {
            continue;
        }
        // Font resource name -> ToUnicode map.
        let mut fonts: HashMap<String, HashMap<u16, String>> = HashMap::new();
        for name in ["F1", "F2"] {
            let font_ref = ref_after(&body, &format!("/{name}")).unwrap();
            let font_body = String::from_utf8_lossy(&objs[&font_ref]).to_string();
            let cmap_ref = ref_after(&font_body, "/ToUnicode").unwrap();
            fonts.insert(name.into(), parse_cmap(stream_data(&objs[&cmap_ref])));
        }
        let content_ref = ref_after(&body, "/Contents").unwrap();
        let data = stream_data(&objs[&content_ref]);
        let mut text = String::new();
        let mut font = String::new();
        let mut last_name = String::new();
        let mut i = 0;
        let mut pending: Option<Vec<u8>> = None;
        while i < data.len() {
            match data[i] {
                b'(' => {
                    let (s, used) = literal(&data[i..]);
                    pending = Some(s);
                    i += used;
                }
                b'<' => {
                    let end = i + data[i..].iter().position(|&b| b == b'>').unwrap();
                    let hex = std::str::from_utf8(&data[i + 1..end]).unwrap();
                    pending = Some(
                        (0..hex.len() / 2)
                            .map(|k| u8::from_str_radix(&hex[k * 2..k * 2 + 2], 16).unwrap())
                            .collect(),
                    );
                    i = end + 1;
                }
                b'/' => {
                    let end = i + data[i..]
                        .iter()
                        .position(|b| b.is_ascii_whitespace())
                        .unwrap();
                    last_name = String::from_utf8_lossy(&data[i + 1..end]).to_string();
                    i = end;
                }
                b'T' if data.get(i + 1) == Some(&b'f') => {
                    font = last_name.clone();
                    i += 2;
                }
                b'T' if data.get(i + 1) == Some(&b'j') => {
                    let bytes = pending.take().unwrap();
                    let map = &fonts[&font];
                    for pair in bytes.chunks(2) {
                        let gid = u16::from_be_bytes([pair[0], pair[1]]);
                        text.push_str(map.get(&gid).map_or("\u{FFFD}", String::as_str));
                    }
                    text.push('\n');
                    i += 2;
                }
                _ => i += 1,
            }
        }
        pages.push(text);
    }
    pages
}

/// All pages joined, lines separated by single spaces (wrapped text becomes
/// contiguous again).
pub fn extract_flat(pdf: &[u8]) -> String {
    extract_pages(pdf).join("\n").replace('\n', " ")
}
