//! The walk of `src/` that the source-text guards share (`deleted_names`, `profile::tests`, `names::tests`).

use std::path::PathBuf;

/// Every `.rs` file under this crate's `src/`.
pub(crate) fn src_files() -> Vec<PathBuf> {
    let mut stack = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut files = Vec::new();
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    files
}

/// Each production source file under `src/` (path relative to it, with `/`) and its text up to its inline test module
/// (`#[cfg(test)]` then `mod tests {`): a `#[cfg(test)]` on a field or helper earlier in the file doesn't end it.
pub(crate) fn prod_texts() -> Vec<(String, String)> {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    src_files()
        .into_iter()
        .filter_map(|path| {
            let rel = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
            if rel.ends_with("tests.rs") || rel.contains("/tests/") {
                return None;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let prod = text.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default().to_owned();
            Some((rel, prod))
        })
        .collect()
}

/// The files under `src/`, other than the guard's own `skip`, whose text contains any of `needles`, sorted.
pub(crate) fn offenders(needles: &[&str], skip: &str) -> Vec<String> {
    let mut found: Vec<String> = src_files()
        .into_iter()
        .filter(|path| !path.ends_with(skip))
        .filter(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            needles.iter().any(|needle| text.contains(needle))
        })
        .map(|path| path.display().to_string())
        .collect();
    found.sort();
    found
}

#[test]
fn offenders_finds_a_needle_outside_the_skipped_file() {
    assert_eq!(offenders(&["fn offenders("], "src_scan.rs"), Vec::<String>::new());
    assert_eq!(offenders(&["fn offenders("], "nothing.rs").len(), 1);
}

/// `main.rs` opens with `#[cfg(test)] mod bench;`, which must not end its production text.
#[test]
fn prod_texts_run_past_a_test_only_item() {
    let texts = prod_texts();
    let main = texts.iter().find(|(rel, _)| rel == "main.rs").map(|(_, prod)| prod.as_str()).unwrap_or_default();
    assert!(main.contains("fn main()"));
    assert!(!texts.iter().any(|(rel, _)| rel.ends_with("tests.rs")));
}
