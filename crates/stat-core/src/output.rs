//! UI-agnostic output document model (Output Viewer, pivot tables, charts).
//!
//! The same structures feed the classic Output Viewer, Workbook mode, the
//! Pivot Table Editor and exporters (Word/PDF/Excel/LaTeX). Everything here is
//! `Clone + Debug + PartialEq + Serialize + Deserialize`.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{StatError, StatResult};

/// Visual preset applied to a pivot table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TableStylePreset {
    /// APA 7th edition style.
    ApaStyle,
    /// Classic IBM SPSS look.
    #[default]
    SpssClassic,
    /// Compact, dense layout.
    Compact,
    /// Academic journal look.
    Academic,
}

/// Value of a pivot table cell.
///
/// Wire format: adjacently tagged (`{"kind": ..., "value": ...}`) so that
/// primitive payloads (`Integer`, `PValue`, `Text`) serialize without error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    /// Real number with fixed decimals.
    Number {
        /// Value.
        value: f64,
        /// Displayed decimals.
        decimals: u8,
    },
    /// Integer (counts, degrees of freedom, ...).
    Integer(i64),
    /// Percentage (value already in percent units, e.g. `45.2`).
    Percent {
        /// Value in percent.
        value: f64,
        /// Displayed decimals.
        decimals: u8,
    },
    /// Significance level, displayed in APA style.
    PValue(f64),
    /// Free text.
    Text(String),
    /// Missing statistic (displayed as `.` like SPSS).
    Missing,
    /// Empty cell.
    Empty,
}

/// Formats a p-value APA-style: `< .001` below 0.001, otherwise three decimals
/// without the leading zero (e.g. `.045`, `1.000`).
pub fn format_p_value_apa(p: f64) -> String {
    if p.is_nan() {
        return ".".to_string();
    }
    if p < 0.001 {
        return "< .001".to_string();
    }
    let s = format!("{p:.3}");
    match s.strip_prefix("0.") {
        Some(rest) => format!(".{rest}"),
        None => s,
    }
}

impl CellValue {
    /// Display text of the cell.
    pub fn format(&self) -> String {
        match self {
            CellValue::Number { value, decimals } => {
                format!("{value:.prec$}", prec = usize::from(*decimals))
            }
            CellValue::Integer(v) => v.to_string(),
            CellValue::Percent { value, decimals } => {
                format!("{value:.prec$}%", prec = usize::from(*decimals))
            }
            CellValue::PValue(p) => format_p_value_apa(*p),
            CellValue::Text(t) => t.clone(),
            CellValue::Missing => ".".to_string(),
            CellValue::Empty => String::new(),
        }
    }
}

/// A (possibly nested) category of a pivot dimension.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionCategory {
    /// Category label.
    pub label: String,
    /// Child categories (empty for a leaf).
    pub children: Vec<DimensionCategory>,
}

impl DimensionCategory {
    /// Builds a leaf category.
    pub fn leaf(label: impl Into<String>) -> Self {
        DimensionCategory {
            label: label.into(),
            children: Vec::new(),
        }
    }

    /// Number of leaves under (and including) this category.
    pub fn leaf_count(&self) -> usize {
        if self.children.is_empty() {
            1
        } else {
            self.children
                .iter()
                .map(DimensionCategory::leaf_count)
                .sum()
        }
    }

    fn collect_leaf_paths(&self, prefix: &str, out: &mut Vec<String>) {
        let path = if prefix.is_empty() {
            self.label.clone()
        } else {
            format!("{prefix} / {}", self.label)
        };
        if self.children.is_empty() {
            out.push(path);
        } else {
            for c in &self.children {
                c.collect_leaf_paths(&path, out);
            }
        }
    }
}

/// A pivot table dimension (e.g. "Statistics", "Variables").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotDimension {
    /// Dimension name.
    pub name: String,
    /// Top-level categories.
    pub categories: Vec<DimensionCategory>,
}

impl PivotDimension {
    /// Builds a flat dimension from leaf labels.
    pub fn from_labels<S: Into<String>>(
        name: impl Into<String>,
        labels: impl IntoIterator<Item = S>,
    ) -> Self {
        PivotDimension {
            name: name.into(),
            categories: labels.into_iter().map(DimensionCategory::leaf).collect(),
        }
    }

    /// Total number of leaf categories.
    pub fn leaf_count(&self) -> usize {
        self.categories
            .iter()
            .map(DimensionCategory::leaf_count)
            .sum()
    }

    /// Leaf labels with group paths joined by ` / `.
    pub fn leaf_labels(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.leaf_count());
        for c in &self.categories {
            c.collect_leaf_paths("", &mut out);
        }
        out
    }
}

/// A single data cell of a pivot table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotCell {
    /// Leaf index per dimension, ordered `[layer..., row..., col...]`.
    pub coords: Vec<usize>,
    /// Cell value.
    pub value: CellValue,
    /// Footnote keys attached to the cell.
    pub footnote_refs: Vec<String>,
}

/// A multidimensional SPSS-style pivot table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotTable {
    /// Unique id.
    pub id: Uuid,
    /// Title.
    pub title: String,
    /// Optional caption.
    pub caption: Option<String>,
    /// Style preset.
    pub style: TableStylePreset,
    /// Row dimensions (outer to inner).
    pub row_dimensions: Vec<PivotDimension>,
    /// Column dimensions (outer to inner).
    pub col_dimensions: Vec<PivotDimension>,
    /// Layer dimensions.
    pub layer_dimensions: Vec<PivotDimension>,
    /// Sparse cells.
    pub cells: Vec<PivotCell>,
    /// Footnotes (`key` → text) in display order.
    pub footnotes: IndexMap<String, String>,
}

/// Cartesian product of leaf labels/indices across dimensions.
fn cartesian(dims: &[PivotDimension]) -> Vec<(Vec<usize>, Vec<String>)> {
    let mut acc: Vec<(Vec<usize>, Vec<String>)> = vec![(Vec::new(), Vec::new())];
    for dim in dims {
        let labels = dim.leaf_labels();
        let mut next = Vec::with_capacity(acc.len() * labels.len().max(1));
        for (idx, lbl) in &acc {
            for (i, l) in labels.iter().enumerate() {
                let mut idx2 = idx.clone();
                idx2.push(i);
                let mut lbl2 = lbl.clone();
                lbl2.push(l.clone());
                next.push((idx2, lbl2));
            }
        }
        acc = next;
    }
    acc
}

impl PivotTable {
    /// Builds a 2-D table with one row and one column dimension.
    pub fn new_simple_2d(
        title: impl Into<String>,
        row_dim_name: impl Into<String>,
        row_labels: Vec<String>,
        col_dim_name: impl Into<String>,
        col_labels: Vec<String>,
        matrix_values: Vec<Vec<CellValue>>,
    ) -> StatResult<Self> {
        if matrix_values.len() != row_labels.len() {
            return Err(StatError::InvalidParameter {
                name: "matrix_values".into(),
                reason: format!(
                    "expected {} rows, got {}",
                    row_labels.len(),
                    matrix_values.len()
                ),
            });
        }
        if let Some((i, row)) = matrix_values
            .iter()
            .enumerate()
            .find(|(_, r)| r.len() != col_labels.len())
        {
            return Err(StatError::InvalidParameter {
                name: "matrix_values".into(),
                reason: format!(
                    "row {i} has {} values, expected {}",
                    row.len(),
                    col_labels.len()
                ),
            });
        }
        let cells = matrix_values
            .into_iter()
            .enumerate()
            .flat_map(|(r, row)| {
                row.into_iter()
                    .enumerate()
                    .map(move |(c, value)| PivotCell {
                        coords: vec![r, c],
                        value,
                        footnote_refs: Vec::new(),
                    })
            })
            .collect();
        Ok(PivotTable {
            id: Uuid::new_v4(),
            title: title.into(),
            caption: None,
            style: TableStylePreset::default(),
            row_dimensions: vec![PivotDimension::from_labels(row_dim_name, row_labels)],
            col_dimensions: vec![PivotDimension::from_labels(col_dim_name, col_labels)],
            layer_dimensions: Vec::new(),
            cells,
            footnotes: IndexMap::new(),
        })
    }

    /// Adds (or replaces) a footnote.
    pub fn add_footnote(&mut self, key: impl Into<String>, text: impl Into<String>) {
        self.footnotes.insert(key.into(), text.into());
    }

    /// Finds a cell by its coordinates.
    pub fn get_cell(&self, coords: &[usize]) -> Option<&PivotCell> {
        self.cells.iter().find(|c| c.coords == coords)
    }

    /// Mutable access to a cell by its coordinates.
    pub fn get_cell_mut(&mut self, coords: &[usize]) -> Option<&mut PivotCell> {
        self.cells.iter_mut().find(|c| c.coords == coords)
    }

    /// Renders the table (first layer) as aligned ASCII text.
    pub fn to_plain_text(&self) -> String {
        let cell_map: HashMap<&[usize], &PivotCell> = self
            .cells
            .iter()
            .map(|c| (c.coords.as_slice(), c))
            .collect();
        let layer_prefix = vec![0usize; self.layer_dimensions.len()];
        let rows = cartesian(&self.row_dimensions);
        let cols = cartesian(&self.col_dimensions);
        let n_row_hdr = self.row_dimensions.len();

        let mut grid: Vec<Vec<String>> = Vec::with_capacity(rows.len() + 1);
        let mut header: Vec<String> = self.row_dimensions.iter().map(|d| d.name.clone()).collect();
        header.extend(cols.iter().map(|(_, l)| l.join(" / ")));
        grid.push(header);
        for (r_idx, r_lbl) in &rows {
            let mut line = r_lbl.clone();
            for (c_idx, _) in &cols {
                let mut coords = layer_prefix.clone();
                coords.extend_from_slice(r_idx);
                coords.extend_from_slice(c_idx);
                let text = match cell_map.get(coords.as_slice()) {
                    Some(cell) => {
                        let mut t = cell.value.format();
                        if !cell.footnote_refs.is_empty() {
                            t.push_str(&format!("^{}", cell.footnote_refs.join(",")));
                        }
                        t
                    }
                    None => String::new(),
                };
                line.push(text);
            }
            grid.push(line);
        }

        let n_cols = grid.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<usize> = (0..n_cols)
            .map(|c| {
                grid.iter()
                    .filter_map(|row| row.get(c))
                    .map(|s| s.chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let sep: String = {
            let mut s = String::from("+");
            for w in &widths {
                s.push_str(&"-".repeat(w + 2));
                s.push('+');
            }
            s
        };

        let mut out = String::new();
        out.push_str(&self.title);
        out.push('\n');
        if !self.layer_dimensions.is_empty() {
            let layers: Vec<String> = self
                .layer_dimensions
                .iter()
                .map(|d| {
                    let first = d.leaf_labels().into_iter().next().unwrap_or_default();
                    format!("{}: {first}", d.name)
                })
                .collect();
            out.push_str(&format!("[Layer] {}\n", layers.join(", ")));
        }
        out.push_str(&sep);
        out.push('\n');
        for (i, row) in grid.iter().enumerate() {
            out.push('|');
            for (c, w) in widths.iter().enumerate() {
                let text = row.get(c).map(String::as_str).unwrap_or("");
                let pad = w - text.chars().count();
                if c < n_row_hdr || i == 0 {
                    out.push_str(&format!(" {text}{} |", " ".repeat(pad)));
                } else {
                    out.push_str(&format!(" {}{text} |", " ".repeat(pad)));
                }
            }
            out.push('\n');
            if i == 0 {
                out.push_str(&sep);
                out.push('\n');
            }
        }
        out.push_str(&sep);
        out.push('\n');
        for (key, text) in &self.footnotes {
            out.push_str(&format!("{key}. {text}\n"));
        }
        if let Some(caption) = &self.caption {
            out.push_str(caption);
            out.push('\n');
        }
        out
    }
}

/// Chart families supported by the chart builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartType {
    /// Bar chart.
    Bar,
    /// Line chart.
    Line,
    /// Area chart.
    Area,
    /// Pie chart.
    Pie,
    /// Histogram.
    Histogram,
    /// Box plot.
    Boxplot,
    /// 2-D scatter plot.
    Scatter,
    /// 3-D scatter plot.
    Scatter3D,
    /// Q-Q plot.
    QQPlot,
    /// P-P plot.
    PPPlot,
    /// ROC curve.
    ROC,
    /// Dendrogram.
    Dendrogram,
    /// Scree plot.
    ScreePlot,
    /// SPC control chart.
    ControlChart,
    /// Pareto chart.
    Pareto,
    /// Forest plot.
    ForestPlot,
    /// Funnel plot.
    FunnelPlot,
    /// Kaplan–Meier survival curve.
    KaplanMeier,
    /// ACF / PACF correlogram.
    AcfPacf,
    /// Geographic map.
    GeoMap,
    /// Custom chart.
    Custom,
}

/// Renderer-agnostic chart specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartSpec {
    /// Unique id.
    pub id: Uuid,
    /// Chart type.
    pub chart_type: ChartType,
    /// Title.
    pub title: String,
    /// Optional subtitle.
    pub subtitle: Option<String>,
    /// Renderer-specific JSON (e.g. a Vega-Lite / ECharts spec).
    pub spec_json: serde_json::Value,
}

/// An item of the output document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum OutputItem {
    /// Heading.
    Title(String),
    /// Key/value notes (SPSS "Notes" table).
    Notes(Vec<(String, String)>),
    /// Pivot table.
    PivotTable(PivotTable),
    /// Free text block.
    TextBlock(String),
    /// Chart.
    Chart(ChartSpec),
    /// Warning box.
    Warning(String),
}

/// Complete output of one procedure run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcedureOutput {
    /// Unique id.
    pub id: Uuid,
    /// Canonical procedure id (e.g. `base.descriptives`).
    pub procedure_id: String,
    /// Output title.
    pub title: String,
    /// Equivalent command syntax, if available.
    pub syntax: Option<String>,
    /// Creation time.
    pub timestamp: DateTime<Utc>,
    /// Execution time in milliseconds (filled by the registry).
    pub execution_time_ms: u64,
    /// Output items in display order.
    pub items: Vec<OutputItem>,
    /// Procedure-level warnings.
    pub warnings: Vec<String>,
}

impl ProcedureOutput {
    /// Creates an empty output stamped with the current time.
    pub fn new(procedure_id: impl Into<String>, title: impl Into<String>) -> Self {
        ProcedureOutput {
            id: Uuid::new_v4(),
            procedure_id: procedure_id.into(),
            title: title.into(),
            syntax: None,
            timestamp: Utc::now(),
            execution_time_ms: 0,
            items: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Appends an item.
    pub fn push_item(&mut self, item: OutputItem) {
        self.items.push(item);
    }

    /// Iterates over the pivot tables of this output.
    pub fn pivot_tables(&self) -> impl Iterator<Item = &PivotTable> {
        self.items.iter().filter_map(|i| match i {
            OutputItem::PivotTable(t) => Some(t),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p_value_formatting() {
        assert_eq!(format_p_value_apa(0.0004), "< .001");
        assert_eq!(format_p_value_apa(0.001), ".001");
        assert_eq!(format_p_value_apa(0.04512), ".045");
        assert_eq!(format_p_value_apa(1.0), "1.000");
        assert_eq!(CellValue::PValue(0.5).format(), ".500");
    }

    #[test]
    fn cell_formatting() {
        assert_eq!(
            CellValue::Number {
                value: 12.3456,
                decimals: 2
            }
            .format(),
            "12.35"
        );
        assert_eq!(CellValue::Integer(42).format(), "42");
        assert_eq!(
            CellValue::Percent {
                value: 45.25,
                decimals: 1
            }
            .format(),
            "45.2%"
        );
        assert_eq!(CellValue::Missing.format(), ".");
        assert_eq!(CellValue::Empty.format(), "");
    }

    #[test]
    fn nested_dimensions_count_leaves() {
        let dim = PivotDimension {
            name: "Group".into(),
            categories: vec![
                DimensionCategory {
                    label: "A".into(),
                    children: vec![DimensionCategory::leaf("a1"), DimensionCategory::leaf("a2")],
                },
                DimensionCategory::leaf("B"),
            ],
        };
        assert_eq!(dim.leaf_count(), 3);
        assert_eq!(dim.leaf_labels(), vec!["A / a1", "A / a2", "B"]);
    }

    #[test]
    fn simple_2d_rejects_bad_shapes() {
        let r = PivotTable::new_simple_2d(
            "T",
            "R",
            vec!["r1".into()],
            "C",
            vec!["c1".into(), "c2".into()],
            vec![vec![CellValue::Integer(1)]],
        );
        assert!(matches!(r, Err(StatError::InvalidParameter { .. })));
        let r = PivotTable::new_simple_2d("T", "R", vec![], "C", vec![], vec![vec![]]);
        assert!(r.is_err());
    }

    #[test]
    fn cell_value_roundtrip_all_variants() {
        let all = vec![
            CellValue::Number {
                value: 1.5,
                decimals: 2,
            },
            CellValue::Integer(-3),
            CellValue::Percent {
                value: 12.5,
                decimals: 1,
            },
            CellValue::PValue(0.01),
            CellValue::Text("x".into()),
            CellValue::Missing,
            CellValue::Empty,
        ];
        let json = serde_json::to_string(&all).unwrap();
        let back: Vec<CellValue> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, all);
    }
}
