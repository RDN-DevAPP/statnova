//! Per-dataset Undo / Redo history stack for the interactive Data Editor.

use std::collections::VecDeque;

use stat_core::prelude::{CellInput, Dataset, StatResult};

/// Maximum number of undo steps retained per dataset.
pub const MAX_HISTORY: usize = 50;

/// Payload describing how to revert and re-apply an edit step.
#[derive(Debug, Clone)]
pub enum HistoryKind {
    /// Single-cell value change within existing dataset dimensions.
    CellDelta {
        row: usize,
        var_name: String,
        old_value: CellInput,
        new_value: CellInput,
    },
    /// Structural or multi-cell mutation backed by before/after dataset snapshots.
    ///
    /// Polars `DataFrame::clone()` shares buffers via `Arc`, keeping structural
    /// snapshots fast and memory-light while guaranteeing exact schema/metadata parity.
    Snapshot {
        before: Box<Dataset>,
        after: Box<Dataset>,
    },
}

/// One undoable/redoable edit operation.
#[derive(Debug, Clone)]
pub struct HistoryEntry {
    /// Human-readable label shown on Edit -> Undo / Redo.
    pub description: String,
    /// Delta or snapshot pair.
    pub kind: HistoryKind,
}

/// Bounded undo/redo stack for one dataset.
#[derive(Debug, Clone, Default)]
pub struct EditHistory {
    undo_stack: VecDeque<HistoryEntry>,
    redo_stack: VecDeque<HistoryEntry>,
}

impl EditHistory {
    /// Creates an empty history stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a completed operation and clears the redo branch.
    pub fn push(&mut self, entry: HistoryEntry) {
        self.redo_stack.clear();
        self.undo_stack.push_back(entry);
        while self.undo_stack.len() > MAX_HISTORY {
            self.undo_stack.pop_front();
        }
    }

    /// Convenience helper for recording a single-cell delta.
    pub fn push_cell_delta(
        &mut self,
        description: impl Into<String>,
        row: usize,
        var_name: impl Into<String>,
        old_value: CellInput,
        new_value: CellInput,
    ) {
        self.push(HistoryEntry {
            description: description.into(),
            kind: HistoryKind::CellDelta {
                row,
                var_name: var_name.into(),
                old_value,
                new_value,
            },
        });
    }

    /// Convenience helper for recording a structural before/after snapshot.
    pub fn push_snapshot(
        &mut self,
        description: impl Into<String>,
        before: Dataset,
        after: Dataset,
    ) {
        self.push(HistoryEntry {
            description: description.into(),
            kind: HistoryKind::Snapshot {
                before: Box::new(before),
                after: Box::new(after),
            },
        });
    }

    /// Reverts the most recent edit on `current`, returning its description.
    pub fn undo(&mut self, current: &mut Dataset) -> StatResult<Option<String>> {
        let Some(entry) = self.undo_stack.pop_back() else {
            return Ok(None);
        };
        let label = entry.description.clone();
        match &entry.kind {
            HistoryKind::CellDelta {
                row,
                var_name,
                old_value,
                ..
            } => {
                let was_modified = current.is_modified;
                current.set_cell(*row, var_name, old_value.clone())?;
                current.is_modified = was_modified || !self.undo_stack.is_empty();
            }
            HistoryKind::Snapshot { before, .. } => {
                *current = (**before).clone();
            }
        }
        self.redo_stack.push_back(entry);
        while self.redo_stack.len() > MAX_HISTORY {
            self.redo_stack.pop_front();
        }
        Ok(Some(label))
    }

    /// Re-applies the most recently undone edit on `current`, returning its description.
    pub fn redo(&mut self, current: &mut Dataset) -> StatResult<Option<String>> {
        let Some(entry) = self.redo_stack.pop_back() else {
            return Ok(None);
        };
        let label = entry.description.clone();
        match &entry.kind {
            HistoryKind::CellDelta {
                row,
                var_name,
                new_value,
                ..
            } => {
                current.set_cell(*row, var_name, new_value.clone())?;
            }
            HistoryKind::Snapshot { after, .. } => {
                *current = (**after).clone();
            }
        }
        self.undo_stack.push_back(entry);
        while self.undo_stack.len() > MAX_HISTORY {
            self.undo_stack.pop_front();
        }
        Ok(Some(label))
    }

    /// `true` if at least one step can be undone.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// `true` if at least one step can be redone.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Description of the next step to undo, if any.
    pub fn undo_label(&self) -> Option<String> {
        self.undo_stack.back().map(|e| e.description.clone())
    }

    /// Description of the next step to redo, if any.
    pub fn redo_label(&self) -> Option<String> {
        self.redo_stack.back().map(|e| e.description.clone())
    }

    /// Clears all undo and redo entries.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::{Column, DataFrame, PlSmallStr};
    use stat_core::prelude::VariableMetadata;

    fn sample_ds() -> Dataset {
        let df = DataFrame::new_infer_height(vec![Column::new(
            PlSmallStr::from("x"),
            &[10.0f64, 20.0, 30.0],
        )])
        .unwrap();
        Dataset::from_dataframe("HistTest", df).unwrap()
    }

    #[test]
    fn cell_delta_undo_redo_works() {
        let mut ds = sample_ds();
        let mut hist = EditHistory::new();

        ds.set_cell(1, "x", CellInput::Numeric(99.0)).unwrap();
        hist.push_cell_delta(
            "Edit x[2]",
            1,
            "x",
            CellInput::Numeric(20.0),
            CellInput::Numeric(99.0),
        );

        assert!(hist.can_undo());
        assert!(!hist.can_redo());
        assert_eq!(hist.undo(&mut ds).unwrap().as_deref(), Some("Edit x[2]"));
        assert_eq!(
            ds.extract_valid_f64("x", true, false).unwrap(),
            vec![Some(10.0), Some(20.0), Some(30.0)]
        );

        assert!(hist.can_redo());
        assert_eq!(hist.redo(&mut ds).unwrap().as_deref(), Some("Edit x[2]"));
        assert_eq!(
            ds.extract_valid_f64("x", true, false).unwrap(),
            vec![Some(10.0), Some(99.0), Some(30.0)]
        );
    }

    #[test]
    fn snapshot_caps_at_max_history_and_clears_redo_on_new_edit() {
        let mut ds = Dataset::new("CapTest");
        ds.insert_empty_variable_at(0, VariableMetadata::new_numeric("a").unwrap())
            .unwrap();
        let mut hist = EditHistory::new();

        for i in 0..(MAX_HISTORY + 10) {
            let before = ds.clone();
            ds.set_cell(0, "a", CellInput::Numeric(i as f64)).unwrap();
            let after = ds.clone();
            hist.push_snapshot(format!("Set {i}"), before, after);
        }

        let mut count = 0;
        while hist.undo(&mut ds).unwrap().is_some() {
            count += 1;
        }
        assert_eq!(count, MAX_HISTORY);

        // Redo once, then push a new edit -> redo branch clears.
        hist.redo(&mut ds).unwrap();
        assert!(hist.can_redo());
        hist.push_cell_delta(
            "New edit",
            0,
            "a",
            CellInput::Empty,
            CellInput::Numeric(5.0),
        );
        assert!(!hist.can_redo());
    }
}
