//! # statnova CLI (Production Facility)
//!
//! Headless command-line interface for batch SPSS syntax execution (`.sps`),
//! Production Facility jobs (`.spj`), syntax validation, dataset conversion,
//! and file inspection.

#![deny(clippy::all)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use indexmap::IndexMap;
use stat_io::{
    inspect_file, read_dataset, write_dataset, CsvReadOptions, CsvWriteOptions, ExcelReadOptions,
    ExcelWriteOptions, ReadOptions, SavCompression, SavWriteOptions, WriteOptions,
};
use stat_syntax::{
    load_production_job, render_report, run_production_job, validate_script, BatchOutputFormat,
    DiagnosticSeverity, ProductionJobSpec, ScriptBridgeConfig, SyntaxSession,
};

#[derive(Parser, Debug)]
#[command(
    name = "statnova",
    version,
    about = "StatNova Production Facility — Headless SPSS Syntax & Data CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ReportFormatArg {
    Json,
    Text,
    Html,
}

impl From<ReportFormatArg> for BatchOutputFormat {
    fn from(v: ReportFormatArg) -> Self {
        match v {
            ReportFormatArg::Json => BatchOutputFormat::Json,
            ReportFormatArg::Text => BatchOutputFormat::Text,
            ReportFormatArg::Html => BatchOutputFormat::Html,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SavCompArg {
    None,
    Bytecode,
    Zlib,
}

impl From<SavCompArg> for SavCompression {
    fn from(v: SavCompArg) -> Self {
        match v {
            SavCompArg::None => SavCompression::None,
            SavCompArg::Bytecode => SavCompression::Bytecode,
            SavCompArg::Zlib => SavCompression::Zlib,
        }
    }
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Execute an SPSS syntax script (.sps) in headless batch mode.
    Run {
        /// Path to the .sps script file.
        script: PathBuf,
        /// Optional initial dataset to load before running the script.
        #[arg(short, long)]
        input: Option<PathBuf>,
        /// Optional path to write the execution report.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Format of the output report (json, text, html).
        #[arg(short, long, value_enum, default_value_t = ReportFormatArg::Text)]
        format: ReportFormatArg,
        /// Runtime macro parameter substitution as KEY=VALUE (replaces @KEY).
        #[arg(short = 'p', long = "param", value_name = "KEY=VALUE")]
        params: Vec<String>,
        /// Optional deterministic PRNG seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Disable external Python3 / R subprocess blocks.
        #[arg(long)]
        disable_bridge: bool,
    },

    /// Run a Production Facility job specification (.spj JSON).
    Job {
        /// Path to the .spj job file.
        job_file: PathBuf,
        /// Additional or overriding KEY=VALUE runtime parameters.
        #[arg(short = 'p', long = "param", value_name = "KEY=VALUE")]
        params: Vec<String>,
        /// Optional override for the output report path.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Optional override for the output report format.
        #[arg(short, long, value_enum)]
        format: Option<ReportFormatArg>,
        /// Disable external Python3 / R subprocess blocks.
        #[arg(long)]
        disable_bridge: bool,
    },

    /// Validate an SPSS syntax script (.sps) without executing it.
    Check {
        /// Path to the .sps script file.
        script: PathBuf,
        /// Emit diagnostics as structured JSON.
        #[arg(long)]
        json: bool,
    },

    /// Convert a dataset between any supported StatNova formats (.sav, .zsav, .snv, .xlsx, .csv, .parquet, .dta, .json).
    Convert {
        /// Input dataset file path.
        input: PathBuf,
        /// Output dataset file path (format inferred from extension).
        output: PathBuf,
        /// Worksheet name when reading Excel/ODS files.
        #[arg(long)]
        sheet: Option<String>,
        /// Single-character delimiter override for CSV/TSV input.
        #[arg(long)]
        delimiter: Option<char>,
        /// Export value labels instead of raw codes (CSV/Excel).
        #[arg(long)]
        labels: bool,
        /// Compression mode when writing .sav files.
        #[arg(long, value_enum)]
        compression: Option<SavCompArg>,
    },

    /// Inspect a data file's format, size, sheets, and optional variable summary.
    Inspect {
        /// Path to the file to inspect.
        file: PathBuf,
        /// Load the dataset to include exact case count, variable count, and variable list.
        #[arg(long)]
        full: bool,
        /// Emit inspection result as JSON.
        #[arg(long)]
        json: bool,
    },
}

fn parse_kv_params(raw: &[String]) -> Result<IndexMap<String, String>, String> {
    let mut map = IndexMap::new();
    for item in raw {
        let Some((k, v)) = item.split_once('=') else {
            return Err(format!("invalid --param '{item}': expected KEY=VALUE"));
        };
        let key = k.trim();
        if key.is_empty() {
            return Err(format!("invalid --param '{item}': key cannot be empty"));
        }
        map.insert(key.to_string(), v.to_string());
    }
    Ok(map)
}

fn run_cli() -> Result<i32, String> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Run {
            script,
            input,
            output,
            format,
            params,
            seed,
            disable_bridge,
        } => {
            if !script.exists() {
                return Err(format!("script file not found: '{}'", script.display()));
            }
            let param_map = parse_kv_params(&params)?;
            let mut session = SyntaxSession::new();
            stat_base::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-base procedures: {e}"))?;
            stat_glm::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-glm procedures: {e}"))?;
            stat_ml::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-ml procedures: {e}"))?;
            stat_addons::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-addons procedures: {e}"))?;
            session.random_seed = seed;
            if disable_bridge {
                session.bridge_config = ScriptBridgeConfig {
                    enabled: false,
                    ..ScriptBridgeConfig::default()
                };
            }
            let abs_script = fs::canonicalize(&script).unwrap_or_else(|_| script.clone());
            if let Some(parent) = abs_script.parent() {
                if !parent.as_os_str().is_empty() {
                    session.base_dir = Some(parent.to_path_buf());
                }
            }
            if let Some(in_path) = input {
                let ds = read_dataset(&in_path, ReadOptions::default())
                    .map_err(|e| format!("failed to load input dataset: {e}"))?;
                session.upsert_dataset(ds, true);
            }

            let abs_output = output.as_ref().map(|p| {
                if p.is_absolute() {
                    p.to_string_lossy().into_owned()
                } else {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(p).to_string_lossy().into_owned())
                        .unwrap_or_else(|_| p.to_string_lossy().into_owned())
                }
            });

            let spec = ProductionJobSpec {
                name: abs_script
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "CLI Run".into()),
                description: None,
                script_paths: vec![abs_script.to_string_lossy().into_owned()],
                inline_script: None,
                parameters: param_map,
                output_path: abs_output,
                output_format: format.into(),
                stop_on_error: true,
                working_dir: None,
            };

            let report = run_production_job(&spec, &mut session)
                .map_err(|e| format!("execution failed: {e}"))?;

            if output.is_none() {
                let rendered = render_report(&report, format.into())
                    .map_err(|e| format!("failed to render report: {e}"))?;
                println!("{rendered}");
            } else if let Some(written) = &report.output_file_written {
                println!(
                    "Completed: {} succeeded, {} failed ({}ms). Report written to {written}",
                    report.succeeded, report.failed, report.duration_ms
                );
            }

            Ok(if report.failed == 0 { 0 } else { 1 })
        }

        Commands::Job {
            job_file,
            params,
            output,
            format,
            disable_bridge,
        } => {
            let mut spec = load_production_job(&job_file)
                .map_err(|e| format!("failed to load job '{}': {e}", job_file.display()))?;
            let overrides = parse_kv_params(&params)?;
            for (k, v) in overrides {
                spec.parameters.insert(k, v);
            }
            if let Some(out) = output {
                spec.output_path = Some(out.to_string_lossy().into_owned());
            }
            if let Some(fmt) = format {
                spec.output_format = fmt.into();
            }

            let mut session = SyntaxSession::new();
            stat_base::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-base procedures: {e}"))?;
            stat_glm::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-glm procedures: {e}"))?;
            stat_ml::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-ml procedures: {e}"))?;
            stat_addons::register_all(&mut session.registry)
                .map_err(|e| format!("failed to register stat-addons procedures: {e}"))?;
            if disable_bridge {
                session.bridge_config = ScriptBridgeConfig {
                    enabled: false,
                    ..ScriptBridgeConfig::default()
                };
            }
            if spec.working_dir.is_none() {
                if let Some(parent) = job_file.parent() {
                    if !parent.as_os_str().is_empty() {
                        session.base_dir = Some(parent.to_path_buf());
                    }
                }
            }

            let report = run_production_job(&spec, &mut session)
                .map_err(|e| format!("production job failed: {e}"))?;

            if spec.output_path.is_none() {
                let rendered = render_report(&report, spec.output_format)
                    .map_err(|e| format!("failed to render report: {e}"))?;
                println!("{rendered}");
            } else if let Some(written) = &report.output_file_written {
                println!(
                    "Production job '{}' finished: {} succeeded, {} failed ({}ms). Report: {written}",
                    report.job_name, report.succeeded, report.failed, report.duration_ms
                );
            }

            Ok(if report.failed == 0 { 0 } else { 1 })
        }

        Commands::Check { script, json } => {
            let source = fs::read_to_string(&script)
                .map_err(|e| format!("failed to read '{}': {e}", script.display()))?;
            let diagnostics = validate_script(&source);
            let error_count = diagnostics
                .iter()
                .filter(|d| d.severity == DiagnosticSeverity::Error)
                .count();

            if json {
                let text = serde_json::to_string_pretty(&diagnostics)
                    .map_err(|e| format!("JSON serialization error: {e}"))?;
                println!("{text}");
            } else if diagnostics.is_empty() {
                println!("OK: '{}' has no syntax errors.", script.display());
            } else {
                for d in &diagnostics {
                    let kind = match d.severity {
                        DiagnosticSeverity::Error => "ERROR",
                        DiagnosticSeverity::Warning => "WARN",
                    };
                    println!(
                        "{kind} [{}:{}] ({}) {}",
                        d.span.start_line, d.span.start_col, d.code, d.message
                    );
                    if let Some(hint) = &d.hint {
                        println!("  hint: {hint}");
                    }
                }
            }
            Ok(if error_count == 0 { 0 } else { 1 })
        }

        Commands::Convert {
            input,
            output,
            sheet,
            delimiter,
            labels,
            compression,
        } => {
            let read_opts = ReadOptions {
                csv: CsvReadOptions {
                    delimiter: delimiter.map(|c| c as u8),
                    ..CsvReadOptions::default()
                },
                excel: ExcelReadOptions {
                    sheet,
                    ..ExcelReadOptions::default()
                },
                ..ReadOptions::default()
            };
            let ds = read_dataset(&input, read_opts)
                .map_err(|e| format!("failed to read '{}': {e}", input.display()))?;

            let mut write_opts = WriteOptions {
                csv: CsvWriteOptions {
                    write_value_labels: labels,
                    ..CsvWriteOptions::default()
                },
                excel: ExcelWriteOptions {
                    write_value_labels: labels,
                    ..ExcelWriteOptions::default()
                },
                ..WriteOptions::default()
            };
            if let Some(comp) = compression {
                write_opts.sav = SavWriteOptions {
                    compression: comp.into(),
                    apply_filter: false,
                };
            }

            write_dataset(&ds, &output, write_opts)
                .map_err(|e| format!("failed to write '{}': {e}", output.display()))?;
            println!(
                "Converted '{}' -> '{}' ({} cases, {} variables)",
                input.display(),
                output.display(),
                ds.row_count(),
                ds.var_count()
            );
            Ok(0)
        }

        Commands::Inspect { file, full, json } => inspect_command(&file, full, json),
    }
}

fn inspect_command(file: &Path, full: bool, json: bool) -> Result<i32, String> {
    let inspection =
        inspect_file(file).map_err(|e| format!("failed to inspect '{}': {e}", file.display()))?;
    let (summary, var_names) = if full {
        let ds = read_dataset(file, ReadOptions::default())
            .map_err(|e| format!("failed to read '{}': {e}", file.display()))?;
        let names: Vec<String> = ds
            .variable_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        (Some(ds.summary()), Some(names))
    } else {
        (None, None)
    };

    if json {
        let payload = serde_json::json!({
            "path": file.display().to_string(),
            "inspection": inspection,
            "summary": summary,
            "variables": var_names,
        });
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("JSON serialization error: {e}"))?;
        println!("{text}");
    } else {
        println!("File:   {}", file.display());
        println!("Format: {:?}", inspection.format);
        println!("Size:   {} bytes", inspection.size_bytes);
        if let Some(sheets) = &inspection.sheets {
            println!("Sheets: {}", sheets.len());
            for sh in sheets {
                println!(
                    "  - {} ({} rows x {} cols)",
                    sh.name, sh.row_count, sh.col_count
                );
            }
        }
        if let Some(sum) = &summary {
            println!("Cases:  {}", sum.row_count);
            println!("Vars:   {}", sum.var_count);
        }
        if let Some(names) = &var_names {
            println!("Names:  {}", names.join(", "));
        }
    }
    Ok(0)
}

fn main() -> ExitCode {
    match run_cli() {
        Ok(0) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::from(1)
        }
    }
}
