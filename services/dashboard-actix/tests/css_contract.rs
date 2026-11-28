//! Guard against dashboard classes that exist in Leptos sources but were never
//! emitted into the committed Tailwind stylesheet.

use std::{
    collections::BTreeSet,
    error::Error,
    fs,
    path::{Path, PathBuf},
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Collect class names from the generated stylesheet. Tailwind escapes special
/// characters, so `\:` and `\[` are folded back into `:` and `[` here.
fn css_class_names(css: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (index, character) in css.char_indices() {
        if character != '.' {
            continue;
        }
        let Some(rest) = css.get(index + 1..) else {
            continue;
        };
        let mut name = String::new();
        let mut escaped = false;
        for candidate in rest.chars() {
            if escaped {
                name.push(candidate);
                escaped = false;
                continue;
            }
            if candidate == '\\' {
                escaped = true;
                continue;
            }
            if candidate == ':'
                || candidate == ','
                || candidate == '{'
                || candidate == '}'
                || candidate == '>'
                || candidate == '~'
                || candidate == '+'
                || candidate.is_whitespace()
            {
                break;
            }
            if candidate.is_ascii_alphanumeric()
                || matches!(
                    candidate,
                    '-' | '_' | '/' | '[' | ']' | '.' | '!' | '%' | '#' | '(' | ')' | '&'
                )
            {
                name.push(candidate);
            } else {
                break;
            }
        }
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

/// Collect literal class names from `class="..."` and `class=("...", ...)`
/// attributes. Dynamic expressions are intentionally skipped: Tailwind cannot
/// see through them either, so there is no stylesheet contract to enforce.
fn class_literals(source: &str) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();
    for marker in ["class=\"", "class=(\""] {
        for segment in source.split(marker).skip(1) {
            let Some((value, _)) = segment.split_once('"') else {
                continue;
            };
            for token in value.split_whitespace() {
                if token.chars().all(|character| {
                    character.is_ascii_alphanumeric() || "-_/[]:.!%#()&".contains(character)
                }) {
                    classes.insert(token.to_string());
                }
            }
        }
    }
    classes
}

/// Marker utilities compile into variant selectors (`.group:hover ...`) rather
/// than emitting a standalone `.group` rule, so they cannot be checked here.
const MARKER_CLASSES: [&str; 2] = ["group", "peer"];

#[test]
fn committed_css_contains_classes_used_by_the_dashboard() -> Result<(), Box<dyn Error>> {
    let root = repo_root();
    let css =
        fs::read_to_string(root.join("services/dashboard-actix/static/assets/dashboard/app.css"))?;
    let available = css_class_names(&css);

    let mut sources = Vec::new();
    rust_files(&root.join("apps/dashboard-leptos/src"), &mut sources)?;

    let mut missing = BTreeSet::new();
    for source in sources {
        let contents = fs::read_to_string(&source)?;
        for class in class_literals(&contents) {
            if !available.contains(&class) && !MARKER_CLASSES.contains(&class.as_str()) {
                missing.insert(format!("{}: {}", source.display(), class));
            }
        }
    }

    assert!(
        missing.is_empty(),
        "dashboard classes missing from committed app.css:\n{}",
        missing.into_iter().collect::<Vec<_>>().join("\n")
    );
    Ok(())
}
