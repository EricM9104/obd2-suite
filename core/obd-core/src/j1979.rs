//! SAE J1979 / ISO 15031-5 legislated diagnostics: modes 01, 03, 04, 07, 09, 0A.
//!
//! All decoders here are standard definitions cited to SAE J1979 (summarized
//! publicly in the ELM Electronics ELM327 datasheet).

pub const MODE_CURRENT: u8 = 0x01;
pub const MODE_FREEZE: u8 = 0x02;
pub const MODE_STORED_DTC: u8 = 0x03;
pub const MODE_CLEAR_DTC: u8 = 0x04;
pub const MODE_PENDING_DTC: u8 = 0x07;
pub const MODE_VEHICLE_INFO: u8 = 0x09;
pub const MODE_PERMANENT_DTC: u8 = 0x0A;

/// Decode one 2-byte DTC (SAE J2012 / ISO 15031-6 format).
/// `00 00` pairs (padding) yield `None`.
pub fn dtc_from_bytes(b1: u8, b2: u8) -> Option<String> {
    if b1 == 0 && b2 == 0 {
        return None;
    }
    let letter = match b1 >> 6 {
        0 => 'P',
        1 => 'C',
        2 => 'B',
        _ => 'U',
    };
    let d1 = (b1 >> 4) & 0x03;
    let d2 = b1 & 0x0F;
    let d3 = (b2 >> 4) & 0x0F;
    let d4 = b2 & 0x0F;
    Some(format!("{letter}{d1}{d2:X}{d3:X}{d4:X}"))
}

/// Encode a DTC string like "P0133" into its two bytes.
pub fn dtc_to_bytes(code: &str) -> Option<(u8, u8)> {
    let s: Vec<char> = code.trim().to_uppercase().chars().collect();
    if s.len() != 5 {
        return None;
    }
    let letter = match s[0] {
        'P' => 0u8,
        'C' => 1,
        'B' => 2,
        'U' => 3,
        _ => return None,
    };
    let d1 = s[1].to_digit(10)? as u8;
    if d1 > 3 {
        return None;
    }
    let d2 = s[2].to_digit(16)? as u8;
    let d3 = s[3].to_digit(16)? as u8;
    let d4 = s[4].to_digit(16)? as u8;
    Some(((letter << 6) | (d1 << 4) | d2, (d3 << 4) | d4))
}

/// Decode a DTC list from flattened response payload (mode byte stripped).
pub fn decode_dtc_list(flat: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let data = if flat.is_empty() { &[][..] } else { &flat[1..] };
    for pair in data.chunks(2) {
        if pair.len() == 2 {
            if let Some(code) = dtc_from_bytes(pair[0], pair[1]) {
                out.push(code);
            }
        }
    }
    out
}

/// Assemble the VIN from Mode 09 PID 02 response lines.
/// Each line: `49 02 <segment> <ascii...>` (headers already stripped).
pub fn decode_vin(lines: &[Vec<u8>]) -> Result<String, String> {
    let mut segs: Vec<(u8, String)> = Vec::new();
    for line in lines {
        if line.len() >= 4 && line[0] == 0x49 && line[1] == 0x02 {
            let chars: String = line[3..]
                .iter()
                .map(|&b| if b.is_ascii_graphic() { b as char } else { ' ' })
                .collect();
            segs.push((line[2], chars));
        }
    }
    segs.sort_by_key(|(s, _)| *s);
    let vin: String = segs.into_iter().map(|(_, c)| c).collect();
    let trimmed = vin.trim_end().to_string();
    if trimmed.chars().count() != 17 {
        return Err(format!(
            "VIN decode expected 17 characters, got {}: {trimmed:?}",
            trimmed.chars().count()
        ));
    }
    Ok(trimmed)
}

/// Decode a supported-PID bitmap (4 bytes) into a list of PIDs.
/// `base` is 1, 33 or 65 for bitmap PIDs 00, 20, 40.
pub fn supported_from_bitmap(a: u8, b: u8, c: u8, d: u8, base: u16) -> Vec<u16> {
    let bytes = [a, b, c, d];
    let mut out = Vec::new();
    for (idx, byte) in bytes.iter().enumerate() {
        for bit in 0..8 {
            if byte & (0x80 >> bit) != 0 {
                out.push(base + (idx * 8 + bit) as u16);
            }
        }
    }
    out
}

/// Mode 01 PID 01, byte A: (MIL on, DTC count). SAE J1979.
pub fn mil_and_count(a: u8) -> (bool, u8) {
    ((a & 0x80) != 0, a & 0x7F)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dtc_roundtrip() {
        for code in ["P0133", "P1441", "C0225", "B1342", "U0100", "P0300"] {
            let (b1, b2) = dtc_to_bytes(code).unwrap();
            assert_eq!(dtc_from_bytes(b1, b2).as_deref(), Some(code), "{code}");
        }
    }

    #[test]
    fn known_encodings() {
        // P0133 -> 01 33 (widely published example)
        assert_eq!(dtc_to_bytes("P0133"), Some((0x01, 0x33)));
        // padding pairs are skipped
        assert_eq!(
            decode_dtc_list(&[0x43, 0x01, 0x33, 0x00, 0x00]),
            vec!["P0133"]
        );
    }

    #[test]
    fn vin_assembly() {
        let lines = vec![
            vec![0x49, 0x02, 0x01, b'S', b'I', b'M', b'U', b'L'],
            vec![0x49, 0x02, 0x02, b'A', b'T', b'E', b'D', b'V', b'E'],
            vec![0x49, 0x02, 0x03, b'H', b'I', b'C', b'L', b'E', b'1'],
        ];
        assert_eq!(decode_vin(&lines).unwrap(), "SIMULATEDVEHICLE1");
    }

    #[test]
    fn bitmap() {
        // PID 0x0C => offset 11 from base 1 -> byte B (idx 1), bit 3 -> 0x80>>3 = 0x10
        let pids = supported_from_bitmap(0x00, 0x10, 0, 0, 1);
        assert_eq!(pids, vec![0x0C]);
    }

    #[test]
    fn mil() {
        assert_eq!(mil_and_count(0x85), (true, 5));
        assert_eq!(mil_and_count(0x02), (false, 2));
    }
}
