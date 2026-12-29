//! Comprehensive integration tests for `stat-syntax` (Stage 6).

use std::sync::Arc;

use indexmap::IndexMap;
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, SplitFileConfig, StatResult,
    StatisticalProcedure, ValueKey,
};
use stat_io::SavCompression;
use stat_syntax::{
    detect_script_runtimes, execute_script, extract_command_at_line, generate_add_files,
    generate_aggregate, generate_autorecode, generate_compute, generate_count_values,
    generate_get_file, generate_long_to_wide, generate_match_files, generate_rank_cases,
    generate_recode_different, generate_recode_same, generate_replace_missing,
    generate_save_outfile, generate_select_cases, generate_shift_values, generate_sort_cases,
    generate_sort_variables, generate_split_file, generate_transpose, generate_weight_cases,
    generate_wide_to_long, load_production_job, parse_script, run_production_job,
    save_production_job, substitute_parameters, validate_script, BatchOutputFormat,
    ProductionJobSpec, ScriptBridgeConfig, SyntaxError, SyntaxSession,
};
use stat_transform::{
    AggregateConfig, AggregateFunc, AggregateOutputMode, AggregateSpec, AutoRecodeConfig,
    AutoRecodeMapping, AutoRecodeOrder, ComputeConfig, CountCriterion, CountValuesConfig,
    LongToWideConfig, MergeJoinMode, NewValueSpec, OldValueSpec, ProportionFormula,
    RankCasesConfig, RankDirection, RankScoreType, RecodeDiffMapping, RecodeDifferentConfig,
    RecodeRule, RecodeSameConfig, ReplaceMissingConfig, ReplaceMissingEntry, ReplaceMissingMethod,
    SelectCasesConfig, SelectionMethod, ShiftDirection, ShiftValuesConfig, SortKey, SortVariableBy,
    TieMethod, TransposeConfig, UnselectedBehavior, WideToLongConfig, WideToLongGroup,
};

struct MockDescriptives;

impl StatisticalProcedure for MockDescriptives {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.descriptives".into(),
            name: "Mock Descriptives".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Mock descriptives for Stage 6 syntax dispatch testing".into(),
            version: "0.1.0".into(),
            supports_weights: true,
            supports_split_file: true,
        }
    }

    fn validate(&self, _dataset: &Dataset, _params: &ProcedureParams) -> StatResult<()> {
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        _ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let mut out = ProcedureOutput::new("base.descriptives", "Descriptive Statistics");
        let vars = params
            .get_string_list("variables")
            .map(|s| s.to_vec())
            .unwrap_or_default();
        let mut row_labels = Vec::new();
        let mut matrix = Vec::new();
        for v in vars {
            let vals = dataset.extract_valid_f64(&v, false, false)?;
            let valid: Vec<f64> = vals.into_iter().flatten().collect();
            let mean = if valid.is_empty() {
                0.0
            } else {
                valid.iter().sum::<f64>() / valid.len() as f64
            };
            row_labels.push(v);
            matrix.push(vec![
                CellValue::Integer(valid.len() as i64),
                CellValue::Number {
                    value: mean,
                    decimals: 2,
                },
            ]);
        }
        let tbl = PivotTable::new_simple_2d(
            "Descriptive Statistics",
            "Variable",
            row_labels,
            "Statistic",
            vec!["N".into(), "Mean".into()],
            matrix,
        )?;
        out.push_item(OutputItem::PivotTable(tbl));
        Ok(out)
    }
}

#[test]
fn lexer_parser_error_recovery_and_extract_command_at_line() {
    let script = r#"
* Leading star comment.
COMMENT Second style comment.
/* Block comment */
COMP x = MEAN.2(a, b, 3.5).
BOGUS_CMD foo bar.
EXEC.
ANOTHER_BAD_CMD 123.
DESC VARIABLES=x.
"#;

    let diags = validate_script(script);
    assert_eq!(diags.len(), 2, "expected 2 errors via recovery: {diags:?}");
    assert_eq!(diags[0].span.start_line, 6);
    assert_eq!(diags[1].span.start_line, 8);

    // extract_command_at_line on line 5 -> COMPUTE command
    let (span, snippet) = extract_command_at_line(script, 5).expect("command at line 5");
    assert_eq!(span.start_line, 5);
    assert!(snippet.contains("COMP x = MEAN.2(a, b, 3.5)."));

    // Comment line returns None
    assert!(extract_command_at_line(script, 2).is_none());
}

#[test]
fn end_to_end_inline_metadata_transforms_and_sav_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let sav_path = tmp.path().join("survey_out.sav");
    let sav_str = sav_path.to_string_lossy().replace('\\', "/");

    let script = format!(
        r#"
TITLE 'Stage 6 End-to-End Verification'.
SUBTITLE 'Inline Data, Metadata, Transforms & SAV Persistence'.

DATA LIST FREE / id name (A16) grp score1 score2.
BEGIN DATA.
1 'Ani' 1 80 85
2 'Budi' 1 70 .
3 'Citra' 2 90 95
4 'Dedi' 2 99 60
5 'Eka' 1 60 75
END DATA.

DATASET NAME SurveyMain.
VARIABLE LABELS score1 'Pre-Test Score' / score2 'Post-Test Score'.
VALUE LABELS grp 1 'Control' 2 'Treatment'.
MISSING VALUES score1 (99).
VARIABLE LEVEL score1 score2 (SCALE) / grp (NOMINAL).
FORMATS score1 (F8.1).

COMPUTE avg_score = MEAN.1(score1, score2).
IF (grp = 2) bonus = 10.
RECODE score1 (LO THRU 70 = 1) (71 THRU 85 = 2) (86 THRU HI = 3) INTO score_band.
AUTORECODE VARIABLES=name /INTO name_code.
COUNT high_cnt = score1 score2 (80 THRU HI).
SHIFT VALUES VARIABLE=score1 RESULT=score1_lag LAG=1.
RMV score2_imp = SMEAN(score2).
RANK VARIABLES=score1 (A) /RANK /NTILES(2) /TIES=MEAN.
AGGREGATE /OUTFILE=* MODE=ADDVARIABLES /BREAK=grp /grp_mean = MEAN(score1).
SORT CASES BY id (A).
EXECUTE.

SAVE OUTFILE='{sav_str}' /COMPRESSED.
DATASET CLOSE ALL.
GET FILE='{sav_str}'.
"#
    );

    let mut session = SyntaxSession::new();
    let result = execute_script(&mut session, &script).expect("full script should succeed");
    assert_eq!(result.failed, 0);
    assert!(result.statements_executed >= 20);
    assert_eq!(result.outputs.len(), 2); // TITLE + SUBTITLE

    let ds = session.active_dataset().expect("reloaded dataset active");
    assert_eq!(ds.row_count(), 5);
    assert!(ds.get_variable("avg_score").is_some());
    assert!(ds.get_variable("score_band").is_some());
    assert!(ds.get_variable("name_code").is_some());
    assert!(ds.get_variable("high_cnt").is_some());
    assert!(ds.get_variable("score1_lag").is_some());
    assert!(ds.get_variable("score2_imp").is_some());
    assert!(ds.get_variable("grp_mean").is_some());

    // Metadata preserved across .sav save + reload
    let score1_meta = ds.get_variable("score1").unwrap();
    assert_eq!(score1_meta.label.as_deref(), Some("Pre-Test Score"));
    assert_eq!(score1_meta.measure, MeasureLevel::Scale);
    assert!(score1_meta.missing_values.is_user_missing_f64(99.0));

    let grp_meta = ds.get_variable("grp").unwrap();
    assert_eq!(grp_meta.value_labels.get_f64(1.0), Some("Control"));
    assert_eq!(grp_meta.value_labels.get_f64(2.0), Some("Treatment"));

    // Verify numeric values: row 0 avg_score = (80+85)/2 = 82.5; row 3 score1 is user-missing (99) so MEAN.1(99, 60) = 60.0
    let avgs = ds.extract_valid_f64("avg_score", true, false).unwrap();
    assert!((avgs[0].unwrap() - 82.5).abs() < 1e-6);
    assert!((avgs[3].unwrap() - 60.0).abs() < 1e-6);

    // Row 1 score2_imp replaced missing with SMEAN of [85, 95, 60, 75] = 78.75
    let imp = ds.extract_valid_f64("score2_imp", true, false).unwrap();
    assert!((imp[1].unwrap() - 78.75).abs() < 1e-6);
}

#[test]
fn multi_dataset_merge_reshape_and_case_controls() {
    let script = r#"
DATA LIST FREE / id dept t1 t2.
BEGIN DATA.
1 10 5 8
2 20 6 9
3 10 7 10
END DATA.
DATASET NAME MainDS.

DATA LIST FREE / dept dept_budget.
BEGIN DATA.
10 500
20 800
END DATA.
DATASET NAME LookupDS.

DATASET ACTIVATE MainDS.
MATCH FILES /FILE=* /TABLE='LookupDS' /BY dept.
EXECUTE.

VARSTOCASES /MAKE score FROM t1 t2 /INDEX=wave.
CASESTOVARS /ID=id dept dept_budget /INDEX=wave.

DATASET COPY BackupDS.
SPLIT FILE LAYERED BY dept.
WEIGHT BY dept_budget.
WEIGHT OFF.
SPLIT FILE OFF.
SET SEED=42.
SELECT IF (id >= 2).
EXECUTE.
"#;

    let mut session = SyntaxSession::new();
    execute_script(&mut session, script).expect("multi-dataset script succeeds");

    let active = session.active_dataset().unwrap();
    assert_eq!(active.row_count(), 2); // id 2 and 3 after SELECT IF
    assert!(active.get_variable("dept_budget").is_some());
    assert!(active.get_variable("score.1").is_some());
    assert!(active.get_variable("score.2").is_some());

    // BackupDS still has all 3 rows untouched
    let backup_id = session.find_dataset_id_by_name("BackupDS").unwrap();
    assert_eq!(session.datasets.get(&backup_id).unwrap().row_count(), 3);
}

#[test]
fn generic_procedure_registry_dispatch_and_unregistered_error() {
    let mut session = SyntaxSession::new();
    session
        .registry
        .register(Arc::new(MockDescriptives))
        .unwrap();

    let ok_script = r#"
DATA LIST FREE / x y.
BEGIN DATA.
10 20
20 40
30 60
END DATA.
DESCRIPTIVES VARIABLES=x y /STATISTICS=MEAN STDDEV.
"#;
    let res = execute_script(&mut session, ok_script).expect("registered procedure executes");
    assert_eq!(res.outputs.len(), 1);
    assert_eq!(res.outputs[0].procedure_id, "base.descriptives");
    assert_eq!(res.outputs[0].items.len(), 1);

    // Unregistered procedure returns structured ProcedureNotRegistered error
    let err = execute_script(&mut session, "FREQUENCIES VARIABLES=x.").unwrap_err();
    match err {
        SyntaxError::ProcedureNotRegistered {
            command,
            procedure_id,
        } => {
            assert_eq!(command, "FREQUENCIES");
            assert_eq!(procedure_id, "base.frequencies");
        }
        other => panic!("expected ProcedureNotRegistered, got {other:?}"),
    }
}

#[test]
fn all_syntax_generators_roundtrip_parse_cleanly() {
    let snippets = vec![
        generate_compute(&ComputeConfig {
            target_variable: "total".into(),
            target_label: Some("Total Score".into()),
            target_type: None,
            expression: "x1 + x2".into(),
            if_condition: Some("grp = 1".into()),
            random_seed: None,
        }),
        generate_recode_same(&RecodeSameConfig {
            variables: vec!["q1".into(), "q2".into()],
            rules: vec![
                RecodeRule {
                    old: OldValueSpec::Value {
                        value: ValueKey::num(1.0),
                    },
                    new: NewValueSpec::Value {
                        value: ValueKey::num(5.0),
                    },
                },
                RecodeRule {
                    old: OldValueSpec::Else,
                    new: NewValueSpec::CopyOldValue,
                },
            ],
            if_condition: None,
        }),
        generate_recode_different(&RecodeDifferentConfig {
            mappings: vec![RecodeDiffMapping {
                source_variable: "age".into(),
                target_variable: "age_grp".into(),
                target_label: Some("Age Group".into()),
            }],
            rules: vec![
                RecodeRule {
                    old: OldValueSpec::LowestThru { high: 25.0 },
                    new: NewValueSpec::Value {
                        value: ValueKey::num(1.0),
                    },
                },
                RecodeRule {
                    old: OldValueSpec::ThruHighest { low: 26.0 },
                    new: NewValueSpec::Value {
                        value: ValueKey::num(2.0),
                    },
                },
            ],
            output_type: None,
            if_condition: None,
        }),
        generate_autorecode(&AutoRecodeConfig {
            mappings: vec![AutoRecodeMapping {
                source_variable: "city".into(),
                target_variable: "city_num".into(),
            }],
            order: AutoRecodeOrder::Descending,
            treat_blank_string_as_missing: true,
            same_scheme_for_all_vars: true,
        }),
        generate_count_values(&CountValuesConfig {
            target_variable: "cnt_5".into(),
            target_label: Some("Count of 5s".into()),
            source_variables: vec!["q1".into(), "q2".into()],
            criteria: vec![
                CountCriterion::Exact {
                    value: ValueKey::num(5.0),
                },
                CountCriterion::SysMis,
            ],
            if_condition: None,
        }),
        generate_shift_values(&ShiftValuesConfig {
            source_variable: "sales".into(),
            target_variable: "sales_lag1".into(),
            direction: ShiftDirection::Lag(1),
            target_label: None,
        }),
        generate_replace_missing(&ReplaceMissingConfig {
            entries: vec![ReplaceMissingEntry {
                source_variable: "y".into(),
                target_variable: Some("y_clean".into()),
                method: ReplaceMissingMethod::LinearInterpolation,
            }],
        }),
        generate_rank_cases(&RankCasesConfig {
            variables: vec!["score".into()],
            by_variables: vec!["grp".into()],
            direction: RankDirection::SmallestToLargest,
            ties: TieMethod::Mean,
            score_types: vec![
                RankScoreType::Rank,
                RankScoreType::Ntiles { groups: 4 },
                RankScoreType::NormalScores {
                    formula: ProportionFormula::Blom,
                },
            ],
        }),
        generate_sort_cases(&[
            SortKey {
                variable: "grp".into(),
                descending: false,
            },
            SortKey {
                variable: "score".into(),
                descending: true,
            },
        ]),
        generate_sort_variables(SortVariableBy::Name, false),
        generate_split_file(&SplitFileConfig::CompareGroups(vec!["grp".into()])),
        generate_select_cases(&SelectCasesConfig {
            method: SelectionMethod::IfCondition {
                expression: "age >= 18".into(),
            },
            output: UnselectedBehavior::DeleteUnselected,
        }),
        generate_weight_cases(Some("wt")),
        generate_aggregate(&AggregateConfig {
            break_variables: vec!["grp".into()],
            aggregations: vec![AggregateSpec {
                source_variable: "score".into(),
                target_variable: "mean_score".into(),
                func: AggregateFunc::Mean,
                target_label: Some("Group Mean".into()),
            }],
            output_mode: AggregateOutputMode::AddToActiveDataset,
        }),
        generate_wide_to_long(&WideToLongConfig {
            id_variable: Some("case_id".into()),
            fixed_variables: vec!["grp".into()],
            groups: vec![WideToLongGroup {
                target_variable: "score".into(),
                source_variables: vec!["t1".into(), "t2".into()],
            }],
            index_variable: "wave".into(),
            use_source_var_names_as_index: false,
            drop_empty_rows: true,
            new_dataset_name: None,
        }),
        generate_long_to_wide(&LongToWideConfig {
            id_variables: vec!["id".into()],
            index_variable: "wave".into(),
            value_variables: vec!["score".into()],
            new_dataset_name: None,
        }),
        generate_transpose(&TransposeConfig {
            variables: vec!["x".into(), "y".into()],
            name_variable: Some("id".into()),
            new_dataset_name: None,
        }),
        generate_add_files("other.sav"),
        generate_match_files(
            "lookup.sav",
            MergeJoinMode::ManyToOneSecondaryTable,
            &["id".into()],
        ),
        generate_get_file("input.sav"),
        generate_save_outfile("output.sav", Some(SavCompression::Zlib)),
    ];

    for (idx, sps) in snippets.iter().enumerate() {
        let parsed = parse_script(sps);
        assert!(
            parsed.is_ok(),
            "generator #{idx} failed roundtrip parse:\n{sps}\nerrors: {:?}",
            parsed.err()
        );
    }
}

#[test]
fn script_bridge_detection_disabled_and_optional_live_python() {
    let disabled = ScriptBridgeConfig {
        enabled: false,
        ..ScriptBridgeConfig::default()
    };
    let mut session = SyntaxSession::new();
    session.bridge_config = disabled;
    let err = execute_script(
        &mut session,
        "BEGIN PROGRAM PYTHON3.\nprint('hi')\nEND PROGRAM.\n",
    )
    .unwrap_err();
    assert!(matches!(err, SyntaxError::BridgeUnavailable { .. }));

    // Live probe on host
    let default_cfg = ScriptBridgeConfig::default();
    let status = detect_script_runtimes(&default_cfg);
    if status.python3.available {
        let mut live_session = SyntaxSession::new();
        live_session.bridge_config = default_cfg;
        let script = r#"
DATA LIST FREE / a b.
BEGIN DATA.
2 3
4 5
END DATA.
BEGIN PROGRAM PYTHON3.
rows = statnova.get_active_data()
for r in rows:
    r["sum_ab"] = r["a"] + r["b"]
statnova.set_active_data(rows)
statnova.add_output_text("Python Summary", f"Processed {len(rows)} rows")
print("PYTHON_OK", len(rows))
END PROGRAM.
"#;
        let res = execute_script(&mut live_session, script).expect("live Python3 bridge succeeds");
        assert!(res
            .logs
            .iter()
            .any(|l| l.stdout.as_deref().unwrap_or("").contains("PYTHON_OK 2")));
        let ds = live_session.active_dataset().unwrap();
        assert!(ds.get_variable("sum_ab").is_some());
        let sums = ds.extract_valid_f64("sum_ab", true, false).unwrap();
        assert_eq!(sums, vec![Some(5.0), Some(9.0)]);
    }
}

#[test]
fn production_job_macro_substitution_and_html_json_reports() {
    let tmp = tempfile::tempdir().unwrap();
    let sps_path = tmp.path().join("pipeline.sps");
    let out_csv = tmp.path().join("result.csv");
    let html_report = tmp.path().join("report.html");
    let json_report = tmp.path().join("report.json");
    let spj_path = tmp.path().join("job.spj");

    std::fs::write(
        &sps_path,
        r#"
TITLE 'Batch Report for @cohort'.
DATA LIST FREE / id score.
BEGIN DATA.
1 10
2 20
3 30
END DATA.
COMPUTE scaled = score * @multiplier.
SAVE TRANSLATE /OUTFILE='@out_csv' /TYPE=CSV /FIELDNAMES /REPLACE.
"#,
    )
    .unwrap();

    let mut params = IndexMap::new();
    params.insert("cohort".into(), "Cohort2026".into());
    params.insert("multiplier".into(), "2.5".into());
    params.insert(
        "out_csv".into(),
        out_csv.to_string_lossy().replace('\\', "/"),
    );

    assert_eq!(
        substitute_parameters("Hello @cohort x@multiplier", &params),
        "Hello Cohort2026 x2.5"
    );

    let spec = ProductionJobSpec {
        name: "Nightly Pipeline".into(),
        description: Some("Automated cohort scoring".into()),
        script_paths: vec![sps_path.to_string_lossy().into_owned()],
        inline_script: None,
        parameters: params,
        output_path: Some(html_report.to_string_lossy().into_owned()),
        output_format: BatchOutputFormat::Html,
        stop_on_error: true,
        working_dir: None,
    };

    save_production_job(&spec, &spj_path).unwrap();
    let loaded = load_production_job(&spj_path).unwrap();
    assert_eq!(loaded.name, "Nightly Pipeline");

    let mut session = SyntaxSession::new();
    let report = run_production_job(&loaded, &mut session).unwrap();
    assert_eq!(report.scripts_run, 1);
    assert_eq!(report.failed, 0);
    assert!(out_csv.exists());
    assert!(html_report.exists());
    let html_text = std::fs::read_to_string(&html_report).unwrap();
    assert!(html_text.contains("Batch Report for Cohort2026"));

    // Also verify JSON report output
    let mut json_spec = loaded;
    json_spec.output_path = Some(json_report.to_string_lossy().into_owned());
    json_spec.output_format = BatchOutputFormat::Json;
    let mut session2 = SyntaxSession::new();
    run_production_job(&json_spec, &mut session2).unwrap();
    assert!(json_report.exists());
    let json_text = std::fs::read_to_string(&json_report).unwrap();
    let parsed_json: serde_json::Value = serde_json::from_str(&json_text).unwrap();
    assert_eq!(parsed_json["job_name"], "Nightly Pipeline");
}

#[test]
fn oms_and_omsend_syntax_capture_and_flush() {
    let tmp = tempfile::tempdir().unwrap();
    let html_path = tmp.path().join("oms_capture.html");
    let html_str = html_path.to_string_lossy().replace('\\', "/");

    let mut session = SyntaxSession::new();
    session
        .registry
        .register(Arc::new(MockDescriptives))
        .unwrap();

    let script = format!(
        r#"
DATA LIST FREE / x y.
BEGIN DATA.
10 20
30 40
END DATA.
OMS /SELECT TABLES /IF COMMANDS=['DESCRIPTIVES'] /DESTINATION FORMAT=HTML OUTFILE='{html_str}' /VIEWER=NO.
DESCRIPTIVES VARIABLES=x y.
OMSEND.
"#
    );

    let res = execute_script(&mut session, &script).expect("OMS script succeeds");
    assert_eq!(res.failed, 0);
    // VIEWER=NO suppressed the DESCRIPTIVES output from viewer outputs
    assert!(res.outputs.is_empty());
    assert!(html_path.exists());
    let html = std::fs::read_to_string(&html_path).unwrap();
    assert!(html.contains("Descriptive Statistics"));
    assert!(html.contains("20.00"));
}
