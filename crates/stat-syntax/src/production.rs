//! Production Facility job specification (`.spj` JSON), `@symbol` runtime macro
//! substitution, and headless batch runner with JSON / Text / HTML output reports.

use std::fs;
use std::path::Path;
use std::time::Instant;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use stat_core::prelude::{OutputItem, ProcedureOutput};

use crate::error::SyntaxResult;
use crate::executor::execute_script;
use crate::session::{SyntaxLogEntry, SyntaxLogStatus, SyntaxSession};

/// Report output format for Production Facility batch jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BatchOutputFormat {
    /// Structured JSON report (`ProductionJobReport`).
    Json,
    /// Plain-text report with ASCII pivot tables.
    Text,
    /// Self-contained HTML report with styled summary tables.
    #[default]
    Html,
}

/// Serializable Production Facility job specification (`.spj` file).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductionJobSpec {
    /// Human-readable job title.
    pub name: String,
    /// Optional description.
    #[serde(default)]
    pub description: Option<String>,
    /// Ordered list of `.sps` syntax script paths to execute sequentially.
    #[serde(default)]
    pub script_paths: Vec<String>,
    /// Optional inline SPSS script executed after `script_paths` (handy for quick jobs/tests).
    #[serde(default)]
    pub inline_script: Option<String>,
    /// Runtime macro parameters substituted wherever `@key` appears in scripts.
    #[serde(default)]
    pub parameters: IndexMap<String, String>,
    /// Optional destination path where the batch report is written.
    #[serde(default)]
    pub output_path: Option<String>,
    /// Format of the written report (`json`, `text`, or `html`).
    #[serde(default)]
    pub output_format: BatchOutputFormat,
    /// If `true`, aborts remaining scripts upon the first error.
    #[serde(default = "default_true")]
    pub stop_on_error: bool,
    /// Optional working directory for resolving relative paths inside scripts.
    #[serde(default)]
    pub working_dir: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Structured summary produced by [`run_production_job`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductionJobReport {
    /// Job title.
    pub job_name: String,
    /// Number of scripts executed.
    pub scripts_run: usize,
    /// Total statements executed across all scripts.
    pub total_statements: usize,
    /// Number of statements that succeeded.
    pub succeeded: usize,
    /// Number of statements that failed.
    pub failed: usize,
    /// Total wall-clock duration in milliseconds.
    pub duration_ms: u64,
    /// Ordered execution log entries.
    pub logs: Vec<SyntaxLogEntry>,
    /// Collected `ProcedureOutput` objects.
    pub outputs: Vec<ProcedureOutput>,
    /// Path to the written output report, if configured.
    pub output_file_written: Option<String>,
    /// Fatal errors recorded during job execution.
    pub errors: Vec<String>,
}

/// Replaces `@param` runtime symbols in `source` using `params`.
///
/// Keys are replaced longest-first so `@data_path` never collides with `@data`.
pub fn substitute_parameters(source: &str, params: &IndexMap<String, String>) -> String {
    if params.is_empty() {
        return source.to_string();
    }
    let mut keys: Vec<&String> = params.keys().collect();
    keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
    let mut result = source.to_string();
    for key in keys {
        if let Some(val) = params.get(key) {
            let token = if key.starts_with('@') {
                key.clone()
            } else {
                format!("@{key}")
            };
            result = result.replace(&token, val);
        }
    }
    result
}

/// Loads a `.spj` JSON specification from disk.
pub fn load_production_job(path: impl AsRef<Path>) -> SyntaxResult<ProductionJobSpec> {
    let raw = fs::read_to_string(path)?;
    let spec: ProductionJobSpec = serde_json::from_str(&raw)?;
    Ok(spec)
}

/// Saves a `.spj` JSON specification to disk.
pub fn save_production_job(spec: &ProductionJobSpec, path: impl AsRef<Path>) -> SyntaxResult<()> {
    let json = serde_json::to_string_pretty(spec)?;
    fs::write(path, json)?;
    Ok(())
}

/// Executes a [`ProductionJobSpec`] against `session` and writes any configured report.
pub fn run_production_job(
    spec: &ProductionJobSpec,
    session: &mut SyntaxSession,
) -> SyntaxResult<ProductionJobReport> {
    let started = Instant::now();
    if let Some(wd) = &spec.working_dir {
        session.base_dir = Some(Path::new(wd).to_path_buf());
    }

    let mut scripts_run = 0usize;
    let mut total_statements = 0usize;
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut logs: Vec<SyntaxLogEntry> = Vec::new();
    let mut outputs: Vec<ProcedureOutput> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    // Collect `(label, source_text)` entries.
    let mut sources: Vec<(String, String)> = Vec::new();
    for sp in &spec.script_paths {
        let resolved = session.resolve_path(sp);
        let raw = fs::read_to_string(&resolved)?;
        let substituted = substitute_parameters(&raw, &spec.parameters);
        sources.push((resolved.display().to_string(), substituted));
    }
    if let Some(inline) = &spec.inline_script {
        if !inline.trim().is_empty() {
            let substituted = substitute_parameters(inline, &spec.parameters);
            sources.push(("<inline>".into(), substituted));
        }
    }

    for (label, code) in sources {
        scripts_run += 1;
        match execute_script(session, &code) {
            Ok(res) => {
                total_statements += res.statements_executed;
                succeeded += res.succeeded;
                failed += res.failed;
                logs.extend(res.logs);
                outputs.extend(res.outputs);
            }
            Err(err) => {
                failed += 1;
                let msg = format!("[{label}] {err}");
                logs.push(SyntaxLogEntry {
                    command_name: "SCRIPT".into(),
                    line: 1,
                    status: SyntaxLogStatus::Error,
                    message: msg.clone(),
                    duration_ms: 0,
                    stdout: None,
                    stderr: None,
                });
                errors.push(msg);
                if spec.stop_on_error {
                    break;
                }
            }
        }
    }

    let mut report = ProductionJobReport {
        job_name: spec.name.clone(),
        scripts_run,
        total_statements,
        succeeded,
        failed,
        duration_ms: started.elapsed().as_millis() as u64,
        logs,
        outputs,
        output_file_written: None,
        errors,
    };

    if let Some(out_raw) = &spec.output_path {
        let out_path = session.resolve_path(out_raw);
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let rendered = render_report(&report, spec.output_format)?;
        fs::write(&out_path, rendered)?;
        report.output_file_written = Some(out_path.display().to_string());
    }

    Ok(report)
}

/// Renders a [`ProductionJobReport`] as JSON, plain text, or self-contained HTML.
pub fn render_report(
    report: &ProductionJobReport,
    format: BatchOutputFormat,
) -> SyntaxResult<String> {
    match format {
        BatchOutputFormat::Json => Ok(serde_json::to_string_pretty(report)?),
        BatchOutputFormat::Text => Ok(render_text_report(report)),
        BatchOutputFormat::Html => Ok(render_html_report(report)),
    }
}

fn render_text_report(report: &ProductionJobReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "=== StatNova Production Job: {} ===\n",
        report.job_name
    ));
    out.push_str(&format!(
        "Scripts: {} | Statements: {} | Succeeded: {} | Failed: {} | Duration: {}ms\n\n",
        report.scripts_run,
        report.total_statements,
        report.succeeded,
        report.failed,
        report.duration_ms
    ));
    for proc_out in &report.outputs {
        out.push_str(&format!("--- {} ---\n", proc_out.title));
        for item in &proc_out.items {
            match item {
                OutputItem::Title(text) => out.push_str(&format!("{text}\n")),
                OutputItem::TextBlock(content) => {
                    out.push_str(content);
                    if !content.ends_with('\n') {
                        out.push('\n');
                    }
                }
                OutputItem::PivotTable(tbl) => {
                    out.push_str(&tbl.to_plain_text());
                    out.push('\n');
                }
                OutputItem::Warning(message) => {
                    out.push_str(&format!("WARNING: {message}\n"));
                }
                OutputItem::Notes(entries) => {
                    for (k, v) in entries {
                        out.push_str(&format!("  {k}: {v}\n"));
                    }
                }
                OutputItem::Chart(ch) => {
                    out.push_str(&format!("[Chart: {}]\n", ch.title));
                }
            }
        }
        out.push('\n');
    }
    out.push_str("--- Execution Log ---\n");
    for entry in &report.logs {
        out.push_str(&format!(
            "[L{:>3}] {:<18} {:?} ({}ms): {}\n",
            entry.line, entry.command_name, entry.status, entry.duration_ms, entry.message
        ));
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_html_report(report: &ProductionJobReport) -> String {
    let mut html = String::new();
    html.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str(&format!(
        "<title>StatNova Report — {}</title>",
        escape_html(&report.job_name)
    ));
    html.push_str(
        "<style>body{font-family:Segoe UI,system-ui,sans-serif;margin:24px;color:#0f172a;background:#f8fafc;font-size:13px}\
        h1{color:#0f4c81;margin:0 0 8px}h2{color:#1e293b;border-bottom:1px solid #cbd5e1;padding-bottom:4px}\
        .meta{color:#475569;margin-bottom:16px}table{border-collapse:collapse;background:#fff;margin:10px 0;width:100%;max-width:960px}\
        th,td{border:1px solid #cbd5e1;padding:5px 8px;text-align:left}th{background:#f1f5f9}\
        pre{background:#0f172a;color:#e2e8f0;padding:10px;border-radius:4px;overflow:auto}\
        .ok{color:#15803d;font-weight:600}.err{color:#b91c1c;font-weight:600}.warn{color:#b45309;font-weight:600}</style></head><body>",
    );
    html.push_str(&format!(
        "<h1>StatNova Production Report: {}</h1>",
        escape_html(&report.job_name)
    ));
    html.push_str(&format!(
        "<div class=\"meta\">Scripts: {} &middot; Statements: {} &middot; Succeeded: <span class=\"ok\">{}</span> &middot; Failed: <span class=\"err\">{}</span> &middot; Duration: {}ms</div>",
        report.scripts_run, report.total_statements, report.succeeded, report.failed, report.duration_ms
    ));

    for proc_out in &report.outputs {
        html.push_str(&format!("<h2>{}</h2>", escape_html(&proc_out.title)));
        for item in &proc_out.items {
            match item {
                OutputItem::Title(text) => {
                    html.push_str(&format!("<h3>{}</h3>", escape_html(text)));
                }
                OutputItem::TextBlock(content) => {
                    html.push_str(&format!("<pre>{}</pre>", escape_html(content)));
                }
                OutputItem::PivotTable(tbl) => {
                    html.push_str(&format!(
                        "<h4>{}</h4><pre>{}</pre>",
                        escape_html(&tbl.title),
                        escape_html(&tbl.to_plain_text())
                    ));
                }
                OutputItem::Warning(message) => {
                    html.push_str(&format!(
                        "<p class=\"warn\">Warning: {}</p>",
                        escape_html(message)
                    ));
                }
                OutputItem::Notes(entries) => {
                    html.push_str("<table><tbody>");
                    for (k, v) in entries {
                        html.push_str(&format!(
                            "<tr><th>{}</th><td>{}</td></tr>",
                            escape_html(k),
                            escape_html(v)
                        ));
                    }
                    html.push_str("</tbody></table>");
                }
                OutputItem::Chart(ch) => {
                    html.push_str(&format!(
                        "<p><em>[Chart: {}]</em></p>",
                        escape_html(&ch.title)
                    ));
                }
            }
        }
    }

    html.push_str("<h2>Execution Log</h2><table><thead><tr><th>Line</th><th>Command</th><th>Status</th><th>Time (ms)</th><th>Message</th></tr></thead><tbody>");
    for entry in &report.logs {
        let cls = match entry.status {
            SyntaxLogStatus::Success => "ok",
            SyntaxLogStatus::Error => "err",
            SyntaxLogStatus::Warning => "warn",
            SyntaxLogStatus::Info => "",
        };
        html.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td class=\"{cls}\">{:?}</td><td>{}</td><td>{}</td></tr>",
            entry.line,
            escape_html(&entry.command_name),
            entry.status,
            entry.duration_ms,
            escape_html(&entry.message)
        ));
    }
    html.push_str("</tbody></table></body></html>");
    html
}
