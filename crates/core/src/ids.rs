//! Room IDs, pairing codes and short verification strings.
//!
//! Randomness comes from the OS. Pairing codes are six digits and remain valid
//! only for the room lifetime; the host's explicit approval is the real gate.

use getrandom::fill;

/// Crockford base32: no I, L, O or U, so codes are hard to misread.
pub const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const ROOM_ID_LEN: usize = 12;
pub const PAIR_CODE_LEN: usize = 6;

/// Fill bytes from the OS CSPRNG. Panics only if the OS entropy source fails,
/// which is not recoverable at this layer.
pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    fill(&mut bytes).expect("OS random source unavailable");
    bytes
}

pub fn new_room_token() -> [u8; 32] {
    let mut token = [0u8; 32];
    fill(&mut token).expect("OS random source unavailable");
    token
}

/// Uniform random value in `0..n`, using rejection sampling instead of modulo.
pub fn random_below(n: u32) -> u32 {
    assert!(n > 0);
    let zone = u32::MAX - (u32::MAX % n);
    loop {
        let mut buf = [0u8; 4];
        fill(&mut buf).expect("OS random source unavailable");
        let value = u32::from_le_bytes(buf);
        if value < zone {
            return value % n;
        }
    }
}

pub fn new_room_id() -> String {
    (0..ROOM_ID_LEN)
        .map(|_| CROCKFORD[random_below(32) as usize] as char)
        .collect()
}

pub fn new_pair_code() -> String {
    (0..PAIR_CODE_LEN)
        .map(|_| char::from(b'0' + random_below(10) as u8))
        .collect()
}

/// `123456` → `123 456` for display.
pub fn format_pair_code(code: &str) -> String {
    if code.len() == PAIR_CODE_LEN {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_owned()
    }
}

/// Accept spaces, dashes and a QR's `duocast://` wrapper. Returns `None` unless
/// exactly six ASCII digits remain.
pub fn normalize_pair_code(input: &str) -> Option<String> {
    let input = input.trim();
    let candidate = input
        .strip_prefix("duocast://join?code=")
        .and_then(|rest| rest.split('&').next())
        .unwrap_or(input);
    let digits: String = candidate.chars().filter(|c| c.is_ascii_digit()).collect();
    let junk: String = candidate
        .chars()
        .filter(|c| !c.is_ascii_digit() && !matches!(c, ' ' | '-' | '_'))
        .collect();
    if digits.len() == PAIR_CODE_LEN && junk.is_empty() {
        Some(digits)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn room_ids_use_crockford_and_have_fixed_length() {
        let mut seen = HashSet::new();
        for _ in 0..256 {
            let id = new_room_id();
            assert_eq!(id.len(), ROOM_ID_LEN);
            assert!(id.bytes().all(|b| CROCKFORD.contains(&b)));
            seen.insert(id);
        }
        // Collision probability for 256 draws is effectively zero.
        assert!(seen.len() > 250);
    }

    #[test]
    fn pair_codes_are_six_digits() {
        for _ in 0..64 {
            let code = new_pair_code();
            assert_eq!(code.len(), PAIR_CODE_LEN);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
            assert_eq!(format_pair_code(&code).len(), 7);
        }
    }

    #[test]
    fn pair_code_normalisation_accepts_human_input() {
        assert_eq!(normalize_pair_code("123456").as_deref(), Some("123456"));
        assert_eq!(normalize_pair_code(" 123 456 ").as_deref(), Some("123456"));
        assert_eq!(normalize_pair_code("123-456").as_deref(), Some("123456"));
        assert_eq!(
            normalize_pair_code("duocast://join?code=123456&room=ABC").as_deref(),
            Some("123456")
        );
        assert_eq!(normalize_pair_code("12345"), None);
        assert_eq!(normalize_pair_code("12345x"), None);
        assert_eq!(normalize_pair_code(""), None);
    }

    #[test]
    fn random_below_stays_in_range() {
        for n in [1, 2, 3, 7, 10, 32, 1_000] {
            for _ in 0..100 {
                assert!(random_below(n) < n);
            }
        }
    }
}
