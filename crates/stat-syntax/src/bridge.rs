//! Isolated subprocess scripting bridge for `BEGIN PROGRAM PYTHON3.` and `BEGIN PROGRAM R.`.
//!
//! Uses 100% Pure Rust (`std::process::Command` + `tempfile::TempDir`) with zero C/libpython
//! compile-time dependencies so builds stay clean on Windows, macOS, and Linux.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use stat_core::prelude::{CellValue, Dataset, OutputItem, PivotTable};
use stat_io::{read_csv, write_csv, CsvReadOptions, CsvWriteOptions};

use crate::error::{SyntaxError, SyntaxResult};
use crate::lexer::ScriptRuntime;

/// User-configurable settings for external Python3 and R script execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptBridgeConfig {
    /// Master switch for external scripting blocks.
    pub enabled: bool,
    /// Optional explicit path to `python3` / `python.exe` (auto-detected if `None`).
    pub python_path: Option<String>,
    /// Optional explicit path to `Rscript` / `Rscript.exe` (auto-detected if `None`).
    pub rscript_path: Option<String>,
    /// Maximum wall-clock seconds a script block is allowed to run before being terminated.
    pub timeout_secs: u64,
}

impl Default for ScriptBridgeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            python_path: None,
            rscript_path: None,
            timeout_secs: 60,
        }
    }
}

/// Availability and version probe for a single external runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStatus {
    /// Whether an executable was found and responded to `--version`.
    pub available: bool,
    /// Resolved executable command or path.
    pub resolved_path: Option<String>,
    /// Reported version string (e.g. `"Python 3.12.4"`).
    pub version: Option<String>,
    /// Diagnostic detail when unavailable.
    pub detail: Option<String>,
}

/// Combined availability report for Python3 and R runtimes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStatusReport {
    /// Whether the bridge is enabled in configuration.
    pub enabled: bool,
    /// Python 3 probe status.
    pub python3: RuntimeStatus,
    /// R (`Rscript`) probe status.
    pub r: RuntimeStatus,
}

/// Output captured from executing a `BEGIN PROGRAM` block.
#[derive(Debug, Clone)]
pub struct BridgeExecutionOutput {
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// Optional replacement dataset written by the script via `statnova.set_active_data(...)`.
    pub updated_dataset: Option<Dataset>,
    /// Optional structured output items appended by the script.
    pub output_items: Vec<OutputItem>,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

/// Probes host availability and versions of Python 3 and Rscript.
pub fn detect_script_runtimes(cfg: &ScriptBridgeConfig) -> RuntimeStatusReport {
    let python_candidates: Vec<String> = match &cfg.python_path {
        Some(p) if !p.trim().is_empty() => vec![p.trim().to_string()],
        _ => {
            #[cfg(target_os = "macos")]
            {
                vec![
                    "python3".into(),
                    "/opt/homebrew/bin/python3".into(),
                    "/usr/local/bin/python3".into(),
                    "python".into(),
                ]
            }
            #[cfg(target_os = "windows")]
            {
                vec!["python".into(), "python3".into()]
            }
            #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
            {
                vec!["python3".into(), "python".into()]
            }
        }
    };
    let r_candidates: Vec<String> = match &cfg.rscript_path {
        Some(p) if !p.trim().is_empty() => vec![p.trim().to_string()],
        _ => {
            #[cfg(target_os = "macos")]
            {
                vec![
                    "Rscript".into(),
                    "/opt/homebrew/bin/Rscript".into(),
                    "/usr/local/bin/Rscript".into(),
                    "/Library/Frameworks/R.framework/Resources/bin/Rscript".into(),
                ]
            }
            #[cfg(not(target_os = "macos"))]
            {
                vec!["Rscript".into()]
            }
        }
    };

    RuntimeStatusReport {
        enabled: cfg.enabled,
        python3: probe_candidates(&python_candidates, &["--version"]),
        r: probe_candidates(&r_candidates, &["--version"]),
    }
}

fn probe_candidates(candidates: &[String], args: &[&str]) -> RuntimeStatus {
    let mut last_err = String::new();
    for cand in candidates {
        match Command::new(cand)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) if out.status.success() => {
                let raw_out = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let raw_err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let version = if !raw_out.is_empty() {
                    raw_out
                } else {
                    raw_err
                };
                // Guard against Windows Store `python3` alias stub that prints nothing or fails
                if version.is_empty() {
                    last_err = format!("'{cand}' returned empty version output");
                    continue;
                }
                return RuntimeStatus {
                    available: true,
                    resolved_path: Some(cand.clone()),
                    version: Some(version),
                    detail: None,
                };
            }
            Ok(out) => {
                last_err = format!(
                    "'{cand}' exited with {:?}: {}",
                    out.status.code(),
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Err(e) => {
                last_err = format!("'{cand}': {e}");
            }
        }
    }
    RuntimeStatus {
        available: false,
        resolved_path: None,
        version: None,
        detail: Some(if last_err.is_empty() {
            "Executable not found on PATH".into()
        } else {
            last_err
        }),
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum BridgeOutputItemDto {
    Text {
        title: String,
        body: String,
    },
    Table {
        title: String,
        headers: Vec<String>,
        rows: Vec<Vec<serde_json::Value>>,
    },
}

/// Executes an isolated Python3 or R script with automatic active-dataset exchange.
pub fn execute_external_script(
    runtime: ScriptRuntime,
    code: &str,
    active_dataset: Option<&Dataset>,
    cfg: &ScriptBridgeConfig,
    cancel: &AtomicBool,
) -> SyntaxResult<BridgeExecutionOutput> {
    let rt_name = runtime.display_name().to_string();
    if !cfg.enabled {
        return Err(SyntaxError::BridgeUnavailable {
            runtime: rt_name,
            detail: "External scripting bridge is disabled in settings.".into(),
        });
    }

    let status = detect_script_runtimes(cfg);
    let resolved_bin = match runtime {
        ScriptRuntime::Python3 => {
            if !status.python3.available {
                return Err(SyntaxError::BridgeUnavailable {
                    runtime: rt_name,
                    detail: status
                        .python3
                        .detail
                        .unwrap_or_else(|| "Python 3 executable not found".into()),
                });
            }
            status
                .python3
                .resolved_path
                .unwrap_or_else(|| "python3".into())
        }
        ScriptRuntime::R => {
            if !status.r.available {
                return Err(SyntaxError::BridgeUnavailable {
                    runtime: rt_name,
                    detail: status
                        .r
                        .detail
                        .unwrap_or_else(|| "Rscript executable not found".into()),
                });
            }
            status.r.resolved_path.unwrap_or_else(|| "Rscript".into())
        }
    };

    let workdir = tempfile::tempdir()?;
    let work_path = workdir.path();
    let input_csv = work_path.join("input_data.csv");
    let output_csv = work_path.join("output_data.csv");
    let output_items_json = work_path.join("output_items.json");

    // Stage active dataset as CSV + metadata JSON if non-empty.
    let dataset_name = active_dataset
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "DataSet1".into());
    if let Some(ds) = active_dataset {
        if ds.var_count() > 0 {
            let csv_opts = CsvWriteOptions::default();
            write_csv(ds, &input_csv, &csv_opts)?;
            let meta_json = serde_json::to_string_pretty(&ds.summary())?;
            fs::write(work_path.join("input_meta.json"), meta_json)?;
        }
    }

    // Write helper module & user script.
    let script_path = match runtime {
        ScriptRuntime::Python3 => {
            write_python_helper(work_path)?;
            let user_py = work_path.join("user_script.py");
            let preamble = format!(
                "import os, sys\nsys.path.insert(0, r'{}')\nimport statnova\n",
                work_path.display()
            );
            fs::write(&user_py, format!("{preamble}\n{code}\n"))?;
            user_py
        }
        ScriptRuntime::R => {
            write_r_helper(work_path)?;
            let user_r = work_path.join("user_script.R");
            let helper_path = work_path.join("statnova.R");
            let escaped = helper_path.to_string_lossy().replace('\\', "/");
            let preamble = format!("source(\"{escaped}\")\n");
            fs::write(&user_r, format!("{preamble}\n{code}\n"))?;
            user_r
        }
    };

    let started = Instant::now();
    let timeout = Duration::from_secs(cfg.timeout_secs.max(1));

    let mut cmd = Command::new(&resolved_bin);
    if matches!(runtime, ScriptRuntime::Python3) {
        cmd.arg("-u");
    }
    cmd.arg(&script_path)
        .current_dir(work_path)
        .env("STATNOVA_WORKDIR", work_path)
        .env("STATNOVA_INPUT_CSV", &input_csv)
        .env("STATNOVA_OUTPUT_CSV", &output_csv)
        .env("STATNOVA_OUTPUT_ITEMS", &output_items_json)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| SyntaxError::BridgeUnavailable {
        runtime: rt_name.clone(),
        detail: format!("Failed to spawn '{resolved_bin}': {e}"),
    })?;

    // Drain stdout and stderr concurrently to avoid OS pipe buffer deadlocks.
    let stdout_handle = child.stdout.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });

    let exit_status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SyntaxError::Cancelled);
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SyntaxError::BridgeTimeout {
                runtime: rt_name,
                timeout_secs: cfg.timeout_secs.max(1),
            });
        }
        match child.try_wait()? {
            Some(status) => break status,
            None => thread::sleep(Duration::from_millis(25)),
        }
    };

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let duration_ms = started.elapsed().as_millis() as u64;

    if !exit_status.success() {
        return Err(SyntaxError::BridgeExecutionFailed {
            runtime: rt_name,
            exit_code: exit_status.code(),
            stderr: if stderr.trim().is_empty() {
                stdout
            } else {
                stderr
            },
        });
    }

    // Read updated dataset if script called `set_active_data`.
    let updated_dataset = if output_csv.exists() {
        let opts = CsvReadOptions {
            dataset_name: Some(dataset_name),
            ..CsvReadOptions::default()
        };
        Some(read_csv(&output_csv, &opts)?)
    } else {
        None
    };

    // Read structured output items if script emitted them.
    let mut output_items: Vec<OutputItem> = Vec::new();
    if output_items_json.exists() {
        let raw = fs::read_to_string(&output_items_json)?;
        if let Ok(dtos) = serde_json::from_str::<Vec<BridgeOutputItemDto>>(&raw) {
            for dto in dtos {
                match dto {
                    BridgeOutputItemDto::Text { title, body } => {
                        output_items.push(OutputItem::TextBlock(format!("{title}\n{body}")));
                    }
                    BridgeOutputItemDto::Table {
                        title,
                        headers,
                        rows,
                    } => {
                        let row_labels: Vec<String> =
                            (1..=rows.len()).map(|i| i.to_string()).collect();
                        let matrix: Vec<Vec<CellValue>> = rows
                            .into_iter()
                            .map(|row_vals| {
                                let mut cells: Vec<CellValue> = row_vals
                                    .into_iter()
                                    .take(headers.len())
                                    .map(|v| match v {
                                        serde_json::Value::Null => CellValue::Empty,
                                        serde_json::Value::Number(n) => {
                                            if let Some(i) = n.as_i64() {
                                                CellValue::Integer(i)
                                            } else {
                                                CellValue::Number {
                                                    value: n.as_f64().unwrap_or(0.0),
                                                    decimals: 4,
                                                }
                                            }
                                        }
                                        serde_json::Value::Bool(b) => {
                                            CellValue::Text(if b { "true" } else { "false" }.into())
                                        }
                                        serde_json::Value::String(s) => CellValue::Text(s),
                                        other => CellValue::Text(other.to_string()),
                                    })
                                    .collect();
                                while cells.len() < headers.len() {
                                    cells.push(CellValue::Empty);
                                }
                                cells
                            })
                            .collect();
                        if let Ok(table) = PivotTable::new_simple_2d(
                            title, "Row", row_labels, "Column", headers, matrix,
                        ) {
                            output_items.push(OutputItem::PivotTable(table));
                        }
                    }
                }
            }
        }
    }

    Ok(BridgeExecutionOutput {
        stdout,
        stderr,
        updated_dataset,
        output_items,
        duration_ms,
    })
}

fn write_python_helper(work_path: &Path) -> std::io::Result<PathBuf> {
    let helper_path = work_path.join("statnova.py");
    let content = r#"# Auto-generated StatNova Python3 Bridge Helper
import csv
import json
import os

_WORKDIR = os.environ.get("STATNOVA_WORKDIR", os.getcwd())
_INPUT_CSV = os.environ.get("STATNOVA_INPUT_CSV", os.path.join(_WORKDIR, "input_data.csv"))
_OUTPUT_CSV = os.environ.get("STATNOVA_OUTPUT_CSV", os.path.join(_WORKDIR, "output_data.csv"))
_OUTPUT_ITEMS = os.environ.get("STATNOVA_OUTPUT_ITEMS", os.path.join(_WORKDIR, "output_items.json"))

def get_active_data(as_pandas=False):
    """Returns the active StatNova dataset as a list of dicts (or pandas DataFrame if requested)."""
    if not os.path.exists(_INPUT_CSV):
        return []
    if as_pandas:
        import pandas as pd
        return pd.read_csv(_INPUT_CSV)
    rows = []
    with open(_INPUT_CSV, mode="r", encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f)
        for row in reader:
            parsed = {}
            for k, v in row.items():
                if v == "" or v is None:
                    parsed[k] = None
                else:
                    try:
                        parsed[k] = float(v)
                    except ValueError:
                        parsed[k] = v
            rows.append(parsed)
    return rows

def set_active_data(data):
    """Writes a list of dicts or pandas DataFrame back as the active StatNova dataset."""
    if hasattr(data, "to_csv"):
        data.to_csv(_OUTPUT_CSV, index=False)
        return
    if not data:
        return
    fieldnames = list(data[0].keys())
    with open(_OUTPUT_CSV, mode="w", encoding="utf-8", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=fieldnames)
        writer.writeheader()
        for row in data:
            clean = {k: ("" if row.get(k) is None else row.get(k)) for k in fieldnames}
            writer.writerow(clean)

def _append_item(item):
    items = []
    if os.path.exists(_OUTPUT_ITEMS):
        with open(_OUTPUT_ITEMS, "r", encoding="utf-8") as f:
            items = json.load(f)
    items.append(item)
    with open(_OUTPUT_ITEMS, "w", encoding="utf-8") as f:
        json.dump(items, f, ensure_ascii=False)

def add_output_text(title, body):
    """Appends a text block to the StatNova Output Viewer."""
    _append_item({"kind": "text", "title": str(title), "body": str(body)})

def add_output_table(title, headers, rows):
    """Appends a structured table to the StatNova Output Viewer."""
    _append_item({
        "kind": "table",
        "title": str(title),
        "headers": [str(h) for h in headers],
        "rows": rows,
    })
"#;
    fs::write(&helper_path, content)?;
    Ok(helper_path)
}

fn write_r_helper(work_path: &Path) -> std::io::Result<PathBuf> {
    let helper_path = work_path.join("statnova.R");
    let content = r#"# Auto-generated StatNova R Bridge Helper
statnova_get_data <- function() {
  path <- Sys.getenv("STATNOVA_INPUT_CSV", unset = "input_data.csv")
  if (!file.exists(path)) {
    return(data.frame())
  }
  read.csv(path, stringsAsFactors = FALSE, check.names = FALSE)
}

statnova_set_data <- function(df) {
  path <- Sys.getenv("STATNOVA_OUTPUT_CSV", unset = "output_data.csv")
  write.csv(df, file = path, row.names = FALSE, na = "")
}
"#;
    fs::write(&helper_path, content)?;
    Ok(helper_path)
}
