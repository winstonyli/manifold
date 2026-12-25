//! Which URLs belong to another program.

/// The schemes a page keeps: it loads them, or they are its own (`manifold:` is the welcome page).
const KEPT: [&str; 15] = [
    "http",
    "https",
    "file",
    "data",
    "blob",
    "about",
    "javascript",
    "view-source",
    "filesystem",
    "chrome",
    "chrome-error",
    "chrome-extension",
    "devtools",
    "edge",
    "manifold",
];

/// The scheme, lowercased, of a URL that belongs to another program; `None` for one a page keeps and for text that
/// is no URL. Leading and trailing blanks are ignored, as a browser does.
pub fn outside_scheme(url: &str) -> Option<String> {
    let scheme = url::Url::parse(url).ok()?.scheme().to_owned();
    (!KEPT.contains(&scheme.as_str())).then_some(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_s_scheme_is_outside_in_any_case_and_spacing() {
        for (url, scheme) in [
            ("mailto:a@b.c", "mailto"),
            (" MailTo:x", "mailto"),
            ("zoommtg://x", "zoommtg"),
            ("ftp://h/", "ftp"),
            ("tel:+1555", "tel"),
        ] {
            assert_eq!(outside_scheme(url).as_deref(), Some(scheme), "{url}");
        }
    }

    #[test]
    fn a_scheme_a_page_keeps_and_non_urls_are_not_outside() {
        for url in [
            "http://a.test/",
            "HTTPS://a.test/",
            "file:///c:/x",
            "data:text/plain,x",
            "blob:https://a.test/1",
            "about:blank",
            "javascript:void(0)",
            "view-source:https://a.test/",
            "filesystem:https://a.test/t/x",
            "chrome://version",
            "chrome-error://chromewebdata/",
            "chrome-extension://abc/x.html",
            "devtools://devtools/x",
            "edge://settings",
            "manifold://welcome",
            "not a url",
            "",
        ] {
            assert_eq!(outside_scheme(url), None, "{url}");
        }
    }
}
