#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EscapeError {
    #[error("trailing backslash at end of input")]
    TrailingBackslash,
    #[error("unknown escape `\\{0}`")]
    Unknown(char),
    #[error("`\\x` must be followed by two hex digits")]
    BadHex,
}

pub fn decode_escapes(input: &str) -> Result<Vec<u8>, EscapeError> {
    let mut out = Vec::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next().ok_or(EscapeError::TrailingBackslash)? {
            'n' => out.push(b'\n'),
            'r' => out.push(b'\r'),
            't' => out.push(b'\t'),
            'e' => out.push(0x1b),
            '0' => out.push(0),
            '\\' => out.push(b'\\'),
            'x' => {
                let hi = chars.next().and_then(|c| c.to_digit(16));
                let lo = chars.next().and_then(|c| c.to_digit(16));
                match (hi, lo) {
                    (Some(hi), Some(lo)) => out.push((hi * 16 + lo) as u8),
                    _ => return Err(EscapeError::BadHex),
                }
            }
            other => return Err(EscapeError::Unknown(other)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(decode_escapes("olá").unwrap(), "olá".as_bytes());
    }

    #[test]
    fn control_escapes() {
        assert_eq!(decode_escapes(r"2\n").unwrap(), b"2\n");
        assert_eq!(decode_escapes(r"\x03").unwrap(), [3]);
        assert_eq!(decode_escapes(r"\e[A").unwrap(), b"\x1b[A");
        assert_eq!(decode_escapes(r"a\\b\tc\r").unwrap(), b"a\\b\tc\r");
    }

    #[test]
    fn errors() {
        assert_eq!(decode_escapes("x\\"), Err(EscapeError::TrailingBackslash));
        assert_eq!(decode_escapes(r"\q"), Err(EscapeError::Unknown('q')));
        assert_eq!(decode_escapes(r"\x4"), Err(EscapeError::BadHex));
        assert_eq!(decode_escapes(r"\xZZ"), Err(EscapeError::BadHex));
    }
}
