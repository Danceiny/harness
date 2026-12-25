//! LoopX CLI version matrix — kept free of harness state.

/// The lowest LoopX CLI version of each minor line this bridge was checked against (lowest first).
/// 2.4 was run on 2.4.0 and 2.4.5.
pub const SUPPORTED: &[&str] = &["2.3.0", "2.4.0"];

/// Digits `major.minor.patch` from a `loopx --version` line, when present.
pub fn parse_version_line(line: &str) -> Option<(u32, u32, u32)> {
    let mut parts = Vec::new();
    let mut number = String::new();
    for ch in line.chars() {
        if ch.is_ascii_digit() {
            number.push(ch);
        } else if !number.is_empty() {
            parts.push(number.parse::<u32>().ok()?);
            number.clear();
            if parts.len() == 3 {
                break;
            }
        }
    }
    if !number.is_empty() && parts.len() < 3 {
        parts.push(number.parse::<u32>().ok()?);
    }
    if parts.len() >= 3 {
        Some((parts[0], parts[1], parts[2]))
    } else {
        None
    }
}

/// Whether the installed LoopX line is in [`SUPPORTED`] (same major.minor, patch ≥).
pub fn version_ok(line: &str) -> bool {
    let Some((major, minor, patch)) = parse_version_line(line) else {
        return false;
    };
    SUPPORTED.iter().any(|supported| {
        let Some((s_maj, s_min, s_pat)) = parse_version_line(supported) else {
            return false;
        };
        major == s_maj && minor == s_min && patch >= s_pat
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_accepts_supported_minor_line() {
        assert!(version_ok("loopx 2.3.0"));
        assert!(version_ok("loopx 2.3.9"));
        assert!(version_ok("loopx 2.4.0"));
        assert!(version_ok("loopx 2.4.5"));
        assert!(!version_ok("loopx 2.2.9"));
        assert!(!version_ok("loopx 2.5.0"));
        assert!(!version_ok("loopx 9.9.9-standin"));
        assert_eq!(SUPPORTED, &["2.3.0", "2.4.0"]);
    }
}
