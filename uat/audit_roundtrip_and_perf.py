#!/usr/bin/env python3
"""Audit file roundtrip (.zsav/.snv/.xlsx), 6 OMS export formats, and 50k-row performance."""

import json
import os
import subprocess
import time
import xml.etree.ElementTree as ET
import zipfile

CLI = os.path.join("target", "release", "statnova.exe")


def run_cli(args):
    t0 = time.perf_counter()
    p = subprocess.run([CLI] + args, capture_output=True, text=True)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    return p.returncode, p.stdout, p.stderr, dt_ms


def audit_roundtrip():
    src = "uat/out/kuesioner_processed.zsav"
    snv = "uat/out/roundtrip.snv"
    sav = "uat/out/roundtrip.sav"
    xlsx = "uat/out/roundtrip.xlsx"
    res = {}

    for dst, label in [(snv, "zsav_to_snv"), (sav, "snv_to_sav"), (xlsx, "sav_to_xlsx")]:
        inp = src if label == "zsav_to_snv" else (snv if label == "snv_to_sav" else sav)
        rc, out, err, ms = run_cli(["convert", inp, dst])
        res[label] = {"ok": rc == 0, "ms": round(ms, 1), "err": err.strip()}

    # Inspect original .zsav vs roundtripped .snv and .sav
    insp = {}
    for key, path in [("zsav", src), ("snv", snv), ("sav", sav)]:
        rc, out, err, _ = run_cli(["inspect", "--full", "--json", path])
        insp[key] = json.loads(out) if rc == 0 else {"error": err}

    def check_meta(info):
        summ = info.get("summary") or {}
        vars_list = info.get("variables") or []
        return {
            "rows": summ.get("row_count"),
            "vars": summ.get("var_count"),
            "var_count_listed": len(vars_list),
            "has_x1_tot": "X1_TOT" in vars_list,
            "has_z_scores": "Zusia" in vars_list and "ZX1_TOT" in vars_list,
        }

    # Verify Value Labels & Missing Values survived .zsav -> .snv -> .sav roundtrip by running FREQUENCIES + DESCRIPTIVES
    rt_sps = "uat/out/roundtrip_check.sps"
    with open(rt_sps, "w", encoding="utf-8") as f:
        f.write("FREQUENCIES VARIABLES=wilayah.\nDESCRIPTIVES VARIABLES=usia.\n")
    rc_rt, _, err_rt, _ = run_cli([
        "run", rt_sps,
        "--input", "uat/out/roundtrip.sav",
        "--format", "json",
        "--output", "uat/out/roundtrip_check.json",
    ])
    vl_preserved = False
    mv_preserved = False
    if rc_rt == 0:
        rt_doc = json.load(open("uat/out/roundtrip_check.json", encoding="utf-8"))
        txt_dump = json.dumps(rt_doc)
        vl_preserved = "Barat" in txt_dump and "Tengah" in txt_dump and "Timur" in txt_dump
        # usia has 200 total - 5 sysmis - 5 user-missing (99) = 190 valid
        for o in rt_doc.get("outputs", []):
            if o.get("procedure_id") == "base.descriptives":
                for it in o.get("items", []):
                    if it.get("type") == "pivot_table":
                        for c in it["data"].get("cells", []):
                            if c["coords"] == [0, 0]:
                                v = c["value"].get("value")
                                num = v.get("value") if isinstance(v, dict) else v
                                if num == 190 or num == 190.0:
                                    mv_preserved = True

    res["inspect_zsav"] = check_meta(insp["zsav"])
    res["inspect_snv"] = check_meta(insp["snv"])
    res["inspect_sav"] = check_meta(insp["sav"])
    res["roundtrip_sav_value_labels_preserved"] = vl_preserved
    res["roundtrip_sav_missing_values_preserved"] = mv_preserved
    return res


def audit_exports():
    out = {}
    # 1. DOCX
    docx_p = "uat/out/report.docx"
    with zipfile.ZipFile(docx_p, "r") as z:
        names = z.namelist()
        ET.fromstring(z.read("word/document.xml"))
    out["docx"] = {"ok": "word/document.xml" in names, "bytes": os.path.getsize(docx_p)}

    # 2. XLSX
    xlsx_p = "uat/out/report.xlsx"
    with zipfile.ZipFile(xlsx_p, "r") as z:
        names = z.namelist()
        ET.fromstring(z.read("xl/workbook.xml"))
    out["xlsx"] = {"ok": "xl/workbook.xml" in names, "bytes": os.path.getsize(xlsx_p)}

    # 3. PDF
    pdf_p = "uat/out/report.pdf"
    raw_pdf = open(pdf_p, "rb").read()
    out["pdf"] = {
        "ok": raw_pdf.startswith(b"%PDF-1.4") and b"%%EOF" in raw_pdf[-64:],
        "bytes": len(raw_pdf),
    }

    # 4. HTML
    html_p = "uat/out/report.html"
    txt_html = open(html_p, encoding="utf-8").read()
    out["html"] = {
        "ok": "border-collapse:collapse" in txt_html and "<table" in txt_html,
        "bytes": os.path.getsize(html_p),
    }

    # 5. LaTeX
    tex_p = "uat/out/report.tex"
    txt_tex = open(tex_p, encoding="utf-8").read()
    out["latex"] = {
        "ok": "\\begin{table}" in txt_tex and "\\toprule" in txt_tex,
        "bytes": os.path.getsize(tex_p),
    }

    # 6. JSON
    json_p = "uat/out/report.json"
    j = json.load(open(json_p, encoding="utf-8"))
    out["json"] = {"ok": isinstance(j, (dict, list)), "bytes": os.path.getsize(json_p)}
    return out


def audit_perf_50k():
    timings = {}
    # 1. Import CSV (via convert to temp .snv)
    rc, _, err, ms = run_cli(["convert", "uat/out/fixtures/perf_50k.csv", "uat/out/perf_50k_tmp.snv"])
    timings["import_csv_to_snv_ms"] = round(ms, 1) if rc == 0 else err

    # 2. Import ZSAV (via inspect --full)
    rc, _, err, ms = run_cli(["inspect", "--full", "uat/out/fixtures/perf_50k.zsav"])
    timings["import_zsav_inspect_ms"] = round(ms, 1) if rc == 0 else err

    # 3. Sort + Descriptives + Regression via .sps on perf_50k.zsav
    for name, cmd in [
        ("sort_cases_ms", "SORT CASES BY x1 (A).\n"),
        ("descriptives_ms", "DESCRIPTIVES VARIABLES=x1 x2 x3 x4 x5 x6 x7 y.\n"),
        ("regression_ms", "REGRESSION /DEPENDENT y /METHOD=ENTER x1 x2 x3.\n"),
    ]:
        sps = f"uat/out/perf_{name}.sps"
        with open(sps, "w", encoding="utf-8") as f:
            f.write(cmd)
        rc, _, err, ms = run_cli(["run", sps, "--input", "uat/out/fixtures/perf_50k.zsav"])
        timings[name] = round(ms, 1) if rc == 0 else err

    return timings


if __name__ == "__main__":
    report = {
        "roundtrip": audit_roundtrip(),
        "exports": audit_exports(),
        "perf_50k": audit_perf_50k(),
    }
    with open("uat/out/audit_results.json", "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
    print(json.dumps(report, indent=2))
