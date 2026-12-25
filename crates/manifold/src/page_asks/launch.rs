//! What may start another program from a page's link.

/// Chromium's `kDeniedSchemes`, the schemes it never hands to a program
/// (`chrome/browser/external_protocol/external_protocol_handler.cc`, the same file as its `ExternalProtocolHandler`),
/// then the ones Windows opens with a system tool a link must not reach.
const REFUSED: [&str; 22] = [
    "afp",
    "applescript",
    "data",
    "disk",
    "disks",
    "file",
    "hcp",
    "ie.http",
    "javascript",
    "mk",
    "ms-help",
    "nntp",
    "res",
    "shell",
    "vbscript",
    "view-source",
    "vnd.ms.radio",
    "ms-msdt",
    "search",
    "search-ms",
    "ms-cxh",
    "ms-cxh-full",
];

/// Whether a link of this scheme is never opened in a program: the set above, any single letter (a drive path such as
/// `c:\x.exe`), and any scheme starting `local+` (Chromium's prefix for its own app protocols).
pub(crate) fn refused_scheme(scheme: &str) -> bool {
    let scheme = scheme.to_ascii_lowercase();
    scheme.len() == 1 || scheme.starts_with("local+") || REFUSED.contains(&scheme.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dangerous_scheme_is_refused_in_any_case() {
        for scheme in ["javascript", "VBScript", "ms-msdt", "search-ms", "ms-cxh-full", "c", "Z", "local+foo", "file"] {
            assert!(refused_scheme(scheme), "{scheme}");
        }
        for scheme in ["mailto", "tel", "zoommtg", "ftp", "ms-settings", "localhost", "ab", "local"] {
            assert!(!refused_scheme(scheme), "{scheme}");
        }
    }
}
