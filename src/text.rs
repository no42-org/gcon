/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

/// Decodes single-byte text. Each byte becomes the code point of the same value (Latin-1).
/// Never fails.
#[cfg(feature = "quake")]
pub(crate) fn decode(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Decodes UTF-8 text. Invalid bytes become U+FFFD. Never fails.
#[cfg(any(feature = "goldsrc", feature = "source", feature = "battleye"))]
pub(crate) fn decode_utf8(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `bytes` without the NULs at its end. GoldSrc pads its datagrams with them.
#[cfg(feature = "goldsrc")]
pub(crate) fn without_trailing_nuls(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    &bytes[..end]
}

/// Encodes text as single bytes (Latin-1).
/// Returns `None` if a character is above U+00FF.
#[cfg(feature = "quake")]
pub(crate) fn encode(text: &str) -> Option<Vec<u8>> {
    text.chars().map(|c| u8::try_from(c).ok()).collect()
}

/// Removes color codes from game text.
/// A code is a `^` followed by an ASCII letter or digit. Both characters are dropped.
/// This is ioquake3's rule. Quake III Arena 1.32 and Return to Castle Wolfenstein
/// treat `^` plus any character as a code, so they can leave or strip more than this does.
pub fn strip_colors(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '^' && chars.peek().is_some_and(char::is_ascii_alphanumeric) {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "quake")]
    #[test]
    fn decode_maps_each_byte_to_its_code_point() {
        assert_eq!(decode(b"J\xf6rg\x80"), "J\u{f6}rg\u{80}");
    }

    #[cfg(any(feature = "goldsrc", feature = "source", feature = "battleye"))]
    #[test]
    fn decode_utf8_replaces_invalid_bytes() {
        assert_eq!(decode_utf8(b"J\xc3\xb6rg \xff"), "J\u{f6}rg \u{fffd}");
    }

    #[cfg(feature = "quake")]
    #[test]
    fn encode_is_the_inverse_and_refuses_wide_chars() {
        assert_eq!(encode("J\u{f6}rg"), Some(b"J\xf6rg".to_vec()));
        assert_eq!(encode("caf\u{e9} \u{20ac}"), None);
    }

    #[test]
    fn strip_colors_removes_caret_plus_alphanumeric() {
        assert_eq!(strip_colors("^1Red^7Player"), "RedPlayer");
        assert_eq!(strip_colors("a^^b"), "a^");
        assert_eq!(strip_colors("^^1x"), "^x");
        assert_eq!(strip_colors("end^"), "end^");
        assert_eq!(strip_colors("^xname"), "name");
        assert_eq!(strip_colors("^\u{e9}t\u{e9}"), "^\u{e9}t\u{e9}");
    }
}
