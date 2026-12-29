//! End-to-end binary integration tests for `statnova` CLI (Production Facility).

use std::fs;
use std::process::Command;

use indexmap::IndexMap;
use stat_syntax::{save_production_job, BatchOutputFormat, ProductionJobSpec};

fn statnova_bin() -> &'static str {
    env!("CARGO_BIN_EXE_statnova")
}

#[test]
fn cli_check_valid_and_invalid_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let valid_sps = tmp.path().join("valid.sps");
    let invalid_sps = tmp.path().join("invalid.sps");

    fs::write(
        &valid_sps,
        "DATA LIST FREE / x y.\nBEGIN DATA.\n1 2\nEND DATA.\nCOMPUTE z = x + y.\nEXECUTE.\n",
    )
    .unwrap();
    fs::write(&invalid_sps, "COMPUTE z = x + y\nNOT_A_CMD 123.\n").unwrap();

    let ok_out = Command::new(statnova_bin())
        .args(["check", valid_sps.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        ok_out.status.success(),
        "valid check failed: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );

    let bad_out = Command::new(statnova_bin())
        .args(["check", "--json", invalid_sps.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !bad_out.status.success(),
        "invalid script must exit non-zero"
    );
    let stdout = String::from_utf8_lossy(&bad_out.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(parsed.as_array().is_some_and(|a| !a.is_empty()));
}

#[test]
fn cli_run_convert_inspect_and_job_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("etl.sps");
    let sav_path = tmp.path().join("scored.sav");
    let csv_path = tmp.path().join("scored.csv");
    let report_path = tmp.path().join("run_report.json");
    let spj_path = tmp.path().join("nightly.spj");
    let spj_html = tmp.path().join("nightly.html");

    let sav_str = sav_path.to_string_lossy().replace('\\', "/");
    fs::write(
        &script_path,
        format!(
            r#"
TITLE 'CLI Pipeline @tag'.
DATA LIST FREE / id val.
BEGIN DATA.
1 10
2 20
3 30
END DATA.
COMPUTE doubled = val * @factor.
SAVE OUTFILE='{sav_str}' /COMPRESSED.
"#
        ),
    )
    .unwrap();

    // 1. `statnova run`
    let run_out = Command::new(statnova_bin())
        .args([
            "run",
            script_path.to_str().unwrap(),
            "--param",
            "tag=V1",
            "--param",
            "factor=2",
            "--format",
            "json",
            "--output",
            report_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert!(sav_path.exists());
    assert!(report_path.exists());

    // 2. `statnova convert` (.sav -> .csv)
    let conv_out = Command::new(statnova_bin())
        .args([
            "convert",
            sav_path.to_str().unwrap(),
            csv_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        conv_out.status.success(),
        "convert failed: {}",
        String::from_utf8_lossy(&conv_out.stderr)
    );
    let csv_text = fs::read_to_string(&csv_path).unwrap();
    assert!(csv_text.contains("doubled"));
    assert!(csv_text.contains("60"));

    // 3. `statnova inspect --full --json`
    let insp_out = Command::new(statnova_bin())
        .args(["inspect", "--full", "--json", sav_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(insp_out.status.success());
    let insp_json: serde_json::Value =
        serde_json::from_slice(&insp_out.stdout).expect("valid inspect JSON");
    assert_eq!(insp_json["summary"]["row_count"], 3);
    assert_eq!(insp_json["summary"]["var_count"], 3);

    // 4. `statnova job` (.spj -> .html)
    let mut params = IndexMap::new();
    params.insert("tag".into(), "Nightly".into());
    params.insert("factor".into(), "3".into());
    let spec = ProductionJobSpec {
        name: "CLI Nightly Job".into(),
        description: Some("Test batch job".into()),
        script_paths: vec![script_path.to_string_lossy().into_owned()],
        inline_script: None,
        parameters: params,
        output_path: Some(spj_html.to_string_lossy().into_owned()),
        output_format: BatchOutputFormat::Html,
        stop_on_error: true,
        working_dir: None,
    };
    save_production_job(&spec, &spj_path).unwrap();

    let job_out = Command::new(statnova_bin())
        .args(["job", spj_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        job_out.status.success(),
        "job failed: {}",
        String::from_utf8_lossy(&job_out.stderr)
    );
    let html = fs::read_to_string(&spj_html).unwrap();
    assert!(html.contains("CLI Pipeline Nightly"));
}

#[test]
fn cli_runs_stat_base_procedures_and_oms_export() {
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("base_stats.sps");
    let oms_html = tmp.path().join("base_oms.html");
    let oms_docx = tmp.path().join("base_oms.docx");
    let oms_html_str = oms_html.to_string_lossy().replace('\\', "/");
    let oms_docx_str = oms_docx.to_string_lossy().replace('\\', "/");

    fs::write(
        &script_path,
        format!(
            r#"
DATA LIST FREE / grp score q1 q2 q3 q4.
BEGIN DATA.
1 10 1 1 2 1
1 12 2 2 2 3
1 14 3 3 3 3
1 16 4 4 4 5
2 20 5 5 4 5
2 22 4 5 4 4
2 24 3 3 3 2
2 26 5 4 5 5
3 30 2 2 1 2
3 32 1 2 1 1
3 34 4 4 4 4
3 36 5 5 5 5
END DATA.
OMS /SELECT TABLES /DESTINATION FORMAT=HTML OUTFILE='{oms_html_str}'.
OMS /SELECT TABLES /DESTINATION FORMAT=DOCX OUTFILE='{oms_docx_str}'.
FREQUENCIES VARIABLES=grp score /NTILES=4.
DESCRIPTIVES VARIABLES=score /SAVE.
T-TEST GROUPS=grp(1 2) /VARIABLES=score.
ONEWAY score BY grp /STATISTICS DESCRIPTIVES HOMOGENEITY WELCH /POSTHOC=TUKEY GH.
CORRELATIONS /VARIABLES=q1 q2 q3 q4.
RELIABILITY /VARIABLES=q1 q2 q3 q4 /MODEL=ALPHA /SUMMARY=TOTAL /ICC=MODEL(MIXED).
OMSEND.
"#
        ),
    )
    .unwrap();

    let out = Command::new(statnova_bin())
        .args(["run", script_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stat-base CLI script failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(oms_html.exists(), "OMS HTML export must exist");
    assert!(oms_docx.exists(), "OMS DOCX export must exist");
    let html_content = fs::read_to_string(&oms_html).unwrap();
    assert!(html_content.contains("ANOVA"));
    assert!(html_content.contains("Reliability Statistics"));
    assert!(fs::metadata(&oms_docx).unwrap().len() > 500);
}

#[test]
fn cli_runs_stat_glm_procedures_and_oms_export() {
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("glm_stats.sps");
    let oms_html = tmp.path().join("glm_oms.html");
    let oms_html_str = oms_html.to_string_lossy().replace('\\', "/");

    fs::write(
        &script_path,
        format!(
            r#"
DATA LIST FREE / grp subj y x1 x2 pass cnt.
BEGIN DATA.
1 1 12 2 1 0 3
1 1 14 3 1 0 4
1 2 15 4 2 1 5
1 2 17 5 2 1 6
2 3 19 6 3 1 7
2 3 21 7 3 1 9
2 4 22 8 4 1 10
2 4 25 9 4 1 12
3 5 10 1 1 0 2
3 5 11 2 1 0 2
3 6 20 7 3 1 8
3 6 23 8 4 1 11
END DATA.
OMS /SELECT TABLES /DESTINATION FORMAT=HTML OUTFILE='{oms_html_str}'.
REGRESSION /DEPENDENT y /METHOD=ENTER x1 x2 /STATISTICS COLLIN HETERO /RESIDUALS DURBIN /SAVE PRED COOK.
LOGISTIC REGRESSION VARIABLES=pass WITH x1.
UNIANOVA y BY grp WITH x1 /METHOD=SSTYPE(3).
GENLIN cnt WITH x1 /DISTRIBUTION=POISSON /LINK=LOG.
MIXED y WITH x1 /SUBJECT=subj /METHOD=REML.
OMSEND.
"#
        ),
    )
    .unwrap();

    let out = Command::new(statnova_bin())
        .args(["run", script_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stat-glm CLI script failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(oms_html.exists(), "OMS HTML export must exist");
    let html_content = fs::read_to_string(&oms_html).unwrap();
    assert!(html_content.contains("Model Summary"));
    assert!(html_content.contains("Tests of Between-Subjects Effects"));
    assert!(html_content.contains("Estimates of Fixed Effects"));
}
