/// Parses an Intel HEX (.hex) string into a flat byte image (supporting records 0x00, 0x01, 0x02, 0x04).
pub fn parse_intel_hex(hex: &str) -> Result<Vec<u8>, String> {
    let mut image: Vec<u8> = Vec::new();
    let mut base_addr: usize = 0;
    let mut saw_eof = false;

    for (line_no, raw_line) in hex.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with(':') {
            return Err(format!("Line {}: missing leading ':'", line_no + 1));
        }
        let hex_body = &line[1..];
        if hex_body.len() < 10 || hex_body.len() % 2 != 0 {
            return Err(format!("Line {}: invalid record length", line_no + 1));
        }
        let mut bytes = Vec::with_capacity(hex_body.len() / 2);
        for i in (0..hex_body.len()).step_by(2) {
            let b = u8::from_str_radix(&hex_body[i..i + 2], 16)
                .map_err(|_| format!("Line {}: invalid hex byte", line_no + 1))?;
            bytes.push(b);
        }
        let sum: u8 = bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if sum != 0 {
            return Err(format!(
                "Line {}: checksum mismatch (sum=0x{sum:02X})",
                line_no + 1
            ));
        }
        let count = bytes[0] as usize;
        if bytes.len() != count + 5 {
            return Err(format!("Line {}: byte count mismatch", line_no + 1));
        }
        let addr = ((bytes[1] as usize) << 8) | (bytes[2] as usize);
        let rec_type = bytes[3];
        let data = &bytes[4..4 + count];

        match rec_type {
            0x00 => {
                let start = base_addr + addr;
                let end = start + count;
                if image.len() < end {
                    image.resize(end, 0xFF);
                }
                image[start..end].copy_from_slice(data);
            }
            0x01 => {
                saw_eof = true;
                break;
            }
            0x02 => {
                if count != 2 {
                    return Err(format!("Line {}: invalid extended segment record", line_no + 1));
                }
                let seg = ((data[0] as usize) << 8) | (data[1] as usize);
                base_addr = seg << 4;
            }
            0x04 => {
                if count != 2 {
                    return Err(format!("Line {}: invalid extended linear record", line_no + 1));
                }
                let upper = ((data[0] as usize) << 8) | (data[1] as usize);
                base_addr = upper << 16;
            }
            other => {
                return Err(format!(
                    "Line {}: unsupported record type 0x{other:02X}",
                    line_no + 1
                ));
            }
        }
    }

    if !saw_eof {
        return Err("Missing Intel HEX EOF record (:00000001FF)".into());
    }
    Ok(image)
}

/// Converts a little-endian byte image into 16-bit AVR instruction words.
pub fn bytes_to_avr_words(bytes: &[u8]) -> Vec<u16> {
    let mut words = Vec::with_capacity((bytes.len() + 1) / 2);
    for chunk in bytes.chunks(2) {
        let lo = chunk[0] as u16;
        let hi = chunk.get(1).copied().unwrap_or(0) as u16;
        words.push(lo | (hi << 8));
    }
    words
}
