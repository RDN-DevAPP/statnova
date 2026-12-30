import React, { useEffect, useRef, useState } from "react";
import { Check, ChevronRight } from "lucide-react";
import { SPSS_MENU_SCHEMA, type MenuItemDef, type TopMenuDef } from "../lib/menuSchema";
import { extractErrorMessage, tauriApi } from "../lib/tauriApi";
import { useAppStore } from "../store/useAppStore";

interface MenuBarProps {
  onSyntaxAction?: (actionId: string) => void;
  onOutputAction?: (actionId: string) => void;
  onRequestExit?: () => void;
}

export const MenuBar: React.FC<MenuBarProps> = ({
  onSyntaxAction,
  onOutputAction,
  onRequestExit,
}) => {
  const [openMenuId, setOpenMenuId] = useState<string | null>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const onSyntaxActionRef = useRef(onSyntaxAction);
  const onOutputActionRef = useRef(onOutputAction);
  onSyntaxActionRef.current = onSyntaxAction;
  onOutputActionRef.current = onOutputAction;

  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const activeTab = useAppStore((s) => s.activeTab);
  const recentFiles = useAppStore((s) => s.recentFiles);
  const openDatasets = useAppStore((s) => s.openDatasets);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const variableList = useAppStore((s) => s.variableList);
  const openWindows = useAppStore((s) => s.openWindows);
  const canUndo = useAppStore((s) => s.canUndo);
  const canRedo = useAppStore((s) => s.canRedo);
  const undoLabel = useAppStore((s) => s.undoLabel);
  const redoLabel = useAppStore((s) => s.redoLabel);
  const outputSnapshot = useAppStore((s) => s.outputSnapshot);

  const newDataset = useAppStore((s) => s.newDataset);
  const setActiveDataset = useAppStore((s) => s.setActiveDataset);
  const applySnapshot = useAppStore((s) => s.applySnapshot);
  const openFileFlow = useAppStore((s) => s.openFileFlow);
  const saveActiveFlow = useAppStore((s) => s.saveActiveFlow);
  const updatePrefs = useAppStore((s) => s.updatePrefs);
  const toggleValueLabels = useAppStore((s) => s.toggleValueLabels);
  const setActiveTab = useAppStore((s) => s.setActiveTab);
  const toggleDataVariableTab = useAppStore((s) => s.toggleDataVariableTab);
  const openWindow = useAppStore((s) => s.openWindow);
  const focusWindow = useAppStore((s) => s.focusWindow);
  const setAboutOpen = useAppStore((s) => s.setAboutOpen);
  const pushToast = useAppStore((s) => s.pushToast);

  const undoEdit = useAppStore((s) => s.undoEdit);
  const redoEdit = useAppStore((s) => s.redoEdit);
  const cutFocusedCellToClipboard = useAppStore((s) => s.cutFocusedCellToClipboard);
  const copyFocusedCellToClipboard = useAppStore((s) => s.copyFocusedCellToClipboard);
  const pasteFromClipboardAtFocused = useAppStore((s) => s.pasteFromClipboardAtFocused);
  const clearFocusedOrSelectedCells = useAppStore((s) => s.clearFocusedOrSelectedCells);
  const insertVariableAtFocused = useAppStore((s) => s.insertVariableAtFocused);
  const insertCaseAtFocused = useAppStore((s) => s.insertCaseAtFocused);
  const openFindReplaceModal = useAppStore((s) => s.openFindReplaceModal);
  const openGoToModal = useAppStore((s) => s.openGoToModal);
  const openDialog = useAppStore((s) => s.openDialog);
  const newSyntaxDocument = useAppStore((s) => s.newSyntaxDocument);
  const openSyntaxFileFlow = useAppStore((s) => s.openSyntaxFileFlow);
  const newOutputDocument = useAppStore((s) => s.newOutputDocument);
  const openOutputFileFlow = useAppStore((s) => s.openOutputFileFlow);
  const setProductionModalOpen = useAppStore((s) => s.setProductionModalOpen);
  const setScriptBridgeModalOpen = useAppStore((s) => s.setScriptBridgeModalOpen);
  const setOmsModalOpen = useAppStore((s) => s.setOmsModalOpen);

  const handleSetUnknownMeasurement = async () => {
    const unknownVars = variableList.filter((v) => v.measure === "unknown");
    if (unknownVars.length === 0) {
      pushToast("Semua variabel sudah memiliki Measurement Level.", "info");
      return;
    }
    try {
      let lastSnap = null;
      for (const v of unknownVars) {
        const inferred =
          v.var_type.kind === "string" || v.value_labels.length > 0 ? "nominal" : "scale";
        lastSnap = await tauriApi.updateVariableMetadata(v.name, {
          ...v,
          measure: inferred,
        });
      }
      if (lastSnap) {
        await applySnapshot(lastSnap);
      }
      pushToast(
        `Measurement Level diperbarui otomatis untuk ${unknownVars.length} variabel.`,
        "info",
      );
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const executeItem = (item: MenuItemDef) => {
    setOpenMenuId(null);

    if (item.plannedStage) {
      pushToast(`Modul '${item.label}' dijadwalkan pada ${item.plannedStage}`, "info");
      return;
    }

    switch (item.id) {
      case "file.new.data":
        void newDataset();
        return;
      case "file.new.syntax":
        void newSyntaxDocument();
        return;
      case "file.new.output":
        void newOutputDocument();
        return;
      case "file.open.data":
        void openFileFlow(undefined, "auto");
        return;
      case "file.open.syntax":
        void openSyntaxFileFlow();
        return;
      case "file.open.output":
        void openOutputFileFlow();
        return;
      case "file.import.excel":
        void (async () => {
          const picked = await tauriApi.pickOpenDataFile([
            { name: "Excel / OpenDocument", extensions: ["xlsx", "xls", "ods"] },
          ]);
          if (picked) await openFileFlow(picked, "excel");
        })();
        return;
      case "file.import.csv":
      case "file.import.text":
        void (async () => {
          const picked = await tauriApi.pickOpenDataFile([
            { name: "CSV / Text", extensions: ["csv", "tsv", "txt"] },
          ]);
          if (picked) await openFileFlow(picked, "csv");
        })();
        return;
      case "file.import.sas":
        void (async () => {
          const picked = await tauriApi.pickOpenDataFile([
            { name: "SAS Data", extensions: ["sas7bdat"] },
          ]);
          if (picked) await openFileFlow(picked, "auto");
        })();
        return;
      case "file.import.stata":
        void (async () => {
          const picked = await tauriApi.pickOpenDataFile([
            { name: "Stata Data", extensions: ["dta"] },
          ]);
          if (picked) await openFileFlow(picked, "auto");
        })();
        return;
      case "file.import.parquet_json":
        void (async () => {
          const picked = await tauriApi.pickOpenDataFile([
            { name: "Parquet / JSON", extensions: ["parquet", "json", "ndjson", "jsonl"] },
          ]);
          if (picked) await openFileFlow(picked, "auto");
        })();
        return;
      case "file.import.database.query":
        openDialog("import_database");
        return;
      case "file.save":
        if (onSyntaxAction) {
          onSyntaxAction("save");
        } else if (onOutputAction) {
          onOutputAction("save");
        } else {
          void saveActiveFlow(false);
        }
        return;
      case "file.save_as":
        if (onSyntaxAction) {
          onSyntaxAction("save_as");
        } else if (onOutputAction) {
          onOutputAction("save_as");
        } else {
          void saveActiveFlow(true);
        }
        return;
      case "file.export.xlsx":
        if (onOutputAction) {
          onOutputAction("export");
        } else {
          void saveActiveFlow(true, "xlsx");
        }
        return;
      case "file.export.csv":
        void saveActiveFlow(true, "csv");
        return;
      case "file.export.sav":
        void saveActiveFlow(true, "sav");
        return;
      case "file.export.snv":
        void saveActiveFlow(true, "stat_nova_project");
        return;
      case "file.export.dta":
        void saveActiveFlow(true, "dta");
        return;
      case "file.print":
        if (onSyntaxAction) {
          onSyntaxAction("print");
        } else if (onOutputAction) {
          onOutputAction("print");
        } else {
          window.print();
        }
        return;
      case "file.exit":
        if (onRequestExit) {
          onRequestExit();
        } else {
          void tauriApi.exitApp();
        }
        return;

      case "edit.undo":
        if (onSyntaxAction) {
          onSyntaxAction("undo");
        } else if (onOutputAction) {
          onOutputAction("undo");
        } else {
          void undoEdit();
        }
        return;
      case "edit.redo":
        if (onSyntaxAction) {
          onSyntaxAction("redo");
        } else if (onOutputAction) {
          onOutputAction("redo");
        } else {
          void redoEdit();
        }
        return;
      case "edit.cut":
        if (onSyntaxAction) {
          onSyntaxAction("cut");
        } else {
          void cutFocusedCellToClipboard();
        }
        return;
      case "edit.copy":
        if (onSyntaxAction) {
          onSyntaxAction("copy");
        } else if (onOutputAction) {
          onOutputAction("copy");
        } else {
          void copyFocusedCellToClipboard();
        }
        return;
      case "edit.paste":
        if (onSyntaxAction) {
          onSyntaxAction("paste");
        } else {
          void pasteFromClipboardAtFocused();
        }
        return;
      case "edit.clear":
        if (onSyntaxAction) {
          onSyntaxAction("clear");
        } else if (onOutputAction) {
          onOutputAction("clear");
        } else {
          void clearFocusedOrSelectedCells();
        }
        return;
      case "edit.select_all":
        if (onSyntaxAction) {
          onSyntaxAction("select_all");
        } else {
          pushToast("Gunakan klik header baris/kolom untuk memilih data pada grid.", "info");
        }
        return;
      case "edit.insert_var":
        void insertVariableAtFocused();
        return;
      case "edit.insert_cases":
        void insertCaseAtFocused();
        return;
      case "edit.find":
        if (onSyntaxAction) {
          onSyntaxAction("find");
        } else {
          openFindReplaceModal("find");
        }
        return;
      case "edit.replace":
        if (onSyntaxAction) {
          onSyntaxAction("replace");
        } else {
          openFindReplaceModal("replace");
        }
        return;
      case "edit.goto_case":
        if (onSyntaxAction) {
          onSyntaxAction("goto_line");
        } else {
          openGoToModal("case");
        }
        return;
      case "edit.goto_var":
        openGoToModal("variable");
        return;
      case "edit.options":
        openDialog("edit_options");
        return;

      case "view.status_bar":
        void updatePrefs({ show_status_bar: !uiPrefs.show_status_bar });
        return;
      case "view.toolbars":
        void updatePrefs({ show_toolbar: !uiPrefs.show_toolbar });
        return;
      case "view.gridlines":
        void updatePrefs({ show_gridlines: !uiPrefs.show_gridlines });
        return;
      case "view.value_labels":
        void toggleValueLabels();
        return;
      case "view.theme.classic_light":
        void updatePrefs({ theme: "classic_light" });
        return;
      case "view.theme.modern_dark":
        void updatePrefs({ theme: "modern_dark" });
        return;
      case "view.output_mode.classic":
        void updatePrefs({ output_mode: "classic_viewer" });
        return;
      case "view.output_mode.workbook":
        void updatePrefs({ output_mode: "workbook_mode" });
        return;
      case "view.variables.data":
        setActiveTab("data");
        return;
      case "view.variables.variable":
        setActiveTab("variable");
        return;

      // Menu Data
      case "data.define_props":
        setActiveTab("variable");
        void openWindow("data_editor");
        return;
      case "data.set_measurement":
        void handleSetUnknownMeasurement();
        return;
      case "data.copy_props":
        openDialog("utilities_variables");
        return;
      case "data.define_dates":
        openDialog("compute");
        return;
      case "data.define_mrsets":
        openDialog("analyze_mr_define");
        return;
      case "data.validation.validate":
      case "data.validation.rules":
        openDialog("data_validation");
        return;
      case "data.duplicates":
        openDialog("duplicates");
        return;
      case "data.unusual":
        openDialog("unusual");
        return;
      case "data.sort_cases":
        openDialog("sort_cases");
        return;
      case "data.sort_vars":
        openDialog("sort_vars");
        return;
      case "data.transpose":
        openDialog("transpose");
        return;
      case "data.merge.add_cases":
        openDialog("merge_add_cases");
        return;
      case "data.merge.add_vars":
        openDialog("merge_add_vars");
        return;
      case "data.restructure":
        openDialog("restructure");
        return;
      case "data.aggregate":
        openDialog("aggregate");
        return;
      case "data.split_file":
        openDialog("split_file");
        return;
      case "data.select_cases":
        openDialog("select_cases");
        return;
      case "data.weight_cases":
        openDialog("weight_cases");
        return;

      // Menu Transform
      case "transform.compute":
      case "transform.date_wizard":
        openDialog("compute");
        return;
      case "transform.count":
        openDialog("count_values");
        return;
      case "transform.shift":
      case "transform.time_series":
        openDialog("shift_values");
        return;
      case "transform.recode_same":
        openDialog("recode_same");
        return;
      case "transform.recode_diff":
        openDialog("recode_diff");
        return;
      case "transform.auto_recode":
        openDialog("auto_recode");
        return;
      case "transform.dummy":
        openDialog("dummy_vars");
        return;
      case "transform.visual_bin":
        openDialog("visual_binning");
        return;
      case "transform.optimal_bin":
        openDialog("optimal_binning");
        return;
      case "transform.adp.auto":
      case "transform.adp.interactive":
        openDialog("auto_data_prep");
        return;
      case "transform.rank":
        openDialog("rank_cases");
        return;
      case "transform.replace_missing":
        openDialog("replace_missing");
        return;
      case "transform.rng":
        openDialog("transform_rng");
        return;

      // Menu Analyze (Stage 8: stat-base)
      case "analyze.desc.freq":
        openDialog("analyze_frequencies");
        return;
      case "analyze.desc.desc":
        openDialog("analyze_descriptives");
        return;
      case "analyze.desc.explore":
        openDialog("analyze_explore");
        return;
      case "analyze.desc.crosstabs":
        openDialog("analyze_crosstabs");
        return;
      case "analyze.desc.ratio":
        openDialog("analyze_ratio");
        return;
      case "analyze.desc.pp":
        openDialog("analyze_pp");
        return;
      case "analyze.desc.qq":
        openDialog("analyze_qq");
        return;
      case "analyze.cm.means":
        openDialog("analyze_means");
        return;
      case "analyze.cm.one_t":
        openDialog("analyze_one_sample_t");
        return;
      case "analyze.cm.ind_t":
        openDialog("analyze_independent_t");
        return;
      case "analyze.cm.paired_t":
        openDialog("analyze_paired_t");
        return;
      case "analyze.cm.anova":
        openDialog("analyze_oneway_anova");
        return;
      case "analyze.corr.bivariate":
        openDialog("analyze_bivariate_corr");
        return;
      case "analyze.corr.partial":
        openDialog("analyze_partial_corr");
        return;
      case "analyze.corr.distances":
        openDialog("analyze_distances");
        return;
      case "analyze.scale.reliability":
        openDialog("analyze_reliability");
        return;
      case "analyze.scale.mds":
        openDialog("analyze_mds");
        return;
      case "analyze.np.one":
        openDialog("analyze_npar_one_sample");
        return;
      case "analyze.np.ind":
        openDialog("analyze_npar_independent");
        return;
      case "analyze.np.rel":
        openDialog("analyze_npar_related");
        return;
      case "analyze.mr.define":
        openDialog("analyze_mr_define");
        return;
      case "analyze.mr.freq":
        openDialog("analyze_mr_frequencies");
        return;
      case "analyze.mr.crosstabs":
        openDialog("analyze_mr_crosstabs");
        return;
      case "analyze.qc.control":
        openDialog("analyze_control_chart");
        return;
      case "analyze.qc.pareto":
        openDialog("analyze_pareto");
        return;

      // Menu Analyze (Stage 9: stat-glm)
      case "analyze.reg.linear":
        openDialog("analyze_linear_regression");
        return;
      case "analyze.reg.auto_linear":
        openDialog("analyze_auto_linear");
        return;
      case "analyze.reg.curve":
        openDialog("analyze_curve_estimation");
        return;
      case "analyze.reg.pls":
        openDialog("analyze_pls");
        return;
      case "analyze.reg.binary_log":
        openDialog("analyze_binary_logistic");
        return;
      case "analyze.reg.multi_log":
        openDialog("analyze_multinomial_logistic");
        return;
      case "analyze.reg.ordinal":
        openDialog("analyze_ordinal_regression");
        return;
      case "analyze.reg.probit":
        openDialog("analyze_probit");
        return;
      case "analyze.reg.nonlinear":
        openDialog("analyze_nonlinear");
        return;
      case "analyze.reg.weight":
        openDialog("analyze_weight_estimation");
        return;
      case "analyze.reg.2sls":
        openDialog("analyze_2sls");
        return;
      case "analyze.reg.quantile":
        openDialog("analyze_quantile_regression");
        return;
      case "analyze.glm.univariate":
        openDialog("analyze_glm_univariate");
        return;
      case "analyze.glm.multivariate":
        openDialog("analyze_glm_multivariate");
        return;
      case "analyze.glm.repeated":
        openDialog("analyze_glm_repeated");
        return;
      case "analyze.glm.varcomp":
        openDialog("analyze_varcomp");
        return;
      case "analyze.gzlm.gzlm":
        openDialog("analyze_gzlm");
        return;
      case "analyze.gzlm.gee":
        openDialog("analyze_gee");
        return;
      case "analyze.mixed.linear":
        openDialog("analyze_mixed_linear");
        return;
      case "analyze.mixed.generalized":
        openDialog("analyze_mixed_glmm");
        return;

      // Menu Analyze (Stage 10: stat-ml)
      case "analyze.dim.factor":
        openDialog("analyze_factor");
        return;
      case "analyze.dim.corresp":
        openDialog("analyze_correspondence");
        return;
      case "analyze.dim.optscale":
        openDialog("analyze_optimal_scaling");
        return;
      case "analyze.cls.twostep":
        openDialog("analyze_twostep_cluster");
        return;
      case "analyze.cls.kmeans":
        openDialog("analyze_kmeans_cluster");
        return;
      case "analyze.cls.hier":
        openDialog("analyze_hierarchical_cluster");
        return;
      case "analyze.cls.discrim":
        openDialog("analyze_discriminant");
        return;
      case "analyze.cls.knn":
        openDialog("analyze_knn");
        return;
      case "analyze.cls.roc":
        openDialog("analyze_roc");
        return;
      case "analyze.cls.tree":
        openDialog("analyze_decision_tree");
        return;
      case "analyze.nn.mlp":
        openDialog("analyze_mlp");
        return;
      case "analyze.nn.rbf":
        openDialog("analyze_rbf");
        return;

      // Menu Data & Analyze (Stage 11: stat-addons)
      case "data.orthogonal":
        openDialog("analyze_orthogonal_design");
        return;
      case "analyze.reports":
      case "analyze.tables.custom":
        openDialog("analyze_custom_tables");
        return;
      case "analyze.desc.turf":
      case "analyze.dm":
        openDialog("analyze_direct_marketing");
        return;
      case "analyze.bayesian":
        openDialog("analyze_bayesian");
        return;
      case "analyze.loglinear":
        openDialog("analyze_loglinear");
        return;
      case "analyze.np.bootstrap_exact":
        openDialog("analyze_bootstrap_exact");
        return;
      case "analyze.fc.traditional":
        openDialog("analyze_ts_modeler");
        return;
      case "analyze.fc.tcm":
        openDialog("analyze_ts_tcm");
        return;
      case "analyze.fc.seq":
        openDialog("analyze_ts_decompose");
        return;
      case "analyze.fc.acf":
        openDialog("analyze_ts_acf");
        return;
      case "analyze.fc.ccf":
        openDialog("analyze_ts_ccf");
        return;
      case "analyze.fc.spec":
        openDialog("analyze_ts_spectral");
        return;
      case "analyze.surv.life":
        openDialog("analyze_life_tables");
        return;
      case "analyze.surv.km":
        openDialog("analyze_kaplan_meier");
        return;
      case "analyze.surv.cox":
        openDialog("analyze_cox_regression");
        return;
      case "analyze.mva":
        openDialog("analyze_mva");
        return;
      case "analyze.mi":
        openDialog("analyze_mi");
        return;
      case "analyze.complex":
        openDialog("analyze_complex_samples");
        return;
      case "analyze.simulation":
        openDialog("analyze_simulation");
        return;
      case "analyze.roc":
        openDialog("analyze_roc");
        return;
      case "analyze.spatial":
        openDialog("analyze_geospatial");
        return;
      case "analyze.power":
        openDialog("analyze_power_analysis");
        return;
      case "analyze.meta.cont":
        openDialog("analyze_meta_continuous");
        return;
      case "analyze.meta.bin":
        openDialog("analyze_meta_binary");
        return;
      case "analyze.meta.precalc":
        openDialog("analyze_meta_precalculated");
        return;
      case "analyze.meta.reg":
        openDialog("analyze_meta_regression");
        return;

      // Menu Graphs, Utilities, Extensions & Help (Stage 12)
      case "graphs.chart_builder":
        openDialog("graphs_chart_builder");
        return;
      case "graphs.graphboard":
        openDialog("graphs_graphboard");
        return;
      case "graphs.compare_subgroups":
        openDialog("graphs_compare_subgroups");
        return;
      case "graphs.reg_plots":
        openDialog("graphs_reg_plots");
        return;
      case "graphs.legacy.bar":
        openDialog("graphs_legacy_bar");
        return;
      case "graphs.legacy.line":
        openDialog("graphs_legacy_line");
        return;
      case "graphs.legacy.area":
        openDialog("graphs_legacy_area");
        return;
      case "graphs.legacy.pie":
        openDialog("graphs_legacy_pie");
        return;
      case "graphs.legacy.highlow":
        openDialog("graphs_legacy_highlow");
        return;
      case "graphs.legacy.boxplot":
        openDialog("graphs_legacy_boxplot");
        return;
      case "graphs.legacy.errorbar":
        openDialog("graphs_legacy_errorbar");
        return;
      case "graphs.legacy.pyramid":
        openDialog("graphs_legacy_pyramid");
        return;
      case "graphs.legacy.scatter":
        openDialog("graphs_legacy_scatter");
        return;
      case "graphs.legacy.hist":
        openDialog("graphs_legacy_hist");
        return;
      case "utilities.variables":
        openDialog("utilities_variables");
        return;
      case "utilities.define_var_sets":
      case "utilities.use_var_sets":
        openDialog("utilities_var_sets");
        return;
      case "utilities.scoring":
        openDialog("utilities_scoring");
        return;
      case "extensions.hub":
        openDialog("extensions_hub");
        return;
      case "extensions.dialog_builder":
        openDialog("extensions_dialog_builder");
        return;
      case "help.docs":
        openDialog("help_docs");
        return;
      case "help.shortcuts":
        openDialog("help_shortcuts");
        return;
      case "help.engine_health":
        openDialog("help_engine_health");
        return;
      case "help.check_updates":
        openDialog("help_check_updates");
        return;
      case "help.licenses":
        openDialog("help_licenses");
        return;

      case "utilities.oms":
        setOmsModalOpen(true);
        return;
      case "utilities.production":
        setProductionModalOpen(true);
        return;
      case "extensions.python_r":
        setScriptBridgeModalOpen(true);
        return;

      case "window.open.data":
        void openWindow("data_editor");
        return;
      case "window.open.output":
        void openWindow("output_viewer");
        return;
      case "window.open.syntax":
        void openWindow("syntax_editor");
        return;

      case "help.about":
        setAboutOpen(true);
        return;

      default:
        break;
    }

    if (item.id.startsWith("recent:")) {
      const path = item.id.slice("recent:".length);
      void openFileFlow(path, "auto");
      return;
    }
    if (item.id.startsWith("win:")) {
      const label = item.id.slice("win:".length);
      void focusWindow(label);
      return;
    }
    if (item.id.startsWith("ds:")) {
      const dsId = item.id.slice("ds:".length);
      void setActiveDataset(dsId);
      void openWindow("data_editor");
    }
  };

  // Global keyboard shortcuts + Esc close + outside click close
  useEffect(() => {
    const onMouseDown = (e: MouseEvent) => {
      if (barRef.current && !barRef.current.contains(e.target as Node)) {
        setOpenMenuId(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpenMenuId(null);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && !e.altKey) {
        const k = e.key.toLowerCase();
        const target = e.target as HTMLElement | null;
        const inTextField =
          target != null &&
          (target.tagName === "INPUT" ||
            target.tagName === "TEXTAREA" ||
            target.isContentEditable);
        const syntaxAction = onSyntaxActionRef.current;
        const outputAction = onOutputActionRef.current;

        if (k === "n") {
          e.preventDefault();
          if (syntaxAction) syntaxAction("new");
          else if (outputAction) outputAction("new");
          else void newDataset();
        } else if (k === "o") {
          e.preventDefault();
          if (syntaxAction) syntaxAction("open");
          else if (outputAction) outputAction("open");
          else void openFileFlow(undefined, "auto");
        } else if (k === "s" && e.shiftKey) {
          e.preventDefault();
          if (syntaxAction) syntaxAction("save_as");
          else if (outputAction) outputAction("save_as");
          else void saveActiveFlow(true);
        } else if (k === "s") {
          e.preventDefault();
          if (syntaxAction) syntaxAction("save");
          else if (outputAction) outputAction("save");
          else void saveActiveFlow(false);
        } else if (k === "p") {
          e.preventDefault();
          if (syntaxAction) syntaxAction("print");
          else if (outputAction) outputAction("print");
          else window.print();
        } else if (k === "f") {
          if (syntaxAction) {
            e.preventDefault();
            syntaxAction("find");
          } else if (!outputAction) {
            e.preventDefault();
            openFindReplaceModal("find");
          }
        } else if (k === "h") {
          if (syntaxAction) {
            e.preventDefault();
            syntaxAction("replace");
          } else if (!outputAction) {
            e.preventDefault();
            openFindReplaceModal("replace");
          }
        } else if (k === "g") {
          if (syntaxAction) {
            e.preventDefault();
            syntaxAction("goto_line");
          } else if (!outputAction) {
            e.preventDefault();
            openGoToModal("case");
          }
        } else if (k === "t" && !syntaxAction && !outputAction) {
          e.preventDefault();
          toggleDataVariableTab();
        } else if (k === "z" && !inTextField) {
          if (syntaxAction) {
            // Let CodeMirror handle Undo/Redo natively
            return;
          }
          e.preventDefault();
          if (outputAction) {
            outputAction(e.shiftKey ? "redo" : "undo");
          } else if (e.shiftKey) {
            void redoEdit();
          } else {
            void undoEdit();
          }
        } else if (k === "y" && !inTextField) {
          if (syntaxAction) {
            return;
          }
          e.preventDefault();
          if (outputAction) {
            outputAction("redo");
          } else {
            void redoEdit();
          }
        }
      }
    };
    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [
    newDataset,
    openFileFlow,
    saveActiveFlow,
    openFindReplaceModal,
    openGoToModal,
    toggleDataVariableTab,
    undoEdit,
    redoEdit,
  ]);

  const effectiveCanUndo = onSyntaxAction
    ? true
    : onOutputAction
      ? Boolean(outputSnapshot?.can_undo)
      : canUndo;
  const effectiveCanRedo = onSyntaxAction
    ? true
    : onOutputAction
      ? Boolean(outputSnapshot?.can_redo)
      : canRedo;

  const isChecked = (key?: MenuItemDef["checkedKey"]): boolean => {
    switch (key) {
      case "show_status_bar":
        return uiPrefs.show_status_bar;
      case "show_toolbar":
        return uiPrefs.show_toolbar;
      case "show_gridlines":
        return uiPrefs.show_gridlines;
      case "show_value_labels":
        return uiPrefs.show_value_labels;
      case "theme_classic_light":
        return uiPrefs.theme === "classic_light";
      case "theme_modern_dark":
        return uiPrefs.theme === "modern_dark";
      case "output_classic_viewer":
        return uiPrefs.output_mode === "classic_viewer";
      case "output_workbook_mode":
        return uiPrefs.output_mode === "workbook_mode";
      case "tab_data_view":
        return activeTab === "data";
      case "tab_variable_view":
        return activeTab === "variable";
      default:
        return false;
    }
  };

  const resolveItems = (menu: TopMenuDef): MenuItemDef[] => {
    return menu.items.flatMap((item): MenuItemDef[] => {
      if (item.id === "edit.undo") {
        const label = onSyntaxAction || onOutputAction ? "Undo" : undoLabel ? `Undo: ${undoLabel}` : "Undo";
        return [{ ...item, label }];
      }
      if (item.id === "edit.redo") {
        const label = onSyntaxAction || onOutputAction ? "Redo" : redoLabel ? `Redo: ${redoLabel}` : "Redo";
        return [{ ...item, label }];
      }
      if (item.dynamicKind === "recent_files") {
        const children: MenuItemDef[] =
          recentFiles.length === 0
            ? [{ id: "file.recent.empty", label: "(No recently used data)", plannedStage: "Riwayat kosong" }]
            : recentFiles.map((rf, i) => ({
                id: `recent:${rf.path}`,
                label: `${i + 1}  ${rf.file_name}`,
                shortcut: rf.format.toUpperCase(),
              }));
        return [{ ...item, children }];
      }

      if (item.dynamicKind === "window_list") {
        const winEntries: MenuItemDef[] = openWindows.map((w) => ({
          id: `win:${w.label}`,
          label: w.title,
          checkedKey: undefined,
          shortcut: w.focused ? "Active" : undefined,
        }));
        const dsEntries: MenuItemDef[] = openDatasets.map((d) => ({
          id: `ds:${d.id}`,
          label: `Dataset: ${d.name} (${d.row_count}×${d.var_count})`,
          shortcut: activeDataset?.id === d.id ? "●" : undefined,
        }));
        return [...winEntries, { id: "window.sep.dyn", separator: true }, ...dsEntries];
      }

      return [item];
    });
  };

  return (
    <div
      ref={barRef}
      className="no-print relative z-40 flex h-8 shrink-0 items-center border-b px-1.5 text-[13px]"
      style={{
        backgroundColor: "var(--snv-chrome-bg)",
        borderColor: "var(--snv-border)",
        color: "var(--snv-text)",
      }}
    >
      {SPSS_MENU_SCHEMA.map((menu) => {
        const isOpen = openMenuId === menu.id;
        return (
          <div key={menu.id} className="relative">
            <button
              type="button"
              className="rounded-sm px-2.5 py-1 text-[13px] font-medium transition-colors"
              style={{
                backgroundColor: isOpen ? "var(--snv-chrome-active)" : "transparent",
                color: isOpen ? "var(--snv-accent-text)" : "var(--snv-text)",
              }}
              onClick={() => setOpenMenuId(isOpen ? null : menu.id)}
              onMouseEnter={() => {
                if (openMenuId && openMenuId !== menu.id) {
                  setOpenMenuId(menu.id);
                }
              }}
            >
              {menu.label}
            </button>
            {isOpen && (
              <DropdownPanel
                items={resolveItems(menu)}
                isChecked={isChecked}
                onSelect={executeItem}
                activeDatasetId={activeDataset?.id}
                openWindows={openWindows}
                canUndo={effectiveCanUndo}
                canRedo={effectiveCanRedo}
              />
            )}
          </div>
        );
      })}
    </div>
  );
};

interface DropdownPanelProps {
  items: MenuItemDef[];
  isChecked: (key?: MenuItemDef["checkedKey"]) => boolean;
  onSelect: (item: MenuItemDef) => void;
  activeDatasetId?: string;
  openWindows: { label: string; focused: boolean }[];
  canUndo: boolean;
  canRedo: boolean;
}

const DropdownPanel: React.FC<DropdownPanelProps> = ({
  items,
  isChecked,
  onSelect,
  activeDatasetId,
  openWindows,
  canUndo,
  canRedo,
}) => {
  const [hoveredSub, setHoveredSub] = useState<string | null>(null);

  return (
    <div
      className="absolute left-0 top-full z-50 mt-0.5 min-w-[250px] max-h-[82vh] overflow-visible rounded-sm border py-1"
      style={{
        backgroundColor: "var(--snv-surface)",
        borderColor: "var(--snv-border)",
        boxShadow: "var(--snv-menu-shadow)",
      }}
    >
      {items.map((item) => {
        if (item.separator) {
          return (
            <div
              key={item.id}
              className="my-1 border-t"
              style={{ borderColor: "var(--snv-border-subtle)" }}
            />
          );
        }

        const hasChildren = Boolean(item.children && item.children.length > 0);
        const checked =
          isChecked(item.checkedKey) ||
          (activeDatasetId !== undefined && item.id === `ds:${activeDatasetId}`) ||
          openWindows.some((w) => w.focused && item.id === `win:${w.label}`);

        const disabled =
          (item.id === "edit.undo" && !canUndo) ||
          (item.id === "edit.redo" && !canRedo);

        return (
          <div
            key={item.id}
            className="relative"
            onMouseEnter={() => setHoveredSub(hasChildren ? item.id : null)}
          >
            <button
              type="button"
              disabled={disabled}
              className="flex w-full items-center justify-between gap-4 px-2.5 py-1.5 text-left text-[13px] hover:bg-[var(--snv-chrome-active)] disabled:opacity-45 disabled:hover:bg-transparent"
              style={{ color: "var(--snv-text)" }}
              onClick={() => {
                if (!hasChildren && !disabled) {
                  onSelect(item);
                }
              }}
            >
              <span className="flex items-center gap-2 truncate">
                <span className="inline-flex w-4 shrink-0 items-center justify-center text-[var(--snv-accent-text)]">
                  {checked && <Check className="h-3.5 w-3.5" />}
                </span>
                <span className="truncate">{item.label}</span>
              </span>
              <span className="flex shrink-0 items-center gap-1 text-xs text-[var(--snv-text-subtle)]">
                {item.shortcut && <span>{item.shortcut}</span>}
                {hasChildren && <ChevronRight className="h-3.5 w-3.5" />}
              </span>
            </button>

            {hasChildren && hoveredSub === item.id && item.children && (
              <div
                className="absolute left-full top-0 z-50 -ml-0.5 min-w-[225px] rounded-sm border py-1"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                  boxShadow: "var(--snv-menu-shadow)",
                }}
              >
                {item.children.map((child) => {
                  if (child.separator) {
                    return (
                      <div
                        key={child.id}
                        className="my-1 border-t"
                        style={{ borderColor: "var(--snv-border-subtle)" }}
                      />
                    );
                  }
                  const hasGrand = Boolean(child.children && child.children.length > 0);
                  const childChecked = isChecked(child.checkedKey);
                  return (
                    <SubMenuItem
                      key={child.id}
                      item={child}
                      checked={childChecked}
                      hasChildren={hasGrand}
                      onSelect={onSelect}
                      isChecked={isChecked}
                    />
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
};

interface SubMenuItemProps {
  item: MenuItemDef;
  checked: boolean;
  hasChildren: boolean;
  onSelect: (item: MenuItemDef) => void;
  isChecked: (key?: MenuItemDef["checkedKey"]) => boolean;
}

const SubMenuItem: React.FC<SubMenuItemProps> = ({
  item,
  checked,
  hasChildren,
  onSelect,
  isChecked,
}) => {
  const [open, setOpen] = useState(false);

  return (
    <div
      className="relative"
      onMouseEnter={() => hasChildren && setOpen(true)}
      onMouseLeave={() => hasChildren && setOpen(false)}
    >
      <button
        type="button"
        className="flex w-full items-center justify-between gap-3 px-2 py-1 text-left text-[12px] hover:bg-[var(--snv-chrome-active)]"
        style={{ color: "var(--snv-text)" }}
        onClick={() => {
          if (!hasChildren) onSelect(item);
        }}
      >
        <span className="flex items-center gap-1.5 truncate">
          <span className="inline-flex w-3.5 shrink-0 items-center justify-center text-[var(--snv-accent)]">
            {checked && <Check className="h-3 w-3" />}
          </span>
          <span className="truncate">{item.label}</span>
        </span>
        <span className="flex shrink-0 items-center gap-1 text-[12.5px] text-[var(--snv-text-subtle)]">
          {item.shortcut && <span>{item.shortcut}</span>}
          {hasChildren && <ChevronRight className="h-3 w-3" />}
        </span>
      </button>

      {hasChildren && open && item.children && (
        <div
          className="absolute left-full top-0 z-50 -ml-0.5 min-w-[205px] rounded-sm border py-1"
          style={{
            backgroundColor: "var(--snv-surface)",
            borderColor: "var(--snv-border)",
            boxShadow: "var(--snv-menu-shadow)",
          }}
        >
          {item.children.map((g) =>
            g.separator ? (
              <div
                key={g.id}
                className="my-1 border-t"
                style={{ borderColor: "var(--snv-border-subtle)" }}
              />
            ) : (
              <button
                key={g.id}
                type="button"
                className="flex w-full items-center justify-between gap-3 px-2 py-1 text-left text-[12px] hover:bg-[var(--snv-chrome-active)]"
                style={{ color: "var(--snv-text)" }}
                onClick={() => onSelect(g)}
              >
                <span className="flex items-center gap-1.5 truncate">
                  <span className="inline-flex w-3.5 shrink-0 items-center justify-center text-[var(--snv-accent)]">
                    {isChecked(g.checkedKey) && <Check className="h-3 w-3" />}
                  </span>
                  <span className="truncate">{g.label}</span>
                </span>
                {g.shortcut && (
                  <span className="text-[12.5px] text-[var(--snv-text-subtle)]">{g.shortcut}</span>
                )}
              </button>
            ),
          )}
        </div>
      )}
    </div>
  );
};
