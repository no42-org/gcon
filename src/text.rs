/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

/// Decodes single-byte text. Each byte becomes the code point of the same value (Latin-1).
/// Never fails.
pub(crate) fn decode(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Encodes text as single bytes (Latin-1).
/// Returns `None` if a character is above U+00FF.
pub(crate) fn encode(text: &str) -> Option<Vec<u8>> {
    text.chars().map(|c| u8::try_from(c).ok()).collect()
}

/// Removes color codes from game text.
/// A code is a `^` followed by an ASCII letter or digit. Both characters are dropped.
/// `^^` is kept as is, so the second caret never starts a code.
pub fn strip_colors(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '^' {
            continue;
        }
        match chars.peek() {
            Some('^') => out.extend(chars.next()),
            Some(n) if n.is_ascii_alphanumeric() => {
                out.pop();
                chars.next();
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_maps_each_byte_to_its_code_point() {
        assert_eq!(decode(b"J\xf6rg\x80"), "J\u{f6}rg\u{80}");
    }

    #[test]
    fn encode_is_the_inverse_and_refuses_wide_chars() {
        assert_eq!(encode("J\u{f6}rg"), Some(b"J\xf6rg".to_vec()));
        assert_eq!(encode("caf\u{e9} \u{20ac}"), None);
    }

    #[test]
    fn strip_colors_removes_caret_plus_alphanumeric() {
        assert_eq!(strip_colors("^1Red^7Player"), "RedPlayer");
        assert_eq!(strip_colors("a^^b"), "a^^b");
        assert_eq!(strip_colors("end^"), "end^");
        assert_eq!(strip_colors("^xname"), "name");
    }
}
