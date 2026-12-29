//! AST interpreter executing parsed SPSS commands against `stat-core`, `stat-io`,
//! `stat-transform`, `ProcedureRegistry`, and the Python3/R subprocess bridge.

use std::sync::atomic::Ordering;
use std::time::Instant;

use indexmap::IndexMap;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use stat_core::prelude::{
    Dataset, DatasetParts, ExecutionContext, MultipleResponseSet, MultipleResponseType, OutputItem,
    ProcedureOutput, SplitFileConfig, ValueKey, ValueLabels, VariableMetadata, VariableType,
};
use stat_io::{
    read_dataset, write_dataset, CsvReadOptions, CsvWriteOptions, ExcelReadOptions,
    ExcelWriteOptions, FileFormat, ReadOptions, SavWriteOptions, WriteOptions,
};
use stat_output::OmsRule;
use stat_transform::{
    aggregate_dataset, apply_select_cases, apply_split_file, apply_weight_cases, automatic_recode,
    compute_variable, count_values_within_cases, merge_add_cases, merge_add_variables, rank_cases,
    recode_into_different, recode_into_same, replace_missing_values, restructure_long_to_wide,
    restructure_wide_to_long, shift_values, sort_cases, sort_variables, transpose_dataset,
    AddCasesConfig, AddVariablesConfig, AggregateConfig, AggregateOutputMode, AutoRecodeConfig,
    AutoRecodeMapping, AutoRecodeOrder, ComputeConfig, CountValuesConfig, LongToWideConfig,
    MergeJoinMode, RankCasesConfig, RankDirection, RecodeDiffMapping, RecodeDifferentConfig,
    RecodeSameConfig, ReplaceMissingConfig, SelectCasesConfig, SelectionMethod, ShiftValuesConfig,
    TransposeConfig, UnselectedBehavior, WideToLongConfig,
};

use crate::ast::{
    AggregateOutfileTarget, CommandNode, DataListVar, DatasetCloseTarget, FileOrDatasetRef,
    MrSetCommandKind, SampleSpec, Script, Statement,
};
use crate::bridge::execute_external_script;
use crate::error::{SyntaxError, SyntaxResult};
use crate::parser::parse_script;
use crate::session::{ExecutionResult, SyntaxLogEntry, SyntaxLogStatus, SyntaxSession};

/// Parses and executes an SPSS syntax script string against `session`.
pub fn execute_script(session: &mut SyntaxSession, source: &str) -> SyntaxResult<ExecutionResult> {
    let script = parse_script(source).map_err(SyntaxError::MultipleDiagnostics)?;
    execute_ast(session, &script)
}

/// Executes a parsed [`Script`] AST against `session`.
pub fn execute_ast(session: &mut SyntaxSession, script: &Script) -> SyntaxResult<ExecutionResult> {
    let total_start = Instant::now();
    let mut logs: Vec<SyntaxLogEntry> = Vec::new();
    let mut outputs: Vec<ProcedureOutput> = Vec::new();
    let mut modified_datasets: Vec<String> = Vec::new();
    let mut statements_executed = 0usize;
    let mut succeeded = 0usize;
    let failed = 0usize;

    for stmt in &script.statements {
        if session.cancel_flag.load(Ordering::Relaxed) {
            return Err(SyntaxError::Cancelled);
        }
        if matches!(stmt.node, CommandNode::Comment { .. }) {
            continue;
        }
        statements_executed += 1;
        let cmd_start = Instant::now();

        let prev_out_len = outputs.len();
        match execute_statement(session, stmt, &mut outputs, &mut modified_datasets) {
            Ok((status, message, stdout, stderr)) => {
                // Route newly produced outputs through active OMS rules.
                if outputs.len() > prev_out_len && !session.oms_manager.rules().is_empty() {
                    let mut retained = Vec::new();
                    for out in outputs.drain(prev_out_len..) {
                        let outcome = session.oms_manager.capture(&out);
                        if !outcome.suppress_from_viewer {
                            retained.push(out);
                        }
                    }
                    outputs.extend(retained);
                }
                succeeded += 1;
                logs.push(SyntaxLogEntry {
                    command_name: stmt.command_name.clone(),
                    line: stmt.span.start_line,
                    status,
                    message,
                    duration_ms: cmd_start.elapsed().as_millis() as u64,
                    stdout,
                    stderr,
                });
            }
            Err(err) => {
                return Err(err);
            }
        }
    }

    // Restore any dangling TEMPORARY snapshot if script ended without a procedure.
    restore_temporary_if_pending(session);

    Ok(ExecutionResult {
        statements_executed,
        succeeded,
        failed,
        total_duration_ms: total_start.elapsed().as_millis() as u64,
        logs,
        outputs,
        modified_datasets,
    })
}

fn record_modified(modified: &mut Vec<String>, name: &str) {
    if !modified.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        modified.push(name.to_string());
    }
}

fn restore_temporary_if_pending(session: &mut SyntaxSession) {
    if let Some((id, snapshot)) = session.temporary_snapshot.take() {
        session.datasets.insert(id, snapshot);
    }
}

fn execute_statement(
    session: &mut SyntaxSession,
    stmt: &Statement,
    outputs: &mut Vec<ProcedureOutput>,
    modified: &mut Vec<String>,
) -> SyntaxResult<(SyntaxLogStatus, String, Option<String>, Option<String>)> {
    match &stmt.node {
        CommandNode::Comment { .. } => Ok((SyntaxLogStatus::Info, "Comment".into(), None, None)),

        CommandNode::DataListFree {
            variables,
            raw_data,
        } => {
            if let Some(raw) = raw_data {
                let ds_name = session
                    .active_dataset()
                    .filter(|d| d.var_count() == 0 && d.row_count() == 0)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| session.next_dataset_name());
                let ds = build_dataset_from_inline_data(&ds_name, variables, raw)?;
                let rows = ds.row_count();
                let cols = ds.var_count();
                session.upsert_dataset(ds, true);
                record_modified(modified, &ds_name);
                Ok((
                    SyntaxLogStatus::Success,
                    format!("Loaded inline DATA LIST '{ds_name}' ({rows} cases, {cols} variables)"),
                    None,
                    None,
                ))
            } else {
                session.pending_data_list = Some(variables.clone());
                Ok((
                    SyntaxLogStatus::Info,
                    format!(
                        "Defined DATA LIST schema ({} variables); awaiting BEGIN DATA",
                        variables.len()
                    ),
                    None,
                    None,
                ))
            }
        }

        CommandNode::BeginData { raw_data } => {
            let vars =
                session
                    .pending_data_list
                    .take()
                    .ok_or_else(|| SyntaxError::RuntimeError {
                        command: "BEGIN DATA".into(),
                        span: stmt.span,
                        message: "BEGIN DATA encountered without preceding DATA LIST".into(),
                    })?;
            let ds_name = session
                .active_dataset()
                .filter(|d| d.var_count() == 0 && d.row_count() == 0)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| session.next_dataset_name());
            let ds = build_dataset_from_inline_data(&ds_name, &vars, raw_data)?;
            let rows = ds.row_count();
            let cols = ds.var_count();
            session.upsert_dataset(ds, true);
            record_modified(modified, &ds_name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Loaded BEGIN DATA into '{ds_name}' ({rows} cases, {cols} variables)"),
                None,
                None,
            ))
        }

        CommandNode::DatasetName { name, .. } => {
            let ds = session.active_dataset_mut()?;
            ds.name = name.clone();
            record_modified(modified, name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Named active dataset '{name}'"),
                None,
                None,
            ))
        }

        CommandNode::DatasetActivate { name } => {
            session.activate_by_name(name)?;
            Ok((
                SyntaxLogStatus::Success,
                format!("Activated dataset '{name}'"),
                None,
                None,
            ))
        }

        CommandNode::DatasetDeclare { name } => {
            if session.find_dataset_id_by_name(name).is_none() {
                let ds = Dataset::new(name.clone());
                session.upsert_dataset(ds, false);
            }
            Ok((
                SyntaxLogStatus::Success,
                format!("Declared dataset '{name}'"),
                None,
                None,
            ))
        }

        CommandNode::DatasetCopy { name } => {
            let mut cloned = session
                .active_dataset()
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset to copy".into()))?
                .clone();
            cloned.id = uuid::Uuid::new_v4();
            cloned.name = name.clone();
            cloned.file_path = None;
            session.upsert_dataset(cloned, false);
            record_modified(modified, name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Copied active dataset to '{name}'"),
                None,
                None,
            ))
        }

        CommandNode::DatasetClose { target } => match target {
            DatasetCloseTarget::All => {
                session.datasets.clear();
                let fresh = Dataset::new("DataSet1");
                let id = fresh.id;
                session.datasets.insert(id, fresh);
                session.active_dataset_id = Some(id);
                Ok((
                    SyntaxLogStatus::Success,
                    "Closed all datasets and opened fresh DataSet1".into(),
                    None,
                    None,
                ))
            }
            DatasetCloseTarget::Named { name } => {
                let id = session
                    .find_dataset_id_by_name(name)
                    .ok_or_else(|| SyntaxError::DatasetNotFound(name.clone()))?;
                session.datasets.shift_remove(&id);
                if session.active_dataset_id == Some(id) {
                    session.active_dataset_id = session.datasets.keys().next().copied();
                }
                Ok((
                    SyntaxLogStatus::Success,
                    format!("Closed dataset '{name}'"),
                    None,
                    None,
                ))
            }
        },

        CommandNode::Execute => {
            restore_temporary_if_pending(session);
            Ok((
                SyntaxLogStatus::Info,
                "EXECUTE completed (pending transformations committed)".into(),
                None,
                None,
            ))
        }

        CommandNode::Title { text } => {
            let mut out = ProcedureOutput::new("syntax.title", text.clone());
            out.push_item(OutputItem::Title(text.clone()));
            outputs.push(out);
            Ok((SyntaxLogStatus::Info, format!("TITLE: {text}"), None, None))
        }

        CommandNode::Subtitle { text } => {
            let mut out = ProcedureOutput::new("syntax.subtitle", text.clone());
            out.push_item(OutputItem::Title(text.clone()));
            outputs.push(out);
            Ok((
                SyntaxLogStatus::Info,
                format!("SUBTITLE: {text}"),
                None,
                None,
            ))
        }

        CommandNode::SetSeed { seed } => {
            session.random_seed = Some(*seed);
            Ok((
                SyntaxLogStatus::Success,
                format!("Random seed set to {seed}"),
                None,
                None,
            ))
        }

        CommandNode::Temporary => {
            if let Some(ds) = session.active_dataset().cloned() {
                session.temporary_snapshot = Some((ds.id, ds));
            }
            Ok((
                SyntaxLogStatus::Info,
                "TEMPORARY active until next procedure or EXECUTE".into(),
                None,
                None,
            ))
        }

        CommandNode::GetFile { path } => {
            let resolved = session.resolve_path(path);
            let ds_name = session
                .active_dataset()
                .filter(|d| d.var_count() == 0 && d.row_count() == 0)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| session.next_dataset_name());
            let opts = ReadOptions {
                dataset_name: Some(ds_name.clone()),
                ..ReadOptions::default()
            };
            let ds = read_dataset(&resolved, opts)?;
            let rows = ds.row_count();
            let cols = ds.var_count();
            let actual_name = ds.name.clone();
            session.upsert_dataset(ds, true);
            record_modified(modified, &actual_name);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "Loaded '{}' into '{actual_name}' ({rows} cases, {cols} variables)",
                    resolved.display()
                ),
                None,
                None,
            ))
        }

        CommandNode::GetData {
            file_type,
            path,
            sheet,
            cell_range,
            read_names,
            delimiter,
            first_case,
        } => {
            let resolved = session.resolve_path(path);
            let ds_name = session
                .active_dataset()
                .filter(|d| d.var_count() == 0 && d.row_count() == 0)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| session.next_dataset_name());
            let mut opts = ReadOptions {
                dataset_name: Some(ds_name.clone()),
                ..ReadOptions::default()
            };
            match file_type.as_str() {
                "XLSX" | "XLS" | "ODS" => {
                    opts.excel = ExcelReadOptions {
                        sheet: sheet.clone(),
                        cell_range: cell_range.clone(),
                        read_variable_names: *read_names,
                        dataset_name: Some(ds_name.clone()),
                    };
                }
                _ => {
                    opts.csv = CsvReadOptions {
                        delimiter: *delimiter,
                        has_header: *read_names,
                        skip_rows: first_case.saturating_sub(1),
                        dataset_name: Some(ds_name.clone()),
                        ..CsvReadOptions::default()
                    };
                }
            }
            let ds = read_dataset(&resolved, opts)?;
            let rows = ds.row_count();
            let cols = ds.var_count();
            let actual_name = ds.name.clone();
            session.upsert_dataset(ds, true);
            record_modified(modified, &actual_name);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "Imported {file_type} '{}' ({rows} cases, {cols} variables)",
                    resolved.display()
                ),
                None,
                None,
            ))
        }

        CommandNode::SaveOutfile { path, compression } => {
            let resolved = session.resolve_path(path);
            let ds = session
                .active_dataset()
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset to save".into()))?;
            let mut opts = WriteOptions::default();
            if let Some(comp) = compression {
                opts.sav = SavWriteOptions {
                    compression: *comp,
                    apply_filter: false,
                };
            }
            write_dataset(ds, &resolved, opts)?;
            Ok((
                SyntaxLogStatus::Success,
                format!("Saved dataset '{}' to '{}'", ds.name, resolved.display()),
                None,
                None,
            ))
        }

        CommandNode::SaveTranslate {
            path,
            file_type,
            field_names,
            write_value_labels,
            ..
        } => {
            let resolved = session.resolve_path(path);
            let ds = session.active_dataset().ok_or_else(|| {
                SyntaxError::DatasetNotFound("No active dataset to export".into())
            })?;
            let fmt = match file_type.as_str() {
                "XLSX" | "XLS" => Some(FileFormat::Xlsx),
                "CSV" | "TXT" | "DELIMITED" => Some(FileFormat::Csv),
                "TAB" | "TSV" => Some(FileFormat::Tsv),
                "STATA" | "DTA" => Some(FileFormat::Dta),
                "PARQUET" => Some(FileFormat::Parquet),
                "JSON" => Some(FileFormat::Json),
                _ => None,
            };
            let opts = WriteOptions {
                format: fmt,
                csv: CsvWriteOptions {
                    include_header: *field_names,
                    write_value_labels: *write_value_labels,
                    ..CsvWriteOptions::default()
                },
                excel: ExcelWriteOptions {
                    write_value_labels: *write_value_labels,
                    ..ExcelWriteOptions::default()
                },
                ..WriteOptions::default()
            };
            write_dataset(ds, &resolved, opts)?;
            Ok((
                SyntaxLogStatus::Success,
                format!("Exported {} to '{}'", file_type, resolved.display()),
                None,
                None,
            ))
        }

        CommandNode::VariableLabels { entries } => {
            let ds = session.active_dataset_mut()?;
            for (var, label) in entries {
                let lbl = label.clone();
                ds.update_metadata(var, move |m| {
                    m.label = if lbl.is_empty() { None } else { Some(lbl) };
                    Ok(())
                })?;
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Updated variable labels for {} variable(s)", entries.len()),
                None,
                None,
            ))
        }

        CommandNode::ValueLabels { add, groups } => {
            let ds = session.active_dataset_mut()?;
            let mut count = 0usize;
            for grp in groups {
                for var in &grp.variables {
                    let pairs = grp.labels.clone();
                    let is_add = *add;
                    ds.update_metadata(var, move |m| {
                        if !is_add {
                            m.value_labels = ValueLabels::new();
                        }
                        for (k, lbl) in pairs {
                            m.value_labels.insert(k, lbl);
                        }
                        Ok(())
                    })?;
                    count += 1;
                }
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "{} value labels on {count} variable(s)",
                    if *add { "Added" } else { "Set" }
                ),
                None,
                None,
            ))
        }

        CommandNode::MissingValues { entries } => {
            let ds = session.active_dataset_mut()?;
            for (var, mv) in entries {
                let mv_clone = mv.clone();
                ds.update_metadata(var, move |m| {
                    m.missing_values = mv_clone;
                    Ok(())
                })?;
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Updated missing values for {} variable(s)", entries.len()),
                None,
                None,
            ))
        }

        CommandNode::VariableLevel { entries } => {
            let ds = session.active_dataset_mut()?;
            let mut count = 0usize;
            for (vars, lvl) in entries {
                for var in vars {
                    let l = *lvl;
                    ds.update_metadata(var, move |m| {
                        m.measure = l;
                        Ok(())
                    })?;
                    count += 1;
                }
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Updated measurement level on {count} variable(s)"),
                None,
                None,
            ))
        }

        CommandNode::VariableAlignment { entries } => {
            let ds = session.active_dataset_mut()?;
            let mut count = 0usize;
            for (vars, align) in entries {
                for var in vars {
                    let a = *align;
                    ds.update_metadata(var, move |m| {
                        m.align = a;
                        Ok(())
                    })?;
                    count += 1;
                }
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Updated alignment on {count} variable(s)"),
                None,
                None,
            ))
        }

        CommandNode::VariableWidth { entries } => {
            let ds = session.active_dataset_mut()?;
            let mut count = 0usize;
            for (vars, w) in entries {
                for var in vars {
                    let width = *w;
                    ds.update_metadata(var, move |m| {
                        m.columns = width;
                        Ok(())
                    })?;
                    count += 1;
                }
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Updated display column width on {count} variable(s)"),
                None,
                None,
            ))
        }

        CommandNode::Formats { entries } => {
            let ds = session.active_dataset_mut()?;
            let mut count = 0usize;
            for (vars, fmt) in entries {
                for var in vars {
                    ds.change_variable_type(var, fmt.var_type.clone(), fmt.width, fmt.decimals)?;
                    count += 1;
                }
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Updated format specification on {count} variable(s)"),
                None,
                None,
            ))
        }

        CommandNode::RenameVariables { pairs } => {
            let ds = session.active_dataset_mut()?;
            for (old, new) in pairs {
                ds.rename_variable(old, new)?;
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Renamed {} variable(s)", pairs.len()),
                None,
                None,
            ))
        }

        CommandNode::DeleteVariables { variables } => {
            let ds = session.active_dataset_mut()?;
            for var in variables {
                ds.remove_variable(var)?;
            }
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Deleted {} variable(s)", variables.len()),
                None,
                None,
            ))
        }

        CommandNode::MrSets {
            kind,
            name,
            label,
            variables,
            counted_value,
            category_min,
            category_max,
        } => {
            let set_type = match kind {
                MrSetCommandKind::Dichotomy => MultipleResponseType::Dichotomy {
                    counted_value: counted_value.clone().unwrap_or_else(|| ValueKey::num(1.0)),
                },
                MrSetCommandKind::Category => MultipleResponseType::Category {
                    min: *category_min,
                    max: *category_max,
                },
            };
            let mr = MultipleResponseSet {
                name: name.clone(),
                label: label.clone(),
                set_type,
                variables: variables.clone(),
            };
            mr.validate()?;
            let ds = session.active_dataset_mut()?;
            ds.add_multiple_response_set(mr)?;
            let ds_name = ds.name.clone();
            record_modified(modified, &ds_name);
            Ok((
                SyntaxLogStatus::Success,
                format!("Defined Multiple Response Set '{name}'"),
                None,
                None,
            ))
        }

        CommandNode::Compute {
            target,
            expression,
            if_condition,
        } => {
            let seed = session.random_seed;
            let ds = session.active_dataset_mut()?;
            let report = compute_variable(
                ds,
                &ComputeConfig {
                    target_variable: target.clone(),
                    target_label: None,
                    target_type: None,
                    expression: expression.clone(),
                    if_condition: if_condition.clone(),
                    random_seed: seed,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::Recode {
            source_vars,
            rules,
            into_vars,
        } => {
            let ds = session.active_dataset_mut()?;
            let report = if let Some(targets) = into_vars {
                let mappings: Vec<RecodeDiffMapping> = source_vars
                    .iter()
                    .zip(targets.iter())
                    .map(|(s, t)| RecodeDiffMapping {
                        source_variable: s.clone(),
                        target_variable: t.clone(),
                        target_label: None,
                    })
                    .collect();
                let output_is_string = rules.iter().any(|r| {
                    matches!(
                        r.new,
                        stat_transform::NewValueSpec::Value {
                            value: ValueKey::String(_)
                        }
                    )
                });
                let output_type = if output_is_string {
                    Some(VariableType::String { max_bytes: 64 })
                } else {
                    None
                };
                recode_into_different(
                    ds,
                    &RecodeDifferentConfig {
                        mappings,
                        rules: rules.clone(),
                        output_type,
                        if_condition: None,
                    },
                )?
            } else {
                recode_into_same(
                    ds,
                    &RecodeSameConfig {
                        variables: source_vars.clone(),
                        rules: rules.clone(),
                        if_condition: None,
                    },
                )?
            };
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::AutoRecode {
            source_vars,
            into_vars,
            descending,
            blank_missing,
            group,
        } => {
            let ds = session.active_dataset_mut()?;
            let mappings = source_vars
                .iter()
                .zip(into_vars.iter())
                .map(|(s, t)| AutoRecodeMapping {
                    source_variable: s.clone(),
                    target_variable: t.clone(),
                })
                .collect();
            let report = automatic_recode(
                ds,
                &AutoRecodeConfig {
                    mappings,
                    order: if *descending {
                        AutoRecodeOrder::Descending
                    } else {
                        AutoRecodeOrder::Ascending
                    },
                    treat_blank_string_as_missing: *blank_missing,
                    same_scheme_for_all_vars: *group,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::Count {
            target,
            source_vars,
            criteria,
        } => {
            let ds = session.active_dataset_mut()?;
            let report = count_values_within_cases(
                ds,
                &CountValuesConfig {
                    target_variable: target.clone(),
                    target_label: None,
                    source_variables: source_vars.clone(),
                    criteria: criteria.clone(),
                    if_condition: None,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::ShiftValues {
            source_var,
            target_var,
            direction,
        } => {
            let ds = session.active_dataset_mut()?;
            let report = shift_values(
                ds,
                &ShiftValuesConfig {
                    source_variable: source_var.clone(),
                    target_variable: target_var.clone(),
                    direction: *direction,
                    target_label: None,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::Rmv { entries } => {
            let ds = session.active_dataset_mut()?;
            let report = replace_missing_values(
                ds,
                &ReplaceMissingConfig {
                    entries: entries.clone(),
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::Rank {
            variables,
            descending,
            by_vars,
            score_types,
            ties,
        } => {
            let ds = session.active_dataset_mut()?;
            let report = rank_cases(
                ds,
                &RankCasesConfig {
                    variables: variables.clone(),
                    by_variables: by_vars.clone(),
                    direction: if *descending {
                        RankDirection::LargestToSmallest
                    } else {
                        RankDirection::SmallestToLargest
                    },
                    ties: *ties,
                    score_types: score_types.clone(),
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::SortCases { keys } => {
            let ds = session.active_dataset_mut()?;
            let report = sort_cases(ds, keys)?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::SortVariables { by, descending } => {
            let ds = session.active_dataset_mut()?;
            let report = sort_variables(ds, *by, *descending)?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::SplitFile { config } => {
            let ds = session.active_dataset_mut()?;
            let report = apply_split_file(ds, config.clone(), false)?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::Weight { variable } => {
            let ds = session.active_dataset_mut()?;
            let report = apply_weight_cases(ds, variable.clone())?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, report.summary, None, None))
        }

        CommandNode::UseAll => {
            let ds = session.active_dataset_mut()?;
            let res = apply_select_cases(
                ds,
                &SelectCasesConfig {
                    method: SelectionMethod::AllCases,
                    output: UnselectedBehavior::FilterOut,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, res.report.summary, None, None))
        }

        CommandNode::Filter { variable } => {
            let ds = session.active_dataset_mut()?;
            let method = match variable {
                Some(v) => SelectionMethod::UseFilterVariable {
                    variable: v.clone(),
                },
                None => SelectionMethod::AllCases,
            };
            let res = apply_select_cases(
                ds,
                &SelectCasesConfig {
                    method,
                    output: UnselectedBehavior::FilterOut,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, res.report.summary, None, None))
        }

        CommandNode::SelectIf { condition } => {
            let ds = session.active_dataset_mut()?;
            let res = apply_select_cases(
                ds,
                &SelectCasesConfig {
                    method: SelectionMethod::IfCondition {
                        expression: condition.clone(),
                    },
                    output: UnselectedBehavior::DeleteUnselected,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, res.report.summary, None, None))
        }

        CommandNode::Sample { spec } => {
            let seed = session.random_seed;
            let ds = session.active_dataset_mut()?;
            let method = match spec {
                SampleSpec::Proportion { proportion } => SelectionMethod::RandomPercent {
                    percent: proportion * 100.0,
                    seed,
                },
                SampleSpec::Exact { count, from } => SelectionMethod::RandomExact {
                    count: *count,
                    from_first: *from,
                    seed,
                },
            };
            let res = apply_select_cases(
                ds,
                &SelectCasesConfig {
                    method,
                    output: UnselectedBehavior::DeleteUnselected,
                },
            )?;
            let name = ds.name.clone();
            record_modified(modified, &name);
            Ok((SyntaxLogStatus::Success, res.report.summary, None, None))
        }

        CommandNode::Aggregate {
            outfile,
            break_vars,
            specs,
        } => {
            let output_mode = match outfile {
                AggregateOutfileTarget::AddVariables => AggregateOutputMode::AddToActiveDataset,
                AggregateOutfileTarget::NewDataset { name } => {
                    AggregateOutputMode::CreateNewDataset { name: name.clone() }
                }
            };
            let ds = session.active_dataset_mut()?;
            let active_name = ds.name.clone();
            let agg_out = aggregate_dataset(
                ds,
                &AggregateConfig {
                    break_variables: break_vars.clone(),
                    aggregations: specs.clone(),
                    output_mode,
                },
            )?;
            if let Some(mut new_ds) = agg_out.new_dataset {
                if new_ds.name == "*" {
                    new_ds.name = active_name.clone();
                    session.upsert_dataset(new_ds, true);
                    record_modified(modified, &active_name);
                } else {
                    let new_name = new_ds.name.clone();
                    session.upsert_dataset(new_ds, false);
                    record_modified(modified, &new_name);
                }
            } else {
                record_modified(modified, &active_name);
            }
            Ok((SyntaxLogStatus::Success, agg_out.report.summary, None, None))
        }

        CommandNode::AddFiles {
            sources,
            include_unpaired,
        } => {
            let mut merged = resolve_dataset_ref(session, &sources[0])?;
            let target_name = session
                .active_dataset()
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "DataSet1".into());
            for src in &sources[1..] {
                let secondary = resolve_dataset_ref(session, src)?;
                merged = merge_add_cases(
                    &merged,
                    &secondary,
                    &AddCasesConfig {
                        include_unpaired: *include_unpaired,
                        source_indicator_var: None,
                        new_dataset_name: Some(target_name.clone()),
                    },
                )?;
            }
            let rows = merged.row_count();
            session.upsert_dataset(merged, true);
            record_modified(modified, &target_name);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "ADD FILES merged {} sources ({rows} total cases)",
                    sources.len()
                ),
                None,
                None,
            ))
        }

        CommandNode::MatchFiles {
            primary,
            secondary,
            secondary_is_table,
            primary_is_table,
            by_vars,
        } => {
            let pri = resolve_dataset_ref(session, primary)?;
            let sec = resolve_dataset_ref(session, secondary)?;
            let mode = if by_vars.is_empty() {
                MergeJoinMode::NonKeyed
            } else if *secondary_is_table {
                MergeJoinMode::ManyToOneSecondaryTable
            } else if *primary_is_table {
                MergeJoinMode::OneToManyPrimaryTable
            } else {
                MergeJoinMode::OneToOne
            };
            let target_name = session
                .active_dataset()
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "DataSet1".into());
            let merged = merge_add_variables(
                &pri,
                &sec,
                &AddVariablesConfig {
                    mode,
                    key_variables: by_vars.clone(),
                    keep_primary_on_conflict: true,
                    conflict_suffix: Some("_2".into()),
                    new_dataset_name: Some(target_name.clone()),
                },
            )?;
            let rows = merged.row_count();
            let cols = merged.var_count();
            session.upsert_dataset(merged, true);
            record_modified(modified, &target_name);
            Ok((
                SyntaxLogStatus::Success,
                format!("MATCH FILES merged datasets ({rows} cases, {cols} variables)"),
                None,
                None,
            ))
        }

        CommandNode::VarsToCases {
            groups,
            index_var,
            id_var,
            fixed_vars,
            drop_empty,
        } => {
            let active = session
                .active_dataset()
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset".into()))?;
            let target_name = active.name.clone();
            // If KEEP was omitted, automatically preserve all columns not in any MAKE group.
            let used_in_groups: std::collections::HashSet<&str> = groups
                .iter()
                .flat_map(|g| g.source_variables.iter().map(String::as_str))
                .collect();
            let effective_fixed: Vec<String> = if fixed_vars.is_empty() {
                active
                    .variable_names()
                    .into_iter()
                    .filter(|v| !used_in_groups.contains(*v))
                    .map(str::to_string)
                    .collect()
            } else {
                fixed_vars.clone()
            };
            let reshaped = restructure_wide_to_long(
                active,
                &WideToLongConfig {
                    id_variable: id_var.clone(),
                    fixed_variables: effective_fixed,
                    groups: groups.clone(),
                    index_variable: index_var.clone(),
                    use_source_var_names_as_index: false,
                    drop_empty_rows: *drop_empty,
                    new_dataset_name: Some(target_name.clone()),
                },
            )?;
            let rows = reshaped.row_count();
            let cols = reshaped.var_count();
            session.upsert_dataset(reshaped, true);
            record_modified(modified, &target_name);
            Ok((
                SyntaxLogStatus::Success,
                format!("VARSTOCASES reshaped to {rows} cases x {cols} variables"),
                None,
                None,
            ))
        }

        CommandNode::CasesToVars {
            id_vars,
            index_var,
            value_vars,
        } => {
            let active = session
                .active_dataset()
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset".into()))?;
            let target_name = active.name.clone();
            let reshaped = restructure_long_to_wide(
                active,
                &LongToWideConfig {
                    id_variables: id_vars.clone(),
                    index_variable: index_var.clone(),
                    value_variables: value_vars.clone(),
                    new_dataset_name: Some(target_name.clone()),
                },
            )?;
            let rows = reshaped.row_count();
            let cols = reshaped.var_count();
            session.upsert_dataset(reshaped, true);
            record_modified(modified, &target_name);
            Ok((
                SyntaxLogStatus::Success,
                format!("CASESTOVARS reshaped to {rows} cases x {cols} variables"),
                None,
                None,
            ))
        }

        CommandNode::Flip {
            variables,
            new_names_var,
        } => {
            let active = session
                .active_dataset()
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset".into()))?;
            let target_name = active.name.clone();
            let transposed = transpose_dataset(
                active,
                &TransposeConfig {
                    variables: variables.clone(),
                    name_variable: new_names_var.clone(),
                    new_dataset_name: Some(target_name.clone()),
                },
            )?;
            let rows = transposed.row_count();
            let cols = transposed.var_count();
            session.upsert_dataset(transposed, true);
            record_modified(modified, &target_name);
            Ok((
                SyntaxLogStatus::Success,
                format!("FLIP transposed dataset to {rows} cases x {cols} variables"),
                None,
                None,
            ))
        }

        CommandNode::Procedure {
            raw_command,
            procedure_id,
            params,
        } => {
            if session.registry.get(procedure_id).is_none() {
                restore_temporary_if_pending(session);
                return Err(SyntaxError::ProcedureNotRegistered {
                    command: raw_command.clone(),
                    procedure_id: procedure_id.clone(),
                });
            }
            let seed = session.random_seed;
            let cancel_flag = session.cancel_flag.clone();
            let active_id = session
                .active_dataset_id
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset".into()))?;
            let ds = session
                .datasets
                .get_mut(&active_id)
                .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset".into()))?;
            let ctx = ExecutionContext {
                random_seed: seed,
                cancel_flag,
                ..ExecutionContext::default()
            };
            let proc_output = session.registry.run(procedure_id, ds, params, &ctx)?;
            let title = proc_output.title.clone();
            let item_count = proc_output.items.len();
            outputs.push(proc_output);
            restore_temporary_if_pending(session);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "Procedure {raw_command} completed: '{title}' ({item_count} output item(s))"
                ),
                None,
                None,
            ))
        }

        CommandNode::Program { runtime, code } => {
            let active = session.active_dataset();
            let res = execute_external_script(
                *runtime,
                code,
                active,
                &session.bridge_config,
                &session.cancel_flag,
            )?;
            let mut proc_out = ProcedureOutput::new(
                format!("syntax.program.{}", runtime.display_name().to_lowercase()),
                format!("{} Program Output", runtime.display_name()),
            );
            if !res.stdout.trim().is_empty() {
                proc_out.push_item(OutputItem::TextBlock(res.stdout.clone()));
            }
            for item in res.output_items {
                proc_out.push_item(item);
            }
            if !proc_out.items.is_empty() {
                outputs.push(proc_out);
            }
            if let Some(updated_ds) = res.updated_dataset {
                let ds_name = updated_ds.name.clone();
                session.upsert_dataset(updated_ds, true);
                record_modified(modified, &ds_name);
            }
            let stdout_opt = (!res.stdout.trim().is_empty()).then_some(res.stdout);
            let stderr_opt = (!res.stderr.trim().is_empty()).then_some(res.stderr);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "{} program completed in {}ms",
                    runtime.display_name(),
                    res.duration_ms
                ),
                stdout_opt,
                stderr_opt,
            ))
        }

        CommandNode::Oms {
            select,
            commands,
            format,
            outfile,
            viewer,
        } => {
            let resolved = session.resolve_path(outfile);
            let mut rule = OmsRule::new(
                format!("OMS -> {}", resolved.display()),
                *format,
                resolved.clone(),
            );
            rule.command_filter = commands.clone();
            rule.subtype_filter = select.clone();
            rule.exclude_from_viewer = !*viewer;
            session.oms_manager.upsert_rule(rule);
            Ok((
                SyntaxLogStatus::Success,
                format!(
                    "OMS rule registered ({:?} -> '{}', viewer={})",
                    format,
                    resolved.display(),
                    if *viewer { "YES" } else { "NO" }
                ),
                None,
                None,
            ))
        }

        CommandNode::OmsEnd => {
            let reports =
                session
                    .oms_manager
                    .flush_all()
                    .map_err(|e| SyntaxError::RuntimeError {
                        command: "OMSEND".into(),
                        span: stmt.span,
                        message: e.to_string(),
                    })?;
            session.oms_manager.clear();
            Ok((
                SyntaxLogStatus::Success,
                format!("OMSEND flushed {} OMS destination(s)", reports.len()),
                None,
                None,
            ))
        }
    }
}

fn resolve_dataset_ref(
    session: &SyntaxSession,
    reference: &FileOrDatasetRef,
) -> SyntaxResult<Dataset> {
    match reference {
        FileOrDatasetRef::Active => session
            .active_dataset()
            .cloned()
            .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset ('*')".into())),
        FileOrDatasetRef::NameOrPath { value } => {
            if let Some(id) = session.find_dataset_id_by_name(value) {
                if let Some(ds) = session.datasets.get(&id) {
                    return Ok(ds.clone());
                }
            }
            let path = session.resolve_path(value);
            if path.exists() {
                let ds = read_dataset(&path, ReadOptions::default())?;
                return Ok(ds);
            }
            Err(SyntaxError::DatasetNotFound(value.clone()))
        }
    }
}

// ---------------------------------------------------------------------------
// Inline `DATA LIST FREE` + `BEGIN DATA` Parser
// ---------------------------------------------------------------------------

fn build_dataset_from_inline_data(
    dataset_name: &str,
    vars: &[DataListVar],
    raw_data: &str,
) -> SyntaxResult<Dataset> {
    let tokens = tokenize_free_data(raw_data);
    let ncols = vars.len();
    if ncols == 0 {
        return Err(SyntaxError::Core(stat_core::error::StatError::EmptyDataset));
    }

    let nrows = if tokens.is_empty() {
        0
    } else {
        tokens.len().div_ceil(ncols)
    };

    let mut columns = Vec::with_capacity(ncols);
    let mut variables: IndexMap<String, VariableMetadata> = IndexMap::new();

    for (c_idx, vdecl) in vars.iter().enumerate() {
        if vdecl.var_type.is_string() {
            let max_bytes = match vdecl.var_type {
                VariableType::String { max_bytes } => max_bytes,
                _ => 32,
            };
            let mut vals: Vec<Option<String>> = Vec::with_capacity(nrows);
            for r in 0..nrows {
                let tok = tokens.get(r * ncols + c_idx);
                let cell = match tok {
                    None => None,
                    Some(FreeToken::Missing) => None,
                    Some(FreeToken::Text(s)) => Some(s.clone()),
                };
                vals.push(cell);
            }
            columns.push(Column::from(Series::new(
                PlSmallStr::from(vdecl.name.as_str()),
                vals,
            )));
            variables.insert(
                vdecl.name.clone(),
                VariableMetadata::new_string(&vdecl.name, max_bytes)?,
            );
        } else {
            let mut vals: Vec<Option<f64>> = Vec::with_capacity(nrows);
            for r in 0..nrows {
                let tok = tokens.get(r * ncols + c_idx);
                let cell = match tok {
                    None | Some(FreeToken::Missing) => None,
                    Some(FreeToken::Text(s)) => {
                        s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
                    }
                };
                vals.push(cell);
            }
            columns.push(Column::from(Series::new(
                PlSmallStr::from(vdecl.name.as_str()),
                vals,
            )));
            let mut meta = VariableMetadata::new_numeric(&vdecl.name)?;
            meta.var_type = vdecl.var_type.clone();
            variables.insert(vdecl.name.clone(), meta);
        }
    }

    let df = DataFrame::new(nrows, columns).map_err(stat_core::error::StatError::from)?;
    let ds = Dataset::from_parts(DatasetParts {
        name: dataset_name.to_string(),
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })?;
    Ok(ds)
}

enum FreeToken {
    Text(String),
    Missing,
}

fn tokenize_free_data(raw: &str) -> Vec<FreeToken> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;

    while pos < len {
        // Skip whitespace and commas
        while pos < len && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b',') {
            pos += 1;
        }
        if pos >= len {
            break;
        }
        if bytes[pos] == b'\'' || bytes[pos] == b'"' {
            let q = bytes[pos];
            pos += 1;
            let mut s = String::new();
            while pos < len {
                if bytes[pos] == q {
                    if pos + 1 < len && bytes[pos + 1] == q {
                        s.push(q as char);
                        pos += 2;
                        continue;
                    }
                    pos += 1;
                    break;
                }
                if let Some(ch) = raw.get(pos..).and_then(|r| r.chars().next()) {
                    s.push(ch);
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            out.push(FreeToken::Text(s));
        } else {
            let start = pos;
            while pos < len && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b',' {
                pos += 1;
            }
            let word = raw.get(start..pos).unwrap_or("");
            if word == "." || word.eq_ignore_ascii_case("SYSMIS") {
                out.push(FreeToken::Missing);
            } else {
                out.push(FreeToken::Text(word.to_string()));
            }
        }
    }
    out
}
