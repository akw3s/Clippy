//! Text engine foundation for Clippy.
//!
//! The first milestone is deliberately small: a UTF-8 buffer with safe
//! character-boundary edits and undo/redo. Rope storage, selections,
//! multi-cursor edits, and incremental syntax parsing build on this API later.

use std::fmt;
use std::ops::Range;

/// An editable UTF-8 text buffer with linear undo/redo history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Buffer {
    text: String,
    undo_stack: Vec<Edit>,
    redo_stack: Vec<Edit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    start: usize,
    removed: String,
    inserted: String,
}

/// Errors returned when an edit range is invalid for the current buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufferError {
    OutOfBounds { index: usize, len: usize },
    NotCharBoundary(usize),
    RangeOutOfOrder { start: usize, end: usize },
}

impl fmt::Display for BufferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfBounds { index, len } => {
                write!(f, "index {index} is out of bounds for buffer length {len}")
            }
            Self::NotCharBoundary(index) => {
                write!(f, "index {index} is not a UTF-8 character boundary")
            }
            Self::RangeOutOfOrder { start, end } => {
                write!(f, "range start {start} is after range end {end}")
            }
        }
    }
}

impl std::error::Error for BufferError {}

impl Buffer {
    /// Creates a buffer containing `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Returns the buffer contents.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the buffer length in bytes.
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Returns `true` when the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Inserts `text` at byte offset `index`.
    pub fn insert(&mut self, index: usize, text: &str) -> Result<(), BufferError> {
        self.replace(index..index, text).map(|_| ())
    }

    /// Deletes `range` and returns the removed text.
    pub fn delete(&mut self, range: Range<usize>) -> Result<String, BufferError> {
        self.replace(range, "")
    }

    /// Replaces `range` with `replacement` and returns the removed text.
    ///
    /// `start` and `end` are byte offsets and must lie on UTF-8 character
    /// boundaries. A no-op replacement does not create an undo entry.
    pub fn replace(
        &mut self,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<String, BufferError> {
        self.validate_range(&range)?;

        let removed = self.text[range.clone()].to_owned();
        if removed == replacement {
            return Ok(removed);
        }

        self.text.replace_range(range.clone(), replacement);
        self.undo_stack.push(Edit {
            start: range.start,
            removed: removed.clone(),
            inserted: replacement.to_owned(),
        });
        self.redo_stack.clear();
        Ok(removed)
    }

    /// Returns `true` when there is an edit to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns `true` when there is an undone edit to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Reverts the most recent edit. Returns `true` if an edit was undone.
    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.undo_stack.pop() else {
            return false;
        };

        let inserted_end = edit.start + edit.inserted.len();
        self.text
            .replace_range(edit.start..inserted_end, &edit.removed);
        self.redo_stack.push(edit);
        true
    }

    /// Reapplies the most recently undone edit. Returns `true` if an edit was redone.
    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo_stack.pop() else {
            return false;
        };

        let removed_end = edit.start + edit.removed.len();
        self.text
            .replace_range(edit.start..removed_end, &edit.inserted);
        self.undo_stack.push(edit);
        true
    }

    fn validate_range(&self, range: &Range<usize>) -> Result<(), BufferError> {
        if range.start > range.end {
            return Err(BufferError::RangeOutOfOrder {
                start: range.start,
                end: range.end,
            });
        }
        if range.end > self.text.len() {
            return Err(BufferError::OutOfBounds {
                index: range.end,
                len: self.text.len(),
            });
        }
        if !self.text.is_char_boundary(range.start) {
            return Err(BufferError::NotCharBoundary(range.start));
        }
        if !self.text.is_char_boundary(range.end) {
            return Err(BufferError::NotCharBoundary(range.end));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_delete_text() {
        let mut buffer = Buffer::new("Hello, world!");
        buffer.insert(7, "Clippy ").unwrap();
        assert_eq!(buffer.text(), "Hello, Clippy world!");

        let removed = buffer.delete(7..14).unwrap();
        assert_eq!(removed, "Clippy ");
        assert_eq!(buffer.text(), "Hello, world!");
    }

    #[test]
    fn undo_and_redo_multiple_edits() {
        let mut buffer = Buffer::new("base");
        buffer.insert(4, " one").unwrap();
        buffer.insert(8, " two").unwrap();
        assert_eq!(buffer.text(), "base one two");

        assert!(buffer.undo());
        assert_eq!(buffer.text(), "base one");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "base");
        assert!(!buffer.undo());

        assert!(buffer.redo());
        assert_eq!(buffer.text(), "base one");
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "base one two");
        assert!(!buffer.redo());
    }

    #[test]
    fn new_edit_clears_redo_history() {
        let mut buffer = Buffer::new("a");
        buffer.insert(1, "b").unwrap();
        buffer.undo();
        buffer.insert(0, "c").unwrap();

        assert_eq!(buffer.text(), "ca");
        assert!(!buffer.can_redo());
        assert!(!buffer.redo());
    }

    #[test]
    fn rejects_invalid_utf8_boundaries() {
        let mut buffer = Buffer::new("é");
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.insert(1, "x"), Err(BufferError::NotCharBoundary(1)));
        assert_eq!(buffer.text(), "é");
    }

    #[test]
    fn rejects_out_of_order_and_out_of_bounds_ranges() {
        let mut buffer = Buffer::new("abc");
        assert_eq!(
            buffer.delete(Range { start: 2, end: 1 }),
            Err(BufferError::RangeOutOfOrder { start: 2, end: 1 })
        );
        assert_eq!(
            buffer.delete(0..4),
            Err(BufferError::OutOfBounds { index: 4, len: 3 })
        );
        assert_eq!(buffer.text(), "abc");
    }

    #[test]
    fn handles_unicode_replacements() {
        let mut buffer = Buffer::new("rust 🦀");
        buffer.replace(5..9, "crab").unwrap();
        assert_eq!(buffer.text(), "rust crab");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "rust 🦀");
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "rust crab");
    }

    #[test]
    fn no_op_replacements_do_not_pollute_history() {
        let mut buffer = Buffer::new("same");
        buffer.replace(1..3, "am").unwrap();
        assert!(!buffer.can_undo());
        assert!(!buffer.can_redo());
    }
}
