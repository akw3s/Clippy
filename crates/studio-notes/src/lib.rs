//! Markdown note parsing foundation for Studio.
//!
//! Plain Markdown files remain the source of truth. This crate extracts the
//! structure Studio needs for linking and vault navigation: wikilinks, embeds,
//! and tags. Full CommonMark rendering and backlink indexing build on this.

use std::collections::{BTreeMap, BTreeSet};

/// A `[[wikilink]]` or `![[embed]]` found in a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiLink {
    /// Note name or vault-relative path. Empty for same-note heading links.
    pub target: String,
    /// Optional heading within the target note, without the leading `#`.
    pub heading: Option<String>,
    /// Optional display text after `|`.
    pub alias: Option<String>,
    /// `true` for `![[...]]` embeds.
    pub embedded: bool,
}

/// Link and tag structure extracted from one Markdown note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteMetadata {
    pub links: Vec<WikiLink>,
    /// Normalized to lowercase because note tags are case-insensitive.
    pub tags: BTreeSet<String>,
}

/// In-memory link index for a Markdown vault.
///
/// Paths are vault-relative and normalized to forward slashes with `.md`
/// removed. A link matches a note when the target equals the note key or is a
/// trailing path segment of it (`[[Note]]` matches `folder/Note`). Ambiguous
/// basenames match every candidate until a full resolver is added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultIndex {
    notes: BTreeMap<String, NoteMetadata>,
}

impl VaultIndex {
    /// Parses `source` and inserts or replaces the note at `path`.
    pub fn upsert(&mut self, path: &str, source: &str) {
        self.notes
            .insert(normalize_note_key(path), parse_note(source));
    }

    /// Removes a note from the index and returns its metadata.
    pub fn remove(&mut self, path: &str) -> Option<NoteMetadata> {
        self.notes.remove(&normalize_note_key(path))
    }

    /// Number of indexed notes.
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    /// Returns `true` when no notes are indexed.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Returns the metadata for a note, if indexed.
    pub fn note(&self, path: &str) -> Option<&NoteMetadata> {
        self.notes.get(&normalize_note_key(path))
    }

    /// Returns sorted keys of notes that link to `path`.
    pub fn backlinks(&self, path: &str) -> Vec<&str> {
        let target = normalize_note_key(path);
        self.notes
            .iter()
            .filter(|(source, metadata)| {
                **source != target
                    && metadata
                        .links
                        .iter()
                        .any(|link| link_matches(&link.target, &target))
            })
            .map(|(source, _)| source.as_str())
            .collect()
    }
}

fn normalize_note_key(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.trim().trim_start_matches("./");
    path.strip_suffix(".md").unwrap_or(path).to_owned()
}

fn link_matches(target: &str, note_key: &str) -> bool {
    let target = normalize_note_key(target);
    if target.is_empty() {
        return false;
    }
    note_key == target
        || note_key
            .strip_suffix(&target)
            .is_some_and(|prefix| prefix.ends_with('/'))
}

/// Extracts wikilinks, embeds, and tags from Markdown source.
///
/// Fenced code blocks and inline backtick code spans are ignored. This is an
/// intentionally small first parser; it does not yet resolve links or parse
/// frontmatter.
pub fn parse_note(source: &str) -> NoteMetadata {
    let mut metadata = NoteMetadata::default();
    let mut fence: Option<&str> = None;

    for line in source.lines() {
        let trimmed = line.trim_start();

        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some("```");
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some("~~~");
            continue;
        }

        parse_line(line, &mut metadata);
    }

    metadata
}

fn parse_line(line: &str, metadata: &mut NoteMetadata) {
    let mut index = 0;
    let mut in_code_span = false;

    while index < line.len() {
        let rest = &line[index..];

        if rest.starts_with('`') {
            in_code_span = !in_code_span;
            index += 1;
            continue;
        }
        if in_code_span {
            index += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        }

        if rest.starts_with("![[") || rest.starts_with("[[") {
            let embedded = rest.starts_with("![[");
            let opening_len = if embedded { 3 } else { 2 };

            if let Some(close) = rest[opening_len..].find("]]") {
                let inner = &rest[opening_len..opening_len + close];
                if let Some(link) = parse_wikilink(inner, embedded) {
                    metadata.links.push(link);
                }
                index += opening_len + close + 2;
                continue;
            }
        }

        if rest.starts_with('#') && is_tag_boundary(line, index) {
            let tag_len = rest[1..]
                .char_indices()
                .take_while(|(_, c)| is_tag_char(*c))
                .last()
                .map_or(0, |(i, c)| i + c.len_utf8());
            let tag = &rest[1..1 + tag_len];
            if tag
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
            {
                metadata.tags.insert(tag.to_lowercase());
                index += 1 + tag_len;
                continue;
            }
        }

        index += rest.chars().next().map_or(1, char::len_utf8);
    }
}

fn parse_wikilink(inner: &str, embedded: bool) -> Option<WikiLink> {
    let inner = inner.trim();
    if inner.is_empty() {
        return None;
    }

    let (destination, alias) = match inner.split_once('|') {
        Some((destination, alias)) => {
            let alias = alias.trim();
            (
                destination.trim(),
                (!alias.is_empty()).then(|| alias.to_owned()),
            )
        }
        None => (inner, None),
    };

    let (target, heading) = match destination.split_once('#') {
        Some((target, heading)) => {
            let heading = heading.trim();
            (
                target.trim(),
                (!heading.is_empty()).then(|| heading.to_owned()),
            )
        }
        None => (destination, None),
    };

    if target.is_empty() && heading.is_none() {
        return None;
    }

    Some(WikiLink {
        target: target.to_owned(),
        heading,
        alias,
        embedded,
    })
}

fn is_tag_boundary(line: &str, index: usize) -> bool {
    match line[..index].chars().next_back() {
        None => true,
        Some(c) => c.is_whitespace(),
    }
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links_aliases_headings_and_embeds() {
        let source = "See [[Rust]] and [[Notes/Architecture#Storage|the storage notes]].\n\
                      ![[diagram.png]] ![[Design#Audio]] [[#Local heading]]";

        let parsed = parse_note(source);

        assert_eq!(
            parsed.links,
            vec![
                WikiLink {
                    target: "Rust".into(),
                    heading: None,
                    alias: None,
                    embedded: false,
                },
                WikiLink {
                    target: "Notes/Architecture".into(),
                    heading: Some("Storage".into()),
                    alias: Some("the storage notes".into()),
                    embedded: false,
                },
                WikiLink {
                    target: "diagram.png".into(),
                    heading: None,
                    alias: None,
                    embedded: true,
                },
                WikiLink {
                    target: "Design".into(),
                    heading: Some("Audio".into()),
                    alias: None,
                    embedded: true,
                },
                WikiLink {
                    target: String::new(),
                    heading: Some("Local heading".into()),
                    alias: None,
                    embedded: false,
                },
            ]
        );
    }

    #[test]
    fn parses_and_normalizes_tags() {
        let parsed = parse_note(
            "#Rust is fun, especially #systems/audio and #project_alpha.\n\
                                 A heading is not a tag:\n# Heading\nmid#word",
        );

        assert_eq!(
            parsed.tags.into_iter().collect::<Vec<_>>(),
            ["project_alpha", "rust", "systems/audio"]
        );
    }

    #[test]
    fn ignores_links_and_tags_in_code() {
        let source = "```md\n[[Fenced]] #fenced\n```\n\
                      Use `[[Inline]]` or `#inline` literally, but keep [[Real]] and #real.\n\
                      ~~~\n[[Tilde]] #tilde\n~~~";

        let parsed = parse_note(source);

        assert_eq!(parsed.links.len(), 1);
        assert_eq!(parsed.links[0].target, "Real");
        assert_eq!(parsed.tags.into_iter().collect::<Vec<_>>(), ["real"]);
    }

    #[test]
    fn skips_empty_or_unclosed_links() {
        let parsed = parse_note("[[]] [[   ]] [[unclosed and #tag\n[[#]]");

        assert!(parsed.links.is_empty());
        assert_eq!(parsed.tags.into_iter().collect::<Vec<_>>(), ["tag"]);
    }

    #[test]
    fn supports_unicode_targets_and_tags() {
        let parsed = parse_note("[[Café notes]] #café #naïve");

        assert_eq!(parsed.links[0].target, "Café notes");
        assert_eq!(
            parsed.tags.into_iter().collect::<Vec<_>>(),
            ["café", "naïve"]
        );
    }

    #[test]
    fn empty_note_has_no_metadata() {
        assert_eq!(parse_note(""), NoteMetadata::default());
    }

    #[test]
    fn vault_index_resolves_backlinks_and_removes_notes() {
        let mut vault = VaultIndex::default();
        vault.upsert(
            "Architecture.md",
            "# Architecture\nSee [[Storage]] and [[Roadmap]].",
        );
        vault.upsert(
            "notes/Storage.md",
            "# Storage\nUses [[Architecture#Data|arch]].",
        );
        vault.upsert("Roadmap.md", "No links here.");

        assert_eq!(vault.len(), 3);
        assert_eq!(vault.backlinks("notes/Storage.md"), ["Architecture"]);
        assert_eq!(vault.backlinks("Architecture.md"), ["notes/Storage"]);
        assert_eq!(vault.backlinks("Roadmap.md"), ["Architecture"]);

        let removed = vault.remove("./Architecture.md").unwrap();
        assert_eq!(removed.links.len(), 2);
        assert!(vault.backlinks("notes/Storage.md").is_empty());
        assert_eq!(vault.len(), 2);
    }

    #[test]
    fn vault_index_ignores_self_links_and_handles_windows_paths() {
        let mut vault = VaultIndex::default();
        vault.upsert("folder\\Note.md", "[[Note]] [[#Heading]] [[Other/Note]]");

        assert!(vault.backlinks("folder/Note").is_empty());
        assert_eq!(vault.note("folder/Note.md").unwrap().links.len(), 3);
    }
}
