//! Kernel foundation for Studio.
//!
//! Phase 1 starts with the smallest shared primitives: a command registry
//! (the backing store for the command palette and keybindings), a validated
//! workspace root, and root-confined local filesystem operations.

pub mod local_fs;

pub use local_fs::{FileEntry, FileError, FileKind, LocalFs};

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// A user-invokable action exposed through the command palette and keymaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub title: String,
}

impl Command {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
        }
    }
}

/// Errors from kernel state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelError {
    DuplicateCommand(String),
    WorkspaceNotFound(PathBuf),
    WorkspaceNotDirectory(PathBuf),
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateCommand(id) => write!(f, "command `{id}` is already registered"),
            Self::WorkspaceNotFound(path) => {
                write!(f, "workspace path does not exist: {}", path.display())
            }
            Self::WorkspaceNotDirectory(path) => {
                write!(f, "workspace path is not a directory: {}", path.display())
            }
        }
    }
}

impl std::error::Error for KernelError {}

/// Registry of commands available to the UI layer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CommandRegistry {
    commands: BTreeMap<String, Command>,
}

impl CommandRegistry {
    /// Registers a command. IDs must be unique.
    pub fn register(&mut self, command: Command) -> Result<(), KernelError> {
        if self.commands.contains_key(&command.id) {
            return Err(KernelError::DuplicateCommand(command.id));
        }
        self.commands.insert(command.id.clone(), command);
        Ok(())
    }

    /// Looks up a command by ID.
    pub fn get(&self, id: &str) -> Option<&Command> {
        self.commands.get(id)
    }

    /// Iterates over commands in stable ID order.
    pub fn iter(&self) -> impl Iterator<Item = &Command> {
        self.commands.values()
    }

    /// Number of registered commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns `true` when no commands are registered.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// A validated folder opened as a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Opens an existing directory as a workspace.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, KernelError> {
        let root = root.into();
        if !root.exists() {
            return Err(KernelError::WorkspaceNotFound(root));
        }
        if !root.is_dir() {
            return Err(KernelError::WorkspaceNotDirectory(root));
        }
        Ok(Self { root })
    }

    /// Returns the workspace root.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_looks_up_commands_in_stable_order() {
        let mut registry = CommandRegistry::default();
        registry
            .register(Command::new("workspace.open", "Open Workspace"))
            .unwrap();
        registry
            .register(Command::new("editor.save", "Save File"))
            .unwrap();

        assert_eq!(registry.len(), 2);
        assert_eq!(registry.get("editor.save").unwrap().title, "Save File");
        let ids: Vec<_> = registry.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["editor.save", "workspace.open"]);
    }

    #[test]
    fn rejects_duplicate_command_ids() {
        let mut registry = CommandRegistry::default();
        registry
            .register(Command::new("editor.save", "Save File"))
            .unwrap();
        assert_eq!(
            registry.register(Command::new("editor.save", "Save Again")),
            Err(KernelError::DuplicateCommand("editor.save".into()))
        );
    }

    #[test]
    fn opens_an_existing_directory_as_workspace() {
        let workspace = Workspace::open(".").unwrap();
        assert!(workspace.root().is_dir());
    }

    #[test]
    fn rejects_missing_workspace_path() {
        let missing = std::env::temp_dir().join("studio-definitely-missing-path");
        let _ = std::fs::remove_dir_all(&missing);

        assert_eq!(
            Workspace::open(&missing),
            Err(KernelError::WorkspaceNotFound(missing))
        );
    }
}
