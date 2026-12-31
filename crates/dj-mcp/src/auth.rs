//! Optional request authentication and origin checks.
//!
//! Both are off by default (local trusted profile). When enabled they are hard rules: a wrong token
//! or a wrong origin rejects the request before anything is executed.

/// Constant-ish comparison: neither side short-circuits on the first wrong byte, and an empty
/// expected token can never match anything.
pub fn bearer_match(header: &str, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let mut parts = header.splitn(2, ' ');
    let scheme = parts.next().unwrap_or("");
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    let token = parts.next().unwrap_or("");
    let a = token.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Is this Origin acceptable? Absence is allowed: a browser client always sends one, a CLI client does not.
pub fn origin_allowed(header: Option<&str>, allowed: &[String]) -> bool {
    match header {
        None => true,
        Some(origin) => allowed.iter().any(|known| known == origin),
    }
}
