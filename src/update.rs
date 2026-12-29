//! Reading the GitHub "latest release" answer. The request itself is made by
//! `win::http`, only after the user presses the button.

use serde::Deserialize;

/// `owner/name`, set at build time. Unset until the project is published.
pub const REPOSITORY: Option<&str> = option_env!("AWAKE_REPOSITORY");

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let mut it = v.split('.').map(|p| p.parse().ok());
    let out = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(out)
}

/// Compares release versions. Anything that is not `x.y.z` is not newer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((numbers(candidate), numbers(current)), (Some(a), Some(b)) if a > b)
}

pub fn latest_from(json: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }
    let tag = serde_json::from_slice::<Release>(json).ok()?.tag_name;
    numbers(&tag).map(|_| tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v0.2.0", "0.1.9") && is_newer("1.10.0", "1.9.9"));
        for no in ["0.1.0", "0.0.9", "1.0", "1.0.0-beta", "evil", "", "1.2.3.4"] {
            assert!(!is_newer(no, "0.1.0"), "{no}");
        }
        assert_eq!(latest_from(br#"{"tag_name":"v1.2.3","body":"x"}"#).as_deref(), Some("v1.2.3"));
        assert_eq!(latest_from(br#"{"tag_name":"<script>"}"#), None);
        assert_eq!(latest_from(b"oops"), None);
    }
}
