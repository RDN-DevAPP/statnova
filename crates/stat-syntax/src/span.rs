//! Source span tracking for SPSS syntax tokens, statements, and diagnostics.

use serde::{Deserialize, Serialize};

/// Byte offsets and 1-based line/column positions inside an SPSS syntax script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SourceSpan {
    /// Inclusive starting byte offset.
    pub start_byte: usize,
    /// Exclusive ending byte offset.
    pub end_byte: usize,
    /// 1-based starting line number.
    pub start_line: usize,
    /// 1-based starting column number (in Unicode scalar values).
    pub start_col: usize,
    /// 1-based ending line number.
    pub end_line: usize,
    /// 1-based ending column number (in Unicode scalar values).
    pub end_col: usize,
}

impl SourceSpan {
    /// Creates a new span from explicit offsets and line/column coordinates.
    pub const fn new(
        start_byte: usize,
        end_byte: usize,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> Self {
        Self {
            start_byte,
            end_byte,
            start_line,
            start_col,
            end_line,
            end_col,
        }
    }

    /// Merges two spans into one covering from the earliest start to the latest end.
    pub fn merge(self, other: Self) -> Self {
        let (start_byte, start_line, start_col) = if self.start_byte <= other.start_byte {
            (self.start_byte, self.start_line, self.start_col)
        } else {
            (other.start_byte, other.start_line, other.start_col)
        };
        let (end_byte, end_line, end_col) = if self.end_byte >= other.end_byte {
            (self.end_byte, self.end_line, self.end_col)
        } else {
            (other.end_byte, other.end_line, other.end_col)
        };
        Self {
            start_byte,
            end_byte,
            start_line,
            start_col,
            end_line,
            end_col,
        }
    }
}

/// Precomputed line-start byte offsets for fast offset-to-(line, col) conversion.
#[derive(Debug, Clone)]
pub struct LineIndex {
    line_starts: Vec<usize>,
    source_len: usize,
}

impl LineIndex {
    /// Builds a `LineIndex` for `source`.
    pub fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            line_starts,
            source_len: source.len(),
        }
    }

    /// Resolves a byte offset in `source` to a 1-based `(line, col)` pair.
    pub fn line_col(&self, source: &str, byte_offset: usize) -> (usize, usize) {
        let clamped = byte_offset.min(self.source_len);
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts.get(line_idx).copied().unwrap_or(0);
        let prefix = source.get(line_start..clamped).unwrap_or("");
        let col = prefix.chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Constructs a [`SourceSpan`] from `[start_byte, end_byte)`.
    pub fn span(&self, source: &str, start_byte: usize, end_byte: usize) -> SourceSpan {
        let s = start_byte.min(self.source_len);
        let e = end_byte.max(s).min(self.source_len);
        let (start_line, start_col) = self.line_col(source, s);
        let (end_line, end_col) = self.line_col(source, e);
        SourceSpan::new(s, e, start_line, start_col, end_line, end_col)
    }
}
