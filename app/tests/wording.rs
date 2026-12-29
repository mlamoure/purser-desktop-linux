//! One word for one thing (purser#1632, server decision 474): "match" when something recorded in
//! Purser meets its bank transaction, and "bank transaction" for what the bank sent. The server's
//! names (`/merges`, `merge_id`) and this app's own keys stay in code; nobody reads them.
//! And a sentence ends once (#174): no "?.", and no full stop put after an error's own words.

use std::path::{Path, PathBuf};

/// The string literals of a Rust source, with their escapes as written and each line continuation
/// read as one space. Comments and identifiers are left out.
fn strings(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let (mut out, mut i) = (Vec::new(), 0);
    while i < c.len() {
        match c[i] {
            '/' if at(i + 1) == '/' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            // A character literal, so that '"' opens no string. A lifetime has no closing quote.
            '\'' if at(i + 1) == '\\' && at(i + 3) == '\'' => i += 4,
            '\'' if at(i + 2) == '\'' => i += 3,
            '"' => {
                let raw = c[..i].iter().rev().take_while(|h| **h == '#').count();
                let raw = (raw > 0 && at(i.wrapping_sub(raw + 1)) == 'r').then_some(raw);
                let mut text = String::new();
                i += 1;
                while i < c.len() {
                    match raw {
                        Some(n) if c[i] == '"' && (1..=n).all(|k| at(i + k) == '#') => break,
                        None if c[i] == '"' => break,
                        None if c[i] == '\\' && at(i + 1) != '\n' => {
                            text.extend([c[i], at(i + 1)]);
                            i += 2;
                        }
                        None if c[i] == '\\' => i += 1,
                        _ => {
                            text.push(c[i]);
                            i += 1;
                        }
                    }
                }
                i += 1;
                out.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            _ => i += 1,
        }
    }
    out
}

/// Why a person must not read this text, if they must not. A key or a path ("merge-rule",
/// "/merges/{id}") has no space and no capital, so it is not a text.
fn retired(text: &str) -> bool {
    let lower = text.to_lowercase().replace('’', "'");
    let bank_row = [
        "bank row",
        "bank's row",
        "bank's own row",
        "bank own row",
        "bank-sync row",
    ]
    .iter()
    .any(|w| lower.contains(w));
    let shown = text.contains(' ') || text.starts_with(char::is_uppercase);
    let merge = lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|w| {
            let w = w.strip_prefix("un").unwrap_or(w);
            ["merge", "merges", "merged", "merging"].contains(&w)
        });
    bank_row || (shown && merge)
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the app's sources").flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Whether a text ends a sentence twice ("up to date?."), or can: an error's words may already
/// end in a mark, so `kit::values::full_stop` ends them, not a "{e}." in the text.
fn ends_twice(text: &str) -> bool {
    let marks = ["?.", "!.", "….", "?,", "!,", ". .", ": ."];
    let errors = ["{e}.", "{err}.", "{error}."];
    let two_stops = text.replace("...", "…").split(' ').any(|word| {
        word.strip_suffix("..")
            .is_some_and(|w| w.ends_with(|c: char| c.is_alphanumeric() || "})\"".contains(c)))
    });
    text.contains(' ') && (two_stops || marks.iter().chain(&errors).any(|m| text.contains(m)))
}

/// The app's texts that fail a rule, each with its file.
fn found(rule: fn(&str) -> bool) -> String {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.len() > 50, "the app's sources were found");
    let texts: Vec<String> = files
        .iter()
        .flat_map(|path| {
            let src = std::fs::read_to_string(path).expect("a source file");
            strings(&src)
                .into_iter()
                .filter(|text| rule(text))
                .map(|text| format!("{}: {text}", path.display()))
                .collect::<Vec<_>>()
        })
        .collect();
    texts.join("\n")
}

#[test]
fn no_text_says_bank_row_or_merge() {
    assert_eq!(found(retired), "");
}

#[test]
fn no_text_ends_a_sentence_twice() {
    for twice in [
        "is it up to date?.",
        "Done.. Next",
        "It failed: {e}.",
        "said {name}..",
    ] {
        assert!(ends_twice(twice), "{twice}");
    }
    for once in [
        "Loading…",
        "Wait...",
        "a range 1..2 of it",
        "Void it? It stays.",
    ] {
        assert!(!ends_twice(once), "{once}");
    }
    assert_eq!(found(ends_twice), "");
}

#[test]
fn the_scan_reads_texts_and_not_code() {
    let src = "let merge = '\"'; // \"bank row\"\nlabel(\"Unmerge\"); note(\"the bank \\\n    row\"); get(\"/merges/{id}\");";
    let texts = strings(src);
    assert_eq!(texts, ["Unmerge", "the bank row", "/merges/{id}"]);
    let shown: Vec<bool> = texts.iter().map(|t| retired(t)).collect();
    assert_eq!(shown, [true, true, false]);
}
