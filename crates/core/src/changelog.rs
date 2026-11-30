//! `CHANGELOG.md`, built into the exe so Help › What's new always matches the running version
//! and works offline.

const TEXT: &str = include_str!("../../../CHANGELOG.md");

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
}

/// Every release in the changelog, newest first.
pub fn releases() -> Vec<Release> {
    parse(TEXT)
}

/// Splits a changelog into its `## <version>` sections. Text before the first one is ignored, and so
/// is a `## Unreleased` section: work collects there until a release gives it a version number.
fn parse(text: &str) -> Vec<Release> {
    let mut out: Vec<Release> = Vec::new();
    let mut unreleased = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            let version = rest.split_whitespace().next().unwrap_or_default().trim_start_matches('v').to_string();
            unreleased = version.eq_ignore_ascii_case("unreleased");
            if !unreleased {
                out.push(Release { version, notes: String::new() });
            }
        } else if unreleased {
            continue;
        } else if let Some(r) = out.last_mut() {
            r.notes.push_str(line);
            r.notes.push('\n');
        }
    }
    for r in &mut out {
        r.notes = r.notes.trim().to_string();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamedata::VERSION;

    #[test]
    fn parses_sections() {
        let text = "# Changelog\nintro\n\n## 1.2.0 · 2026-01-01\n- New\n- Also new\n\n## v1.1.0\n- Older\n";
        let r = parse(text);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], Release { version: "1.2.0".into(), notes: "- New\n- Also new".into() });
        assert_eq!(r[1].version, "1.1.0");
        // work in progress isn't a release
        let r = parse("## Unreleased\n- Not out yet\n\n## 1.2.0\n- New\n");
        assert_eq!(r, [Release { version: "1.2.0".into(), notes: "- New".into() }]);
    }

    /// Guards the version bump: a release can't ship without its changelog entry.
    #[test]
    fn current_version_has_notes() {
        let all = releases();
        let current = all.iter().find(|r| r.version == VERSION);
        assert!(current.is_some_and(|r| !r.notes.is_empty()), "CHANGELOG.md needs a `## {VERSION}` section");
        assert_eq!(all[0].version, VERSION, "the newest changelog section should be the current version");
    }
}
