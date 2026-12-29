//! Multidimensional Pivot Table Engine (Pivoting Trays, Transpose, exact coordinate
//! permutation, cell/decimal/footnote editing, APA formatting, and 2D grid flattening).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{CellValue, PivotCell, PivotDimension, PivotTable, TableStylePreset};

use crate::error::{OutputError, OutputResult};

/// Dimension tray inside the SPSS Pivot Table Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimensionTray {
    /// Layer dimension tray (interactive slice selector).
    Layer,
    /// Row stub dimension tray.
    Row,
    /// Column header dimension tray.
    Column,
}

/// Interactive edit action applied to a [`PivotTable`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PivotAction {
    /// Swaps all Row dimensions with all Column dimensions, permuting every cell coordinate.
    TransposeRowsAndColumns,
    /// Moves one dimension from `(from_tray, from_index)` to `(to_tray, to_index)`.
    MoveDimension {
        from_tray: DimensionTray,
        from_index: usize,
        to_tray: DimensionTray,
        to_index: usize,
    },
    /// Swaps two dimensions at arbitrary tray positions.
    SwapDimensions {
        tray_a: DimensionTray,
        index_a: usize,
        tray_b: DimensionTray,
        index_b: usize,
    },
    /// Updates (or inserts) a cell value at exact multidimensional `coords`.
    SetCellValue {
        coords: Vec<usize>,
        value: CellValue,
    },
    /// Sets decimal precision on all numeric/percent cells in a specific leaf column.
    SetColumnDecimals { col_leaf_index: usize, decimals: u8 },
    /// Sets decimal precision globally across all numeric/percent cells in the table.
    SetTableDecimals { decimals: u8 },
    /// Updates the table title and optional caption.
    UpdateTitle {
        title: String,
        caption: Option<String>,
    },
    /// Changes the TableLook style preset (`ApaStyle`, `SpssClassic`, `Compact`, `Academic`).
    SetStylePreset { preset: TableStylePreset },
    /// Inserts or updates a footnote by key (e.g. `"a"` -> `"Dependent Variable: Y"`).
    UpsertFootnote { key: String, text: String },
    /// Removes a footnote and strips any cell references to that key.
    RemoveFootnote { key: String },
    /// Toggles whether rows containing only Empty/Missing values are hidden on render.
    ToggleHideEmptyRows { hide: bool },
}

/// Text alignment hint for rendered table cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellAlign {
    Left,
    Right,
    Center,
}

/// Options controlling how a [`PivotTable`] is flattened into a [`RenderedPivotGrid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PivotRenderOptions {
    /// Include footnote markers and footnote list.
    pub show_footnotes: bool,
    /// Omit body rows whose data cells are all `Empty` or `Missing`.
    pub hide_empty_rows: bool,
    /// Omit data columns whose cells are all `Empty` or `Missing`.
    pub hide_empty_cols: bool,
}

impl Default for PivotRenderOptions {
    fn default() -> Self {
        Self {
            show_footnotes: true,
            hide_empty_rows: false,
            hide_empty_cols: false,
        }
    }
}

/// Layer selector descriptor displayed above a 3D+ Pivot Table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerSelectorInfo {
    /// Dimension name (e.g. `"Wilayah"`).
    pub dimension_name: String,
    /// Ordered leaf labels (e.g. `["Jawa", "Luar Jawa"]`).
    pub options: Vec<String>,
    /// Currently active leaf index.
    pub active_index: usize,
}

/// One header cell (row stub or column header) with span metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedHeaderCell {
    /// Header display text.
    pub label: String,
    /// Horizontal span across leaf columns.
    pub col_span: usize,
    /// Vertical span across rows.
    pub row_span: usize,
    /// `true` if this cell is covered by an earlier vertical `row_span` cell.
    pub is_vmerge_continuation: bool,
}

/// One rendered data cell inside a body row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedDataCell {
    /// Full multidimensional coordinates `[layer..., row..., col...]`.
    pub coords: Vec<usize>,
    /// Original typed value.
    pub raw_value: CellValue,
    /// Formatted display string respecting `TableStylePreset` (APA p-values, decimals, etc.).
    pub formatted_text: String,
    /// Alignment hint (`Right` for numeric/percent/p-value, `Left` for text).
    pub align: CellAlign,
    /// Footnote keys attached to this cell (empty when `show_footnotes == false`).
    pub footnote_refs: Vec<String>,
}

/// One body row of a flattened 2D pivot table slice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedBodyRow {
    /// Stub header cells on the left (`len == row_header_col_count`).
    pub row_headers: Vec<RenderedHeaderCell>,
    /// Data cells across active leaf columns.
    pub data_cells: Vec<RenderedDataCell>,
}

/// Fully resolved 2D grid ready for React rendering and all 6 Pure-Rust exporters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedPivotGrid {
    /// Table title.
    pub title: String,
    /// Optional caption.
    pub caption: Option<String>,
    /// Active visual style preset.
    pub style: TableStylePreset,
    /// Layer dimension selectors (empty for pure 2D tables).
    pub layer_selectors: Vec<LayerSelectorInfo>,
    /// Dimension names currently in each tray (for Pivoting Trays UI).
    pub layer_dim_names: Vec<String>,
    /// Row stub dimension titles (`len == row_header_col_count`).
    pub row_dim_titles: Vec<String>,
    /// Column dimension names.
    pub col_dim_names: Vec<String>,
    /// Multi-level column header rows.
    pub col_header_rows: Vec<Vec<RenderedHeaderCell>>,
    /// Number of row-stub columns on the left.
    pub row_header_col_count: usize,
    /// Number of visible data columns on the right.
    pub data_col_count: usize,
    /// Flattened body rows.
    pub body_rows: Vec<RenderedBodyRow>,
    /// Ordered footnotes `(key, text)`.
    pub footnotes: Vec<(String, String)>,
}

/// Formats a [`CellValue`] according to the active [`TableStylePreset`].
pub fn format_cell_for_style(value: &CellValue, style: TableStylePreset) -> String {
    match value {
        CellValue::Number { value: v, decimals } => {
            if !v.is_finite() {
                return ".".into();
            }
            let prec = usize::from(*decimals);
            let threshold = 0.5 * 10_f64.powi(-(i32::from(*decimals)));
            let clean = if v.abs() < threshold { 0.0 } else { *v };
            format!("{clean:.prec$}")
        }
        CellValue::Integer(i) => i.to_string(),
        CellValue::Percent { value: v, decimals } => {
            if !v.is_finite() {
                return ".".into();
            }
            let prec = usize::from(*decimals);
            let clean = if *v == 0.0 { 0.0 } else { *v };
            format!("{clean:.prec$}%")
        }
        CellValue::PValue(p) => format_p_value_for_style(*p, style),
        CellValue::Text(s) => s.clone(),
        CellValue::Missing => ".".into(),
        CellValue::Empty => String::new(),
    }
}

/// Formats a p-value per style (`ApaStyle` / `Academic` omits leading zero; `SpssClassic` keeps it).
pub fn format_p_value_for_style(p: f64, style: TableStylePreset) -> String {
    if !p.is_finite() {
        return ".".into();
    }
    let clamped = p.clamp(0.0, 1.0);
    if clamped < 0.001 {
        return match style {
            TableStylePreset::ApaStyle | TableStylePreset::Academic => "< .001".into(),
            TableStylePreset::SpssClassic | TableStylePreset::Compact => "< .001".into(),
        };
    }
    let formatted = format!("{clamped:.3}");
    match style {
        TableStylePreset::ApaStyle | TableStylePreset::Academic => {
            if let Some(rest) = formatted.strip_prefix("0.") {
                format!(".{rest}")
            } else {
                formatted
            }
        }
        TableStylePreset::SpssClassic | TableStylePreset::Compact => formatted,
    }
}

fn cell_alignment(value: &CellValue) -> CellAlign {
    match value {
        CellValue::Text(_) => CellAlign::Left,
        CellValue::Missing | CellValue::Empty => CellAlign::Center,
        CellValue::Number { .. }
        | CellValue::Integer(_)
        | CellValue::Percent { .. }
        | CellValue::PValue(_) => CellAlign::Right,
    }
}

/// Applies a [`PivotAction`] in place on `table`, guaranteeing exact coordinate preservation.
pub fn apply_pivot_action(table: &mut PivotTable, action: PivotAction) -> OutputResult<()> {
    match action {
        PivotAction::TransposeRowsAndColumns => {
            let l = table.layer_dimensions.len();
            let r = table.row_dimensions.len();
            let c = table.col_dimensions.len();
            let total = l + r + c;

            // Permutation: new_coords[i] = old_coords[perm[i]]
            let mut perm = Vec::with_capacity(total);
            for i in 0..l {
                perm.push(i);
            }
            for i in 0..c {
                perm.push(l + r + i);
            }
            for i in 0..r {
                perm.push(l + i);
            }

            std::mem::swap(&mut table.row_dimensions, &mut table.col_dimensions);
            permute_table_cells(table, &perm)?;
            Ok(())
        }

        PivotAction::MoveDimension {
            from_tray,
            from_index,
            to_tray,
            to_index,
        } => {
            let (mut layers, mut rows, mut cols) = tag_dimensions(table);
            let removed = {
                let src = tray_vec_mut(&mut layers, &mut rows, &mut cols, from_tray);
                if from_index >= src.len() {
                    return Err(OutputError::InvalidPivotOperation(format!(
                        "Source index {from_index} out of bounds for {from_tray:?} (len={})",
                        src.len()
                    )));
                }
                src.remove(from_index)
            };
            let dst = tray_vec_mut(&mut layers, &mut rows, &mut cols, to_tray);
            let insert_at = to_index.min(dst.len());
            dst.insert(insert_at, removed);

            rebuild_dimensions_and_permute(table, layers, rows, cols)?;
            Ok(())
        }

        PivotAction::SwapDimensions {
            tray_a,
            index_a,
            tray_b,
            index_b,
        } => {
            if tray_a == tray_b && index_a == index_b {
                return Ok(());
            }
            let (mut layers, mut rows, mut cols) = tag_dimensions(table);
            if tray_a == tray_b {
                let v = tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_a);
                if index_a >= v.len() || index_b >= v.len() {
                    return Err(OutputError::InvalidPivotOperation(format!(
                        "Swap indices ({index_a}, {index_b}) out of bounds for {tray_a:?}"
                    )));
                }
                v.swap(index_a, index_b);
            } else {
                let len_a = tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_a).len();
                let len_b = tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_b).len();
                if index_a >= len_a || index_b >= len_b {
                    return Err(OutputError::InvalidPivotOperation(
                        "Swap dimension index out of bounds".into(),
                    ));
                }
                let item_a =
                    tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_a)[index_a].clone();
                let item_b =
                    tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_b)[index_b].clone();
                tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_a)[index_a] = item_b;
                tray_vec_mut(&mut layers, &mut rows, &mut cols, tray_b)[index_b] = item_a;
            }
            rebuild_dimensions_and_permute(table, layers, rows, cols)?;
            Ok(())
        }

        PivotAction::SetCellValue { coords, value } => {
            let expected_dims = table.layer_dimensions.len()
                + table.row_dimensions.len()
                + table.col_dimensions.len();
            if coords.len() != expected_dims {
                return Err(OutputError::InvalidPivotOperation(format!(
                    "Expected {expected_dims} coordinates, got {}",
                    coords.len()
                )));
            }
            if let Some(cell) = table.get_cell_mut(&coords) {
                cell.value = value;
            } else {
                table.cells.push(PivotCell {
                    coords,
                    value,
                    footnote_refs: Vec::new(),
                });
            }
            Ok(())
        }

        PivotAction::SetColumnDecimals {
            col_leaf_index,
            decimals,
        } => {
            let clamped = decimals.min(10);
            let col_combos = cartesian_leaves(&table.col_dimensions);
            let Some((target_col_coords, _)) = col_combos.get(col_leaf_index) else {
                return Err(OutputError::InvalidPivotOperation(format!(
                    "Column leaf index {col_leaf_index} out of bounds (total={})",
                    col_combos.len()
                )));
            };
            let prefix_len = table.layer_dimensions.len() + table.row_dimensions.len();
            for cell in &mut table.cells {
                if cell.coords.len() >= prefix_len + target_col_coords.len()
                    && &cell.coords[prefix_len..] == target_col_coords.as_slice()
                {
                    apply_decimals_to_value(&mut cell.value, clamped);
                }
            }
            Ok(())
        }

        PivotAction::SetTableDecimals { decimals } => {
            let clamped = decimals.min(10);
            for cell in &mut table.cells {
                apply_decimals_to_value(&mut cell.value, clamped);
            }
            Ok(())
        }

        PivotAction::UpdateTitle { title, caption } => {
            if !title.trim().is_empty() {
                table.title = title.trim().to_string();
            }
            table.caption = caption.and_then(|c| {
                let t = c.trim().to_string();
                (!t.is_empty()).then_some(t)
            });
            Ok(())
        }

        PivotAction::SetStylePreset { preset } => {
            table.style = preset;
            Ok(())
        }

        PivotAction::UpsertFootnote { key, text } => {
            let clean_key = key.trim().to_string();
            if clean_key.is_empty() {
                return Err(OutputError::InvalidPivotOperation(
                    "Footnote key cannot be empty".into(),
                ));
            }
            table.footnotes.insert(clean_key, text);
            Ok(())
        }

        PivotAction::RemoveFootnote { key } => {
            table.footnotes.shift_remove(&key);
            for cell in &mut table.cells {
                cell.footnote_refs.retain(|k| k != &key);
            }
            Ok(())
        }

        PivotAction::ToggleHideEmptyRows { .. } => {
            // Render-time preference; acknowledged cleanly without mutating underlying cell data.
            Ok(())
        }
    }
}

fn apply_decimals_to_value(val: &mut CellValue, decimals: u8) {
    match val {
        CellValue::Number { decimals: d, .. } | CellValue::Percent { decimals: d, .. } => {
            *d = decimals;
        }
        _ => {}
    }
}

#[derive(Clone)]
struct TaggedDim {
    old_flat_idx: usize,
    dim: PivotDimension,
}

fn tag_dimensions(table: &PivotTable) -> (Vec<TaggedDim>, Vec<TaggedDim>, Vec<TaggedDim>) {
    let mut flat = 0usize;
    let mut layers = Vec::with_capacity(table.layer_dimensions.len());
    for d in &table.layer_dimensions {
        layers.push(TaggedDim {
            old_flat_idx: flat,
            dim: d.clone(),
        });
        flat += 1;
    }
    let mut rows = Vec::with_capacity(table.row_dimensions.len());
    for d in &table.row_dimensions {
        rows.push(TaggedDim {
            old_flat_idx: flat,
            dim: d.clone(),
        });
        flat += 1;
    }
    let mut cols = Vec::with_capacity(table.col_dimensions.len());
    for d in &table.col_dimensions {
        cols.push(TaggedDim {
            old_flat_idx: flat,
            dim: d.clone(),
        });
        flat += 1;
    }
    (layers, rows, cols)
}

fn tray_vec_mut<'a>(
    layers: &'a mut Vec<TaggedDim>,
    rows: &'a mut Vec<TaggedDim>,
    cols: &'a mut Vec<TaggedDim>,
    tray: DimensionTray,
) -> &'a mut Vec<TaggedDim> {
    match tray {
        DimensionTray::Layer => layers,
        DimensionTray::Row => rows,
        DimensionTray::Column => cols,
    }
}

fn rebuild_dimensions_and_permute(
    table: &mut PivotTable,
    layers: Vec<TaggedDim>,
    rows: Vec<TaggedDim>,
    cols: Vec<TaggedDim>,
) -> OutputResult<()> {
    let mut perm = Vec::with_capacity(layers.len() + rows.len() + cols.len());
    let mut new_layers = Vec::with_capacity(layers.len());
    for td in layers {
        perm.push(td.old_flat_idx);
        new_layers.push(td.dim);
    }
    let mut new_rows = Vec::with_capacity(rows.len());
    for td in rows {
        perm.push(td.old_flat_idx);
        new_rows.push(td.dim);
    }
    let mut new_cols = Vec::with_capacity(cols.len());
    for td in cols {
        perm.push(td.old_flat_idx);
        new_cols.push(td.dim);
    }
    table.layer_dimensions = new_layers;
    table.row_dimensions = new_rows;
    table.col_dimensions = new_cols;
    permute_table_cells(table, &perm)
}

fn permute_table_cells(table: &mut PivotTable, perm: &[usize]) -> OutputResult<()> {
    for cell in &mut table.cells {
        if cell.coords.len() != perm.len() {
            return Err(OutputError::InvalidPivotOperation(format!(
                "Cell coordinate length {} does not match dimension count {}",
                cell.coords.len(),
                perm.len()
            )));
        }
        let mut next = Vec::with_capacity(perm.len());
        for &old_idx in perm {
            let v = cell.coords.get(old_idx).copied().ok_or_else(|| {
                OutputError::InvalidPivotOperation("Permutation index out of bounds".into())
            })?;
            next.push(v);
        }
        cell.coords = next;
    }
    Ok(())
}

/// Cartesian product of leaf `(indices, labels)` across a slice of dimensions.
fn cartesian_leaves(dims: &[PivotDimension]) -> Vec<(Vec<usize>, Vec<String>)> {
    let mut acc: Vec<(Vec<usize>, Vec<String>)> = vec![(Vec::new(), Vec::new())];
    for dim in dims {
        let labels = dim.leaf_labels();
        if labels.is_empty() {
            continue;
        }
        let mut next = Vec::with_capacity(acc.len() * labels.len());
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

/// Flattens a multidimensional [`PivotTable`] for a given `active_layers` slice into a
/// [`RenderedPivotGrid`] with multi-level column/row headers and spans.
pub fn render_pivot_grid(
    table: &PivotTable,
    active_layers: &[usize],
    options: &PivotRenderOptions,
) -> OutputResult<RenderedPivotGrid> {
    render_pivot_grid_with_style(table, active_layers, options, table.style)
}

/// Same as [`render_pivot_grid`], allowing an export-time [`TableStylePreset`] override.
pub fn render_pivot_grid_with_style(
    table: &PivotTable,
    active_layers: &[usize],
    options: &PivotRenderOptions,
    style: TableStylePreset,
) -> OutputResult<RenderedPivotGrid> {
    let mut layer_selectors = Vec::with_capacity(table.layer_dimensions.len());
    let mut layer_prefix = Vec::with_capacity(table.layer_dimensions.len());

    for (i, dim) in table.layer_dimensions.iter().enumerate() {
        let opts = dim.leaf_labels();
        let active = active_layers
            .get(i)
            .copied()
            .unwrap_or(0)
            .min(opts.len().saturating_sub(1));
        layer_prefix.push(active);
        layer_selectors.push(LayerSelectorInfo {
            dimension_name: dim.name.clone(),
            options: opts,
            active_index: active,
        });
    }

    let cell_map: HashMap<&[usize], &PivotCell> = table
        .cells
        .iter()
        .map(|c| (c.coords.as_slice(), c))
        .collect();

    let row_combos = cartesian_leaves(&table.row_dimensions);
    let col_combos = cartesian_leaves(&table.col_dimensions);

    // Build full raw data matrix first so `hide_empty_cols` / `hide_empty_rows` work cleanly.
    let mut all_rows_data: Vec<Vec<RenderedDataCell>> = Vec::with_capacity(row_combos.len());
    for (r_idx, _) in &row_combos {
        let mut row_cells = Vec::with_capacity(col_combos.len());
        for (c_idx, _) in &col_combos {
            let mut coords = Vec::with_capacity(layer_prefix.len() + r_idx.len() + c_idx.len());
            coords.extend_from_slice(&layer_prefix);
            coords.extend_from_slice(r_idx);
            coords.extend_from_slice(c_idx);

            let (raw_value, footnote_refs) = match cell_map.get(coords.as_slice()) {
                Some(cell) => (
                    cell.value.clone(),
                    if options.show_footnotes {
                        cell.footnote_refs.clone()
                    } else {
                        Vec::new()
                    },
                ),
                None => (CellValue::Empty, Vec::new()),
            };
            let formatted_text = format_cell_for_style(&raw_value, style);
            let align = cell_alignment(&raw_value);
            row_cells.push(RenderedDataCell {
                coords,
                raw_value,
                formatted_text,
                align,
                footnote_refs,
            });
        }
        all_rows_data.push(row_cells);
    }

    // Determine visible columns.
    let visible_col_indices: Vec<usize> = (0..col_combos.len())
        .filter(|&c| {
            if !options.hide_empty_cols {
                return true;
            }
            all_rows_data
                .iter()
                .any(|row| !matches!(row[c].raw_value, CellValue::Empty | CellValue::Missing))
        })
        .collect();

    let effective_col_indices: Vec<usize> =
        if visible_col_indices.is_empty() && !col_combos.is_empty() {
            (0..col_combos.len()).collect()
        } else {
            visible_col_indices
        };

    // Determine visible rows.
    let visible_row_indices: Vec<usize> = (0..row_combos.len())
        .filter(|&r| {
            if !options.hide_empty_rows {
                return true;
            }
            effective_col_indices.iter().any(|&c| {
                !matches!(
                    all_rows_data[r][c].raw_value,
                    CellValue::Empty | CellValue::Missing
                )
            })
        })
        .collect();

    // Build multi-level column header rows with automatic horizontal `col_span` merging.
    let col_depth = table.col_dimensions.len();
    let col_header_rows: Vec<Vec<RenderedHeaderCell>> = if col_depth == 0 {
        vec![vec![RenderedHeaderCell {
            label: "Value".into(),
            col_span: 1,
            row_span: 1,
            is_vmerge_continuation: false,
        }]]
    } else {
        let mut header_rows = Vec::with_capacity(col_depth);
        for level in 0..col_depth {
            let mut row_hdrs: Vec<RenderedHeaderCell> = Vec::new();
            let mut pos = 0usize;
            while pos < effective_col_indices.len() {
                let c_idx = effective_col_indices[pos];
                let lbl = col_combos[c_idx].1.get(level).cloned().unwrap_or_default();
                let prefix = &col_combos[c_idx].1[..=level];
                let mut span = 1usize;
                while pos + span < effective_col_indices.len() {
                    let next_c = effective_col_indices[pos + span];
                    if &col_combos[next_c].1[..=level] == prefix {
                        span += 1;
                    } else {
                        break;
                    }
                }
                row_hdrs.push(RenderedHeaderCell {
                    label: lbl,
                    col_span: span,
                    row_span: 1,
                    is_vmerge_continuation: false,
                });
                pos += span;
            }
            header_rows.push(row_hdrs);
        }
        header_rows
    };

    // Build body rows with automatic vertical `row_span` grouping across nested row dimensions.
    let row_depth = table.row_dimensions.len();
    let row_header_col_count = row_depth.max(1);
    let row_dim_titles: Vec<String> = if row_depth == 0 {
        vec!["Case".into()]
    } else {
        table
            .row_dimensions
            .iter()
            .map(|d| d.name.clone())
            .collect()
    };

    let mut body_rows = Vec::with_capacity(visible_row_indices.len());
    for (vis_pos, &orig_r) in visible_row_indices.iter().enumerate() {
        let mut row_headers = Vec::with_capacity(row_header_col_count);
        if row_depth == 0 {
            row_headers.push(RenderedHeaderCell {
                label: "Total".into(),
                col_span: 1,
                row_span: 1,
                is_vmerge_continuation: false,
            });
        } else {
            for level in 0..row_depth {
                let lbl = row_combos[orig_r].1.get(level).cloned().unwrap_or_default();
                let prefix = &row_combos[orig_r].1[..=level];
                let same_as_prev = vis_pos > 0
                    && level + 1 < row_depth
                    && &row_combos[visible_row_indices[vis_pos - 1]].1[..=level] == prefix;

                if same_as_prev {
                    row_headers.push(RenderedHeaderCell {
                        label: lbl,
                        col_span: 1,
                        row_span: 1,
                        is_vmerge_continuation: true,
                    });
                } else {
                    let mut r_span = 1usize;
                    if level + 1 < row_depth {
                        while vis_pos + r_span < visible_row_indices.len() {
                            let next_r = visible_row_indices[vis_pos + r_span];
                            if &row_combos[next_r].1[..=level] == prefix {
                                r_span += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    row_headers.push(RenderedHeaderCell {
                        label: lbl,
                        col_span: 1,
                        row_span: r_span,
                        is_vmerge_continuation: false,
                    });
                }
            }
        }

        let data_cells: Vec<RenderedDataCell> = effective_col_indices
            .iter()
            .map(|&c| all_rows_data[orig_r][c].clone())
            .collect();

        body_rows.push(RenderedBodyRow {
            row_headers,
            data_cells,
        });
    }

    let footnotes = if options.show_footnotes {
        table
            .footnotes
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    } else {
        Vec::new()
    };

    Ok(RenderedPivotGrid {
        title: table.title.clone(),
        caption: table.caption.clone(),
        style,
        layer_selectors,
        layer_dim_names: table
            .layer_dimensions
            .iter()
            .map(|d| d.name.clone())
            .collect(),
        row_dim_titles,
        col_dim_names: table
            .col_dimensions
            .iter()
            .map(|d| d.name.clone())
            .collect(),
        col_header_rows,
        row_header_col_count,
        data_col_count: effective_col_indices.len(),
        body_rows,
        footnotes,
    })
}
