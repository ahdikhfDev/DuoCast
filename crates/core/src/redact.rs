//! Redaction helpers used by logging, diagnostics and the UI.
//!
//! The rule is simple: a secret may be shown once while the user is typing it, but
//! once stored it is either masked in place or excluded from the report entirely.

use sha2::{Digest, Sha256};

/// Show only the last `visible` characters. Short values are fully masked.
pub fn mask_secret(secret: &str, visible: usize) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= visible {
        return "•".repeat(chars.len().max(8));
    }
    let hidden = chars.len().saturating_sub(visible);
    let tail: String = chars[chars.len() - visible..].iter().collect();
    format!("{}{}", "•".repeat(hidden.min(16)), tail)
}

/// Redact a stream URL so logs can include the destination host without the key.
pub fn redact_url(url: &str) -> String {
    let trimmed = url.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return mask_secret(trimmed, 0);
    };

    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, Some(path)),
        None => (rest, None),
    };

    let authority = authority.rsplit('@').next().unwrap_or(authority);

    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower.starts_with("rtmp") {
        if let Some(path) = path {
            let parts: Vec<&str> = path.split('/').collect();
            if parts.len() >= 2 {
                let app = parts[..parts.len() - 1].join("/");
                return format!("{scheme}://{authority}/{app}/••••");
            }
        }
        format!("{scheme}://{authority}/••••")
    } else {
        let path = path.map(|p| p.split('?').next().unwrap_or(p)).unwrap_or("");
        if path.is_empty() {
            format!("{scheme}://{authority}")
        } else {
            format!("{scheme}://{authority}/{path}")
        }
    }
}

pub fn hash_ip(ip: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ip.as_bytes());
    let digest = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_long_secret_and_keeps_tail() {
        let masked = mask_secret("abcd1234wxyz", 4);
        assert!(masked.ends_with("wxyz"));
        assert!(!masked.contains("abcd1234"));
        assert_eq!(mask_secret("abc", 4), "••••••••");
    }

    #[test]
    fn redacts_rtmp_stream_key() {
        let url = "rtmp://a.rtmp.youtube.com/live2/very-secret-key";
        let out = redact_url(url);
        assert_eq!(out, "rtmp://a.rtmp.youtube.com/live2/••••");
        assert!(!out.contains("very-secret-key"));
    }

    #[test]
    fn redacts_userinfo_and_query_but_keeps_host_and_path() {
        let out = redact_url("https://user:pass@relay.example/rooms?token=abc");
        assert_eq!(out, "https://relay.example/rooms");
        assert!(!out.contains("pass"));
        assert!(!out.contains("token"));
    }

    #[test]
    fn redacts_values_without_scheme() {
        assert!(!redact_url("just-a-token").contains("token"));
    }

    #[test]
    fn ip_hash_is_stable_and_short() {
        let a = hash_ip("192.168.1.8");
        assert_eq!(a, hash_ip("192.168.1.8"));
        assert_ne!(a, hash_ip("192.168.1.9"));
        assert_eq!(a.len(), 8);
    }
}
