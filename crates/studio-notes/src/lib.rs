//! Markdown note parsing foundation for Studio.
//!
//! Plain Markdown files remain the source of truth. This crate extracts the
//! structure Studio needs for linking and vault navigation: wikilinks, embeds,
//! and tags. Full CommonMark rendering and backlink indexing build on this.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

    /// Iterates over `(note_key, metadata)` pairs in sorted path order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &NoteMetadata)> {
        self.notes
            .iter()
            .map(|(path, metadata)| (path.as_str(), metadata))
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

/// Errors from reading a vault directory.
#[derive(Debug)]
pub enum VaultError {
    NotADirectory(PathBuf),
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotADirectory(path) => {
                write!(f, "vault path is not a directory: {}", path.display())
            }
            Self::Io { path, source } => {
                write!(f, "failed to read {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for VaultError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotADirectory(_) => None,
            Self::Io { source, .. } => Some(source),
        }
    }
}

/// A line-level full-text search match inside a vault note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// Vault-relative path, including the `.md` extension.
    pub path: String,
    /// One-based line number.
    pub line: usize,
    /// One-based character column of the first match on the line.
    pub column: usize,
    /// Trimmed line text, truncated to a readable length.
    pub text: String,
}

impl VaultIndex {
    /// Returns every tag mapped to the sorted note keys that contain it.
    pub fn tags(&self) -> BTreeMap<String, Vec<String>> {
        let mut tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (path, metadata) in &self.notes {
            for tag in &metadata.tags {
                tags.entry(tag.clone()).or_default().push(path.clone());
            }
        }
        tags
    }
}

/// Indexes every Markdown file under `root`.
///
/// Hidden files and directories (names starting with `.`) are skipped, as are
/// symbolic links, so `.git`, `.obsidian`, and linked content outside the vault
/// are never indexed. Extensions are matched case-insensitively for `.md`.
pub fn index_vault(root: impl AsRef<Path>) -> Result<VaultIndex, VaultError> {
    let root = root.as_ref();
    let files = collect_vault_files(root)?;
    let mut index = VaultIndex::default();
    for (key, path) in files {
        let source = fs::read_to_string(&path).map_err(|source| VaultError::Io { path, source })?;
        index.upsert(&key, &source);
    }
    Ok(index)
}

/// Searches Markdown notes under `root` for a case-insensitive substring.
///
/// Matching is line-based and returns at most `limit` hits in deterministic
/// path, line, and column order.
pub fn search_vault(
    root: impl AsRef<Path>,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>, VaultError> {
    let root = root.as_ref();
    let files = collect_vault_files(root)?;
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }

    let mut hits = Vec::new();
    for (key, path) in files {
        if hits.len() >= limit {
            break;
        }
        let source = fs::read_to_string(&path).map_err(|source| VaultError::Io { path, source })?;
        for (index, line) in source.lines().enumerate() {
            if hits.len() >= limit {
                break;
            }
            let lowered = line.to_lowercase();
            if let Some(byte_index) = lowered.find(&needle) {
                let column = lowered[..byte_index].chars().count() + 1;
                hits.push(SearchHit {
                    path: key.clone(),
                    line: index + 1,
                    column,
                    text: truncate_line(line.trim()),
                });
            }
        }
    }
    Ok(hits)
}

fn truncate_line(line: &str) -> String {
    const MAX_CHARS: usize = 160;
    if line.chars().count() <= MAX_CHARS {
        return line.to_owned();
    }
    let mut truncated: String = line.chars().take(MAX_CHARS).collect();
    truncated.push('…');
    truncated
}

fn collect_vault_files(root: &Path) -> Result<Vec<(String, PathBuf)>, VaultError> {
    if !root.is_dir() {
        return Err(VaultError::NotADirectory(root.to_path_buf()));
    }

    let mut files = Vec::new();
    walk_vault(root, root, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

fn walk_vault(
    root: &Path,
    dir: &Path,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), VaultError> {
    let entries = fs::read_dir(dir).map_err(|source| VaultError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    for entry in entries {
        let entry = entry.map_err(|source| VaultError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let file_type = entry.file_type().map_err(|source| VaultError::Io {
            path: entry.path(),
            source,
        })?;

        if file_type.is_symlink() {
            continue;
        }

        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }

        let path = entry.path();
        if file_type.is_dir() {
            walk_vault(root, &path, files)?;
            continue;
        }
        if !file_type.is_file() || !is_markdown(&path) {
            continue;
        }

        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let key = relative.to_string_lossy().replace('\\', "/");
        files.push((key, path));
    }

    Ok(())
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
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

    #[test]
    fn indexes_markdown_files_from_a_vault_directory() {
        let root = temp_vault("index");
        write_file(&root.join("Architecture.md"), "See [[Storage]] #design");
        write_file(
            &root.join("notes/Storage.md"),
            "Uses [[Architecture]] #rust",
        );
        write_file(&root.join("notes/README.MD"), "Upper-case extension");
        write_file(&root.join("cover.png"), "not markdown");
        write_file(&root.join(".draft.md"), "[[Hidden file]]");
        write_file(&root.join(".obsidian/workspace.md"), "[[Hidden dir]]");

        let index = index_vault(&root).unwrap();

        assert_eq!(index.len(), 3);
        assert_eq!(index.backlinks("notes/Storage.md"), ["Architecture"]);
        assert_eq!(index.backlinks("Architecture.md"), ["notes/Storage"]);
        assert_eq!(
            index
                .note("Architecture")
                .unwrap()
                .tags
                .iter()
                .collect::<Vec<_>>(),
            ["design"]
        );
        assert!(
            index
                .iter()
                .all(|(path, _)| !path.contains("Hidden") && !path.starts_with('.'))
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn maps_tags_to_sorted_notes() {
        let mut vault = VaultIndex::default();
        vault.upsert("B.md", "#rust #design");
        vault.upsert("A.md", "#design #audio");

        let tags = vault.tags();
        assert_eq!(tags["design"], ["A", "B"]);
        assert_eq!(tags["rust"], ["B"]);
        assert_eq!(tags["audio"], ["A"]);
    }

    #[test]
    fn searches_vault_case_insensitively_with_line_and_column() {
        let root = temp_vault("search");
        write_file(
            &root.join("Architecture.md"),
            "Intro\nRust powers Studio\n\nAudio in rust\n",
        );
        write_file(&root.join("notes/Storage.md"), "Storage notes\n");
        write_file(&root.join(".hidden.md"), "rust should be ignored\n");

        let hits = search_vault(&root, "RUST", 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "Architecture.md");
        assert_eq!(hits[0].line, 2);
        assert_eq!(hits[0].column, 1);
        assert_eq!(hits[0].text, "Rust powers Studio");
        assert_eq!(hits[1].line, 4);
        assert_eq!(hits[1].column, 10);

        let limited = search_vault(&root, "rust", 1).unwrap();
        assert_eq!(limited.len(), 1);
        assert!(search_vault(&root, "", 10).unwrap().is_empty());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_a_vault_path_that_is_not_a_directory() {
        let root = temp_vault("not-dir");
        let file = root.join("note.md");
        write_file(&file, "hello");

        let error = index_vault(&file).unwrap_err();
        assert!(matches!(error, VaultError::NotADirectory(path) if path == file));

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ignores_symlinked_notes() {
        use std::os::unix::fs::symlink;

        let root = temp_vault("symlink");
        let outside = temp_vault("outside");
        write_file(&outside.join("Secret.md"), "[[Outside secret]]");
        write_file(&root.join("Real.md"), "[[Secret]] #real");
        symlink(outside.join("Secret.md"), root.join("Linked.md")).unwrap();

        let index = index_vault(&root).unwrap();

        assert_eq!(index.len(), 1);
        assert!(index.note("Linked").is_none());
        assert!(index.note("Real").is_some());

        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    fn temp_vault(label: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "studio-notes-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }
}
