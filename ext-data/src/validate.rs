//! Normalization and validation of user-typed and ECU-provided identifiers.

use crate::error::{DataError, Result};

/// Brazilian plate formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlateFormat {
    /// Old format, three letters and four digits (ABC1234, shown as ABC-1234).
    Old,
    /// Mercosul format, ABC1D23.
    Mercosul,
}

/// Normalizes a Brazilian plate: removes spaces and hyphens, converts to
/// uppercase and validates the old (ABC1234) or Mercosul (ABC1D23) format.
///
/// # Errors
/// [`DataError::InvalidPlate`] when the plate matches neither format.
pub fn normalize_plate(input: &str) -> Result<String> {
    let plate: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match plate_format(&plate) {
        Some(_) => Ok(plate),
        None => Err(DataError::InvalidPlate(input.to_owned())),
    }
}

/// Format of an already normalized plate, or `None` when invalid.
#[must_use]
pub fn plate_format(plate: &str) -> Option<PlateFormat> {
    let b = plate.as_bytes();
    let [l1, l2, l3, d1, x, d2, d3] = b else {
        return None;
    };
    let letters = [l1, l2, l3].iter().all(|c| c.is_ascii_uppercase());
    let digits = [d1, d2, d3].iter().all(|c| c.is_ascii_digit());
    if !letters || !digits {
        return None;
    }
    if x.is_ascii_digit() {
        Some(PlateFormat::Old)
    } else if x.is_ascii_uppercase() {
        Some(PlateFormat::Mercosul)
    } else {
        None
    }
}

/// Plate formatted for display: `ABC-1234` (old) or `ABC1D23` (Mercosul).
#[must_use]
pub fn display_plate(plate: &str) -> String {
    match (plate_format(plate), plate.get(..3), plate.get(3..)) {
        (Some(PlateFormat::Old), Some(a), Some(b)) => format!("{a}-{b}"),
        _ => plate.to_owned(),
    }
}

/// Normalizes a VIN: trims, converts to uppercase and validates 17 characters
/// of A-Z/0-9 without I, O and Q (ISO 3779). The check digit is not verified
/// (it is only mandatory in North America).
///
/// # Errors
/// [`DataError::InvalidVin`] when the VIN is malformed.
pub fn normalize_vin(input: &str) -> Result<String> {
    let vin = input.trim().to_ascii_uppercase();
    let ok = vin.len() == 17
        && vin.bytes().all(|c| {
            (c.is_ascii_uppercase() || c.is_ascii_digit()) && !matches!(c, b'I' | b'O' | b'Q')
        });
    if ok {
        Ok(vin)
    } else {
        Err(DataError::InvalidVin(input.to_owned()))
    }
}

/// Normalizes an optional VIN typed by the user: empty/blank means no VIN.
///
/// # Errors
/// [`DataError::InvalidVin`] when a non-blank VIN is malformed.
pub fn normalize_optional_vin(input: Option<&str>) -> Result<Option<String>> {
    match input.map(str::trim) {
        None | Some("") => Ok(None),
        Some(v) => normalize_vin(v).map(Some),
    }
}

/// Normalizes a DTC code (SAE J2012, e.g. `P0133`, `U0100`): uppercase,
/// first letter P/C/B/U, then 4 hexadecimal digits with the first in 0..=3.
///
/// # Errors
/// [`DataError::InvalidDtcCode`] when malformed.
pub fn normalize_dtc_code(input: &str) -> Result<String> {
    let code = input.trim().to_ascii_uppercase();
    let b = code.as_bytes();
    let ok = matches!(
        b,
        [b'P' | b'C' | b'B' | b'U', b'0'..=b'3', rest @ ..]
            if rest.len() == 3 && rest.iter().all(u8::is_ascii_hexdigit)
    );
    if ok {
        Ok(code)
    } else {
        Err(DataError::InvalidDtcCode(input.to_owned()))
    }
}

/// Normalizes hexadecimal evidence (raw ECU response): removes whitespace,
/// converts to uppercase and requires an even number of hex digits. Empty is
/// allowed (no raw data available).
///
/// # Errors
/// [`DataError::InvalidHex`] when malformed.
pub fn normalize_hex(field: &'static str, input: &str) -> Result<String> {
    let hex: String = input
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if hex.len().is_multiple_of(2) && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(hex)
    } else {
        Err(DataError::InvalidHex {
            field,
            value: input.to_owned(),
        })
    }
}

/// Normalizes an ECU address (e.g. `7E8`, `18DAF110`): 1 to 8 hex digits,
/// uppercase.
///
/// # Errors
/// [`DataError::InvalidHex`] when malformed.
pub fn normalize_ecu_address(input: &str) -> Result<String> {
    let addr = input.trim().to_ascii_uppercase();
    if (1..=8).contains(&addr.len()) && addr.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(addr)
    } else {
        Err(DataError::InvalidHex {
            field: "ecu_address",
            value: input.to_owned(),
        })
    }
}

/// Folds text for case- and accent-insensitive search: lowercase, Portuguese
/// accents removed (`João` -> `joao`). SQLite `LIKE` is only ASCII
/// case-insensitive, so searchable text is folded in Rust.
#[must_use]
pub fn fold_search(input: &str) -> String {
    input
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plates_old_and_mercosul() {
        assert_eq!(normalize_plate("abc-1234").unwrap(), "ABC1234");
        assert_eq!(normalize_plate(" abc 1d23 ").unwrap(), "ABC1D23");
        assert_eq!(plate_format("ABC1234"), Some(PlateFormat::Old));
        assert_eq!(plate_format("ABC1D23"), Some(PlateFormat::Mercosul));
        assert_eq!(display_plate("ABC1234"), "ABC-1234");
        assert_eq!(display_plate("ABC1D23"), "ABC1D23");
    }

    #[test]
    fn plates_invalid() {
        for bad in [
            "", "AB1234", "ABC12345", "1BC1234", "ABC12D3", "ABCD123", "ÁBC1234", "ABC-1D2",
        ] {
            assert!(
                matches!(normalize_plate(bad), Err(DataError::InvalidPlate(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn vin_validation() {
        assert_eq!(
            normalize_vin(" 9bwzzz377vt004251 ").unwrap(),
            "9BWZZZ377VT004251"
        );
        assert!(normalize_vin("9BWZZZ377VT00425").is_err()); // 16 chars
        assert!(normalize_vin("9BWZZZ377VT0042511").is_err()); // 18 chars
        assert!(normalize_vin("9BWZZZ377VTO04251").is_err()); // O
        assert!(normalize_vin("9BWZZZ377VTI04251").is_err()); // I
        assert!(normalize_vin("9BWZZZ377VTQ04251").is_err()); // Q
        assert!(normalize_vin("9BWZZZ377VT-04251").is_err());
        assert_eq!(normalize_optional_vin(Some("  ")).unwrap(), None);
        assert_eq!(normalize_optional_vin(None).unwrap(), None);
    }

    #[test]
    fn dtc_codes() {
        assert_eq!(normalize_dtc_code("p0133").unwrap(), "P0133");
        assert_eq!(normalize_dtc_code("U3FFF").unwrap(), "U3FFF");
        for bad in ["P4133", "X0133", "P013", "P01333", "P01G3"] {
            assert!(normalize_dtc_code(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hex_values() {
        assert_eq!(normalize_hex("raw_hex", "41 0c 1a f8").unwrap(), "410C1AF8");
        assert_eq!(normalize_hex("raw_hex", "").unwrap(), "");
        assert!(normalize_hex("raw_hex", "410").is_err());
        assert!(normalize_hex("raw_hex", "41 ZZ").is_err());
        assert_eq!(normalize_ecu_address("7e8").unwrap(), "7E8");
        assert!(normalize_ecu_address("").is_err());
        assert!(normalize_ecu_address("123456789").is_err());
    }

    #[test]
    fn search_folding() {
        assert_eq!(fold_search("João Conceição"), "joao conceicao");
        assert_eq!(fold_search("GOLÇ"), "golc");
    }
}
