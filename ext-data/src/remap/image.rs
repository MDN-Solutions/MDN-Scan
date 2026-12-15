//! Calibration file images: raw binary, Intel HEX and Motorola S-record.
//!
//! Every format is read into the same [`FirmwareImage`]: the bytes of the
//! file placed at their addresses, in sorted, non-overlapping segments. The
//! readers are strict, because a calibration file that is read "almost
//! right" is worse than one that is refused:
//!
//! - every record checksum is verified;
//! - two records that write the same address are an error (even with the
//!   same bytes): the file would be ambiguous;
//! - the end record is required and nothing but blank lines may follow it;
//! - input and data are limited to [`MAX_FILE_BYTES`].
//!
//! Nothing here interprets the content (maps, checksums of the ECU,
//! identification strings): that needs definitions tied to the exact
//! software, which are not part of this stage.

use crate::error::{DataError, Result};

/// Largest file accepted, and largest amount of data in one image (64 MiB:
/// well above the flash of current engine ECUs, small enough to compare two
/// images in memory).
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Encoding of a calibration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FirmwareFormat {
    /// Raw bytes, placed from a base address (0 unless given).
    Binary,
    /// Intel HEX (records 00–05).
    IntelHex,
    /// Motorola S-record (S0–S9: S19, S28, S37).
    SRecord,
}

text_enum!(FirmwareFormat, "remap_files.format" {
    Binary => "bin",
    IntelHex => "intel_hex",
    SRecord => "srec",
});

impl FirmwareFormat {
    /// Name shown to the user.
    #[must_use]
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Binary => "Binário (BIN)",
            Self::IntelHex => "Intel HEX",
            Self::SRecord => "Motorola S-record",
        }
    }

    /// Parses a format named on the command line (`bin`, `hex`, `ihex`,
    /// `intel_hex`, `srec`, `s19`, `s28`, `s37`, `mot`), case ignored.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "bin" | "binary" | "ori" | "mod" => Some(Self::Binary),
            "hex" | "ihex" | "intel_hex" | "intel-hex" => Some(Self::IntelHex),
            "srec" | "s19" | "s28" | "s37" | "mot" | "s-record" => Some(Self::SRecord),
            _ => None,
        }
    }
}

/// Contiguous bytes at an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Address of the first byte.
    pub address: u32,
    /// Bytes (never empty).
    pub data: Vec<u8>,
}

impl Segment {
    /// Address after the last byte (may be 2^32).
    #[must_use]
    pub fn end(&self) -> u64 {
        u64::from(self.address) + self.data.len() as u64
    }
}

/// A calibration file read into memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareImage {
    /// Encoding the file was read as.
    pub format: FirmwareFormat,
    /// Sorted by address, non-overlapping, adjacent segments merged.
    pub segments: Vec<Segment>,
    /// Start (entry) address, when the file declares one (HEX 03/05,
    /// S-record S7–S9). Informational only.
    pub start_address: Option<u32>,
    /// Text of the S0 header record, when present.
    pub header: Option<String>,
}

impl FirmwareImage {
    /// Number of data bytes (gaps between segments not counted).
    #[must_use]
    pub fn data_len(&self) -> u64 {
        self.segments.iter().map(|s| s.data.len() as u64).sum()
    }

    /// Lowest and highest+1 address, if there is any data.
    #[must_use]
    pub fn span(&self) -> Option<(u32, u64)> {
        Some((self.segments.first()?.address, self.segments.last()?.end()))
    }

    /// `(address, length)` of every segment.
    #[must_use]
    pub fn layout(&self) -> Vec<(u32, u64)> {
        self.segments
            .iter()
            .map(|s| (s.address, s.data.len() as u64))
            .collect()
    }
}

/// Guesses the format from the content: lines starting with `:` are Intel
/// HEX, lines starting with `S0`–`S9` are S-record, anything else is binary.
/// The guess is only a default: [`parse_firmware`] still validates every
/// record, and a binary file that happens to look like text must be read
/// with an explicit format.
#[must_use]
pub fn detect_format(bytes: &[u8]) -> FirmwareFormat {
    let first_line = bytes
        .split(|&b| b == b'\n')
        .map(<[u8]>::trim_ascii)
        .find(|line| !line.is_empty());
    match first_line {
        Some([b':', rest @ ..]) if rest.iter().all(u8::is_ascii_hexdigit) => {
            FirmwareFormat::IntelHex
        }
        Some([b'S', digit, rest @ ..])
            if digit.is_ascii_digit() && rest.iter().all(u8::is_ascii_hexdigit) =>
        {
            FirmwareFormat::SRecord
        }
        _ => FirmwareFormat::Binary,
    }
}

/// Reads a calibration file. `format` `None` uses [`detect_format`];
/// `base_address` places a binary file (ignored by the other formats, which
/// carry their own addresses).
///
/// # Errors
/// [`DataError::InvalidFirmware`], with the line and the reason in Portuguese.
pub fn parse_firmware(
    bytes: &[u8],
    format: Option<FirmwareFormat>,
    base_address: u32,
) -> Result<FirmwareImage> {
    if bytes.is_empty() {
        return Err(invalid("o arquivo está vazio"));
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(invalid(&format!(
            "o arquivo tem {} bytes; o limite é {MAX_FILE_BYTES}",
            bytes.len()
        )));
    }
    match format.unwrap_or_else(|| detect_format(bytes)) {
        FirmwareFormat::Binary => parse_binary(bytes, base_address),
        FirmwareFormat::IntelHex => parse_intel_hex(bytes),
        FirmwareFormat::SRecord => parse_srecord(bytes),
    }
}

fn invalid(reason: &str) -> DataError {
    DataError::InvalidFirmware(reason.to_owned())
}

fn at_line(line: usize, reason: &str) -> DataError {
    DataError::InvalidFirmware(format!("linha {line}: {reason}"))
}

fn parse_binary(bytes: &[u8], base_address: u32) -> Result<FirmwareImage> {
    let mut chunks = Chunks::default();
    chunks.add(0, u64::from(base_address), bytes)?;
    Ok(FirmwareImage {
        format: FirmwareFormat::Binary,
        segments: chunks.into_segments()?,
        start_address: None,
        header: None,
    })
}

// ------------------------------------------------------------ chunks --

/// Data records as read, before sorting and merging.
#[derive(Default)]
struct Chunks {
    /// `(address, line, bytes)`.
    items: Vec<(u64, usize, Vec<u8>)>,
    total: usize,
}

impl Chunks {
    fn add(&mut self, line: usize, address: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        if address + data.len() as u64 > 1 << 32 {
            return Err(at_line(line, "os dados passam do endereço 0xFFFFFFFF"));
        }
        self.total += data.len();
        if self.total > MAX_FILE_BYTES {
            return Err(invalid(&format!(
                "os dados passam do limite de {MAX_FILE_BYTES} bytes"
            )));
        }
        self.items.push((address, line, data.to_vec()));
        Ok(())
    }

    /// Sorts by address, rejects overlaps and merges adjacent records.
    fn into_segments(mut self) -> Result<Vec<Segment>> {
        self.items
            .sort_by_key(|(address, line, _)| (*address, *line));
        let mut segments: Vec<Segment> = Vec::new();
        let mut last_line = 0;
        for (address, line, data) in self.items {
            if let Some(prev) = segments.last_mut() {
                let end = prev.end();
                if address < end {
                    return Err(at_line(
                        line,
                        &format!(
                            "o endereço 0x{address:08X} já foi escrito pela linha {last_line} \
                             (registros sobrepostos)"
                        ),
                    ));
                }
                if address == end {
                    prev.data.extend_from_slice(&data);
                    last_line = line;
                    continue;
                }
            }
            let address = u32::try_from(address)
                .map_err(|_| at_line(line, "endereço acima de 0xFFFFFFFF"))?;
            segments.push(Segment { address, data });
            last_line = line;
        }
        if segments.is_empty() {
            return Err(invalid("o arquivo não tem nenhum dado"));
        }
        Ok(segments)
    }
}

// --------------------------------------------------------- text lines --

/// Non-empty lines of a text format, numbered from 1, without the line end.
fn text_lines(bytes: &[u8]) -> Result<Vec<(usize, &str)>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| invalid("o arquivo de texto tem bytes que não são ASCII"))?;
    Ok(text
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty())
        .collect())
}

/// Bytes of a run of hexadecimal digits.
fn hex_bytes(line: usize, digits: &str) -> Result<Vec<u8>> {
    let (pairs, rest) = digits.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return Err(at_line(line, "número ímpar de dígitos hexadecimais"));
    }
    pairs
        .iter()
        .map(|&[hi, lo]| {
            let hi = char::from(hi).to_digit(16);
            let lo = char::from(lo).to_digit(16);
            match (hi, lo) {
                (Some(hi), Some(lo)) => u8::try_from(hi * 16 + lo).ok(),
                _ => None,
            }
            .ok_or_else(|| at_line(line, "caractere que não é hexadecimal"))
        })
        .collect()
}

fn be_u32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |acc, &b| (acc << 8) | u32::from(b))
}

// ---------------------------------------------------------- Intel HEX --

fn parse_intel_hex(bytes: &[u8]) -> Result<FirmwareImage> {
    let mut chunks = Chunks::default();
    let mut base: u64 = 0;
    let mut start_address = None;
    let mut ended = false;
    for (n, line) in text_lines(bytes)? {
        if ended {
            return Err(at_line(n, "dados depois do registro de fim (tipo 01)"));
        }
        let digits = line
            .strip_prefix(':')
            .ok_or_else(|| at_line(n, "o registro Intel HEX deve começar com ':'"))?;
        let record = hex_bytes(n, digits)?;
        let Some((&count, rest)) = record.split_first() else {
            return Err(at_line(n, "registro vazio"));
        };
        if record.len() != usize::from(count) + 5 {
            return Err(at_line(
                n,
                "o tamanho do registro não confere com o contador de bytes",
            ));
        }
        if record.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0 {
            return Err(at_line(n, "checksum do registro incorreto"));
        }
        let (Some(&[a_hi, a_lo, kind]), Some(data)) =
            (rest.first_chunk::<3>(), rest.get(3..3 + usize::from(count)))
        else {
            return Err(at_line(n, "registro incompleto"));
        };
        let offset = u64::from(u16::from_be_bytes([a_hi, a_lo]));
        match (kind, data.len()) {
            (0x00, _) => {
                if offset + data.len() as u64 > 0x1_0000 {
                    return Err(at_line(
                        n,
                        "o registro atravessa o limite de 64 KiB do endereço",
                    ));
                }
                chunks.add(n, base + offset, data)?;
            }
            (0x01, 0) => ended = true,
            (0x02, 2) => base = u64::from(be_u32(data)) << 4,
            (0x04, 2) => base = u64::from(be_u32(data)) << 16,
            (0x03, 4) => {
                let (cs, ip) = data.split_at(2);
                start_address = Some((be_u32(cs) << 4).wrapping_add(be_u32(ip)));
            }
            (0x05, 4) => start_address = Some(be_u32(data)),
            (0x01..=0x05, _) => {
                return Err(at_line(
                    n,
                    &format!("tamanho inválido para o registro do tipo {kind:02X}"),
                ));
            }
            _ => {
                return Err(at_line(
                    n,
                    &format!("tipo de registro desconhecido: {kind:02X}"),
                ));
            }
        }
    }
    if !ended {
        return Err(invalid(
            "o arquivo Intel HEX não tem o registro de fim (tipo 01)",
        ));
    }
    Ok(FirmwareImage {
        format: FirmwareFormat::IntelHex,
        segments: chunks.into_segments()?,
        start_address,
        header: None,
    })
}

// ---------------------------------------------------------- S-record --

fn parse_srecord(bytes: &[u8]) -> Result<FirmwareImage> {
    let mut chunks = Chunks::default();
    let mut header = None;
    let mut start_address = None;
    let mut data_records: u64 = 0;
    let mut declared_count: Option<(usize, u64)> = None;
    let mut ended = false;
    for (n, line) in text_lines(bytes)? {
        if ended {
            return Err(at_line(
                n,
                "dados depois do registro de término (S7, S8 ou S9)",
            ));
        }
        let mut chars = line.chars();
        let (Some('S'), Some(kind)) = (chars.next(), chars.next().and_then(|c| c.to_digit(10)))
        else {
            return Err(at_line(n, "o registro S-record deve começar com S0 a S9"));
        };
        let record = hex_bytes(n, chars.as_str())?;
        let Some((&count, rest)) = record.split_first() else {
            return Err(at_line(n, "registro vazio"));
        };
        if record.len() != usize::from(count) + 1 {
            return Err(at_line(
                n,
                "o tamanho do registro não confere com o contador de bytes",
            ));
        }
        if record.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0xFF {
            return Err(at_line(n, "checksum do registro incorreto"));
        }
        let address_len = match kind {
            0 | 1 | 5 | 9 => 2,
            2 | 6 | 8 => 3,
            3 | 7 => 4,
            _ => return Err(at_line(n, "o tipo S4 não existe")),
        };
        // Address, data, checksum.
        let Some((address, data)) = rest
            .split_last()
            .and_then(|(_, body)| body.split_at_checked(address_len))
        else {
            return Err(at_line(n, "registro curto demais para o endereço"));
        };
        let address = be_u32(address);
        match kind {
            0 => {
                header = Some(
                    String::from_utf8_lossy(data)
                        .trim_end_matches('\0')
                        .to_owned(),
                )
            }
            1..=3 => {
                chunks.add(n, u64::from(address), data)?;
                data_records += 1;
            }
            5 | 6 => declared_count = Some((n, u64::from(address))),
            _ => {
                start_address = Some(address);
                ended = true;
            }
        }
    }
    if !ended {
        return Err(invalid(
            "o arquivo S-record não tem o registro de término (S7, S8 ou S9)",
        ));
    }
    if let Some((line, count)) = declared_count
        && count != data_records
    {
        return Err(at_line(
            line,
            &format!(
                "o registro de contagem declara {count} registros de dados, mas o arquivo tem \
                 {data_records}"
            ),
        ));
    }
    Ok(FirmwareImage {
        format: FirmwareFormat::SRecord,
        segments: chunks.into_segments()?,
        start_address,
        header,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_merge_and_report_layout() {
        let hex = b":0400000001020304F2\n:020004000506EF\n:00000001FF\n";
        let image = parse_firmware(hex, None, 0).unwrap();
        assert_eq!(image.format, FirmwareFormat::IntelHex);
        assert_eq!(image.layout(), vec![(0, 6)]);
        assert_eq!(image.data_len(), 6);
        assert_eq!(image.span(), Some((0, 6)));
    }

    #[test]
    fn detection_needs_whole_records() {
        assert_eq!(
            detect_format(b"\r\n:00000001FF\r\n"),
            FirmwareFormat::IntelHex
        );
        assert_eq!(detect_format(b"S9030000FC\n"), FirmwareFormat::SRecord);
        assert_eq!(detect_format(b":not hex"), FirmwareFormat::Binary);
        assert_eq!(detect_format(&[0x53, 0x31, 0xFF]), FirmwareFormat::Binary);
    }
}
