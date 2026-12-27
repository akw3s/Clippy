//! Safe local-filesystem access rooted at a workspace directory.
//!
//! All caller-provided paths are workspace-relative and use `/` or `\` as a
//! separator. Access is confined to the canonical workspace root, including
//! through symlinks. Saves use a temporary file in the destination directory
//! followed by a rename.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A local workspace root with validated, root-confined file operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFs {
    root: PathBuf,
}

/// The kind of an entry returned by [`LocalFs::list`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    File,
    Directory,
    Symlink,
    Other,
}

/// A directory entry with a workspace-relative name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
}

/// Errors from local workspace file operations.
#[derive(Debug)]
pub enum FileError {
    InvalidPath(String),
    NotFound(PathBuf),
    NotAFile(PathBuf),
    NotADirectory(PathBuf),
    OutsideRoot(PathBuf),
    IsSymlink(PathBuf),
    AlreadyExists(PathBuf),
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(path) => write!(f, "invalid workspace-relative path: {path}"),
            Self::NotFound(path) => write!(f, "path does not exist: {}", path.display()),
            Self::NotAFile(path) => write!(f, "path is not a regular file: {}", path.display()),
            Self::NotADirectory(path) => {
                write!(f, "path is not a directory: {}", path.display())
            }
            Self::OutsideRoot(path) => {
                write!(f, "path escapes the workspace root: {}", path.display())
            }
            Self::IsSymlink(path) => {
                write!(f, "refusing to replace a symbolic link: {}", path.display())
            }
            Self::AlreadyExists(path) => {
                write!(f, "path already exists: {}", path.display())
            }
            Self::Io { path, source } => {
                write!(f, "filesystem error at {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl LocalFs {
    /// Opens an existing directory as a workspace root.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, FileError> {
        let root = root.as_ref();
        let root = fs::canonicalize(root).map_err(|error| map_io(root, error))?;
        let metadata = fs::metadata(&root).map_err(|error| map_io(&root, error))?;
        if !metadata.is_dir() {
            return Err(FileError::NotADirectory(root));
        }
        Ok(Self { root })
    }

    /// Returns the canonical workspace root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Reads a file inside the workspace.
    pub fn read(&self, relative: &str) -> Result<Vec<u8>, FileError> {
        let path = self.resolve_existing(relative)?;
        let metadata = fs::metadata(&path).map_err(|error| map_io(&path, error))?;
        if !metadata.is_file() {
            return Err(FileError::NotAFile(path));
        }
        fs::read(&path).map_err(|error| map_io(&path, error))
    }

    /// Atomically creates or replaces a file inside the workspace.
    ///
    /// The parent directory must already exist. Existing regular files keep
    /// their permissions. Symbolic-link targets are refused rather than
    /// replaced.
    pub fn write(&self, relative: &str, data: &[u8]) -> Result<(), FileError> {
        let normalized = normalize_relative(relative)?;
        let file_name = normalized
            .file_name()
            .ok_or_else(|| FileError::InvalidPath(relative.to_owned()))?;
        let parent = match normalized.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => self.resolve_existing_path(parent)?,
            _ => self.root.clone(),
        };

        let parent_metadata = fs::metadata(&parent).map_err(|error| map_io(&parent, error))?;
        if !parent_metadata.is_dir() {
            return Err(FileError::NotADirectory(parent));
        }

        let target = parent.join(file_name);
        let existing_permissions = match fs::symlink_metadata(&target) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(FileError::IsSymlink(target));
                }
                if !metadata.is_file() {
                    return Err(FileError::NotAFile(target));
                }
                Some(metadata.permissions())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(map_io(&target, error)),
        };

        atomic_write(&target, data, existing_permissions)
    }

    /// Lists a directory inside the workspace, sorted by entry name.
    ///
    /// The workspace root is addressed by `""` or `"."`. Symbolic links are
    /// reported as [`FileKind::Symlink`] and never followed by this call.
    pub fn list(&self, relative: &str) -> Result<Vec<FileEntry>, FileError> {
        let directory = self.resolve_existing(relative).or_else(|error| {
            if matches!(relative, "" | ".") && matches!(error, FileError::InvalidPath(_)) {
                Ok(self.root.clone())
            } else {
                Err(error)
            }
        })?;

        let metadata = fs::metadata(&directory).map_err(|error| map_io(&directory, error))?;
        if !metadata.is_dir() {
            return Err(FileError::NotADirectory(directory));
        }

        let read_dir = fs::read_dir(&directory).map_err(|error| map_io(&directory, error))?;
        let mut entries = Vec::new();
        for entry in read_dir {
            let entry = entry.map_err(|error| map_io(&directory, error))?;
            let file_type = entry
                .file_type()
                .map_err(|error| map_io(&entry.path(), error))?;
            let kind = if file_type.is_symlink() {
                FileKind::Symlink
            } else if file_type.is_dir() {
                FileKind::Directory
            } else if file_type.is_file() {
                FileKind::File
            } else {
                FileKind::Other
            };
            entries.push(FileEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                kind,
            });
        }
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(entries)
    }

    fn resolve_existing(&self, relative: &str) -> Result<PathBuf, FileError> {
        let normalized = normalize_relative(relative)?;
        self.resolve_existing_path(&normalized)
    }

    fn resolve_existing_path(&self, normalized: &Path) -> Result<PathBuf, FileError> {
        let candidate = self.root.join(normalized);
        let canonical = fs::canonicalize(&candidate).map_err(|error| map_io(&candidate, error))?;
        if !canonical.starts_with(&self.root) {
            return Err(FileError::OutsideRoot(canonical));
        }
        Ok(canonical)
    }
}

fn normalize_relative(relative: &str) -> Result<PathBuf, FileError> {
    if relative.is_empty() {
        return Err(FileError::InvalidPath(relative.to_owned()));
    }
    if relative.starts_with('/') || relative.starts_with('\\') {
        return Err(FileError::InvalidPath(relative.to_owned()));
    }

    let mut normalized = PathBuf::new();
    for segment in relative.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(FileError::InvalidPath(relative.to_owned()));
        }
        if !Path::new(segment)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(FileError::InvalidPath(relative.to_owned()));
        }
        normalized.push(segment);
    }

    if normalized.as_os_str().is_empty() {
        return Err(FileError::InvalidPath(relative.to_owned()));
    }
    Ok(normalized)
}

fn atomic_write(
    target: &Path,
    data: &[u8],
    existing_permissions: Option<fs::Permissions>,
) -> Result<(), FileError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let mut temp_path = None;
    let mut temp_file = None;

    for _ in 0..16 {
        let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".clippy-tmp-{}-{sequence}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temp_path = Some(candidate);
                temp_file = Some(file);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(map_io(&candidate, error)),
        }
    }

    let (temp_path, mut temp_file) = match (temp_path, temp_file) {
        (Some(path), Some(file)) => (path, file),
        _ => {
            return Err(FileError::Io {
                path: target.to_path_buf(),
                source: io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "could not allocate a unique temporary file",
                ),
            });
        }
    };

    let write_result = (|| -> Result<(), FileError> {
        if let Some(permissions) = existing_permissions {
            fs::set_permissions(&temp_path, permissions)
                .map_err(|error| map_io(&temp_path, error))?;
        }
        temp_file
            .write_all(data)
            .map_err(|error| map_io(&temp_path, error))?;
        temp_file
            .sync_all()
            .map_err(|error| map_io(&temp_path, error))?;
        Ok(())
    })();

    drop(temp_file);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    #[cfg(windows)]
    if target.exists() {
        if let Err(error) = fs::remove_file(target) {
            let _ = fs::remove_file(&temp_path);
            return Err(map_io(target, error));
        }
    }

    if let Err(error) = fs::rename(&temp_path, target) {
        let _ = fs::remove_file(&temp_path);
        return Err(map_io(target, error));
    }

    Ok(())
}

fn map_io(path: &Path, error: io::Error) -> FileError {
    match error.kind() {
        io::ErrorKind::NotFound => FileError::NotFound(path.to_path_buf()),
        _ => FileError::Io {
            path: path.to_path_buf(),
            source: error,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn writes_reads_and_lists_inside_the_workspace() {
        let root = temp_workspace("basic");
        fs::create_dir_all(root.join("src")).unwrap();
        let workspace = LocalFs::new(&root).unwrap();

        workspace.write("src/main.rs", b"fn main() {}").unwrap();
        workspace.write("README.md", b"hello").unwrap();

        assert_eq!(workspace.read("src/main.rs").unwrap(), b"fn main() {}");
        let entries = workspace.list("").unwrap();
        assert_eq!(
            entries,
            [
                FileEntry {
                    name: "README.md".into(),
                    kind: FileKind::File,
                },
                FileEntry {
                    name: "src".into(),
                    kind: FileKind::Directory,
                },
            ]
        );
        assert_eq!(
            workspace.list("src").unwrap(),
            [FileEntry {
                name: "main.rs".into(),
                kind: FileKind::File,
            }]
        );
        assert!(matches!(
            workspace.read("src").unwrap_err(),
            FileError::NotAFile(_)
        ));
        assert!(matches!(
            workspace.list("missing").unwrap_err(),
            FileError::NotFound(_)
        ));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_traversal_absolute_and_empty_paths() {
        let root = temp_workspace("paths");
        let workspace = LocalFs::new(&root).unwrap();

        for path in [
            "../escape",
            "a/../../escape",
            "/etc/passwd",
            "\\windows\\system.ini",
        ] {
            assert!(matches!(
                workspace.read(path).unwrap_err(),
                FileError::InvalidPath(_)
            ));
            assert!(matches!(
                workspace.write(path, b"x").unwrap_err(),
                FileError::InvalidPath(_)
            ));
        }
        assert!(matches!(
            workspace.read("").unwrap_err(),
            FileError::InvalidPath(_)
        ));
        assert!(matches!(
            workspace.write("", b"x").unwrap_err(),
            FileError::InvalidPath(_)
        ));
        assert!(!root.parent().unwrap().join("escape").exists());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_to_write_through_a_symlink_and_reads_are_confined() {
        let root = temp_workspace("symlink-root");
        let outside = temp_workspace("symlink-outside");
        let outside_file = outside.join("secret.txt");
        fs::write(&outside_file, b"secret").unwrap();
        fs::create_dir_all(root.join("nested")).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let workspace = LocalFs::new(&root).unwrap();
            symlink(&outside_file, root.join("leak.txt")).unwrap();
            symlink(&outside, root.join("outside-dir")).unwrap();

            assert!(matches!(
                workspace.read("leak.txt").unwrap_err(),
                FileError::OutsideRoot(_)
            ));
            assert!(matches!(
                workspace.read("outside-dir/secret.txt").unwrap_err(),
                FileError::OutsideRoot(_)
            ));
            assert!(matches!(
                workspace.write("leak.txt", b"overwrite").unwrap_err(),
                FileError::IsSymlink(_)
            ));
            assert!(matches!(
                workspace.write("outside-dir/new.txt", b"new").unwrap_err(),
                FileError::OutsideRoot(_)
            ));
            assert_eq!(fs::read(&outside_file).unwrap(), b"secret");
            assert!(!outside.join("new.txt").exists());

            let listing = workspace.list("").unwrap();
            assert!(
                listing
                    .iter()
                    .any(|entry| { entry.name == "leak.txt" && entry.kind == FileKind::Symlink })
            );
        }

        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_existing_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_workspace("permissions");
        let workspace = LocalFs::new(&root).unwrap();
        workspace.write("notes.md", b"old").unwrap();
        fs::set_permissions(root.join("notes.md"), fs::Permissions::from_mode(0o640)).unwrap();

        workspace.write("notes.md", b"new contents").unwrap();

        assert_eq!(workspace.read("notes.md").unwrap(), b"new contents");
        let mode = fs::metadata(root.join("notes.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o640);
        assert!(fs::read_dir(&root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".clippy-tmp-")
        }));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn write_errors_for_missing_parents_and_directories() {
        let root = temp_workspace("errors");
        let workspace = LocalFs::new(&root).unwrap();
        fs::create_dir(root.join("folder")).unwrap();
        workspace.write("README.md", b"x").unwrap();

        assert!(matches!(
            workspace.write("missing/file.txt", b"x").unwrap_err(),
            FileError::NotFound(_)
        ));
        assert!(matches!(
            workspace.write("folder", b"x").unwrap_err(),
            FileError::NotAFile(_)
        ));
        assert!(matches!(
            workspace.list("README.md").unwrap_err(),
            FileError::NotADirectory(_)
        ));

        fs::remove_dir_all(&root).unwrap();
    }

    fn temp_workspace(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "clippy-kernel-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }
}
