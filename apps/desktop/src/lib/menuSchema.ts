export interface MenuItemDef {
  id: string;
  label?: string;
  shortcut?: string;
  separator?: boolean;
  /** Roadmap stage hint shown in toast for upcoming modules (Stage 4–12). */
  plannedStage?: string;
  /** Whether checked state is resolved dynamically by the renderer. */
  checkedKey?:
    | "show_status_bar"
    | "show_toolbar"
    | "show_gridlines"
    | "show_value_labels"
    | "theme_classic_light"
    | "theme_modern_dark"
    | "output_classic_viewer"
    | "output_workbook_mode"
    | "tab_data_view"
    | "tab_variable_view";
  /** Dynamic submenu marker (Recently Used Data, Open Windows/Datasets). */
  dynamicKind?: "recent_files" | "window_list";
  children?: MenuItemDef[];
}

export interface TopMenuDef {
  id: string;
  label: string;
  items: MenuItemDef[];
}

const sep = (id: string): MenuItemDef => ({ id, separator: true });

const planned = (id: string, label: string, stage: string, shortcut?: string): MenuItemDef => ({
  id,
  label,
  shortcut,
  plannedStage: stage,
});

export const SPSS_MENU_SCHEMA: TopMenuDef[] = [
  {
    id: "file",
    label: "File",
    items: [
      {
        id: "file.new",
        label: "New",
        children: [
          { id: "file.new.data", label: "Data", shortcut: "Ctrl+N" },
          { id: "file.new.syntax", label: "Syntax" },
          { id: "file.new.output", label: "Output" },
        ],
      },
      {
        id: "file.open",
        label: "Open",
        children: [
          { id: "file.open.data", label: "Data...", shortcut: "Ctrl+O" },
          { id: "file.open.syntax", label: "Syntax..." },
          { id: "file.open.output", label: "Output..." },
        ],
      },
      {
        id: "file.import",
        label: "Import Data",
        children: [
          { id: "file.import.excel", label: "Excel..." },
          { id: "file.import.csv", label: "CSV Data..." },
          { id: "file.import.text", label: "Text Data..." },
          sep("file.import.sep1"),
          { id: "file.import.sas", label: "SAS..." },
          { id: "file.import.stata", label: "Stata..." },
          { id: "file.import.parquet_json", label: "Parquet / JSON..." },
          sep("file.import.sep2"),
          {
            id: "file.import.database",
            label: "Database",
            children: [planned("file.import.database.query", "New Query...", "Tahap 4 (Database Wizard UI)")],
          },
        ],
      },
      sep("file.sep1"),
      { id: "file.save", label: "Save", shortcut: "Ctrl+S" },
      { id: "file.save_as", label: "Save As...", shortcut: "Ctrl+Shift+S" },
      {
        id: "file.export",
        label: "Export",
        children: [
          { id: "file.export.xlsx", label: "Excel (.xlsx)..." },
          { id: "file.export.csv", label: "CSV (.csv)..." },
          { id: "file.export.sav", label: "SPSS (.sav / .zsav)..." },
          { id: "file.export.snv", label: "StatNova Project (.snv)..." },
          { id: "file.export.dta", label: "Stata (.dta)..." },
        ],
      },
      sep("file.sep2"),
      {
        id: "file.recent",
        label: "Recently Used Data",
        dynamicKind: "recent_files",
        children: [{ id: "file.recent.empty", label: "(No recent files)" }],
      },
      sep("file.sep3"),
      { id: "file.exit", label: "Exit", shortcut: "Alt+F4" },
    ],
  },
  {
    id: "edit",
    label: "Edit",
    items: [
      { id: "edit.undo", label: "Undo", shortcut: "Ctrl+Z" },
      { id: "edit.redo", label: "Redo", shortcut: "Ctrl+Y" },
      sep("edit.sep1"),
      { id: "edit.cut", label: "Cut", shortcut: "Ctrl+X" },
      { id: "edit.copy", label: "Copy", shortcut: "Ctrl+C" },
      { id: "edit.paste", label: "Paste", shortcut: "Ctrl+V" },
      { id: "edit.clear", label: "Clear", shortcut: "Del" },
      sep("edit.sep2"),
      { id: "edit.insert_var", label: "Insert Variable" },
      { id: "edit.insert_cases", label: "Insert Cases" },
      sep("edit.sep3"),
      { id: "edit.find", label: "Find...", shortcut: "Ctrl+F" },
      { id: "edit.replace", label: "Replace...", shortcut: "Ctrl+H" },
      { id: "edit.goto_case", label: "Go to Case...", shortcut: "Ctrl+G" },
      { id: "edit.goto_var", label: "Go to Variable..." },
      sep("edit.sep4"),
      planned("edit.options", "Options...", "Tahap 5"),
    ],
  },
  {
    id: "view",
    label: "View",
    items: [
      { id: "view.status_bar", label: "Status Bar", checkedKey: "show_status_bar" },
      { id: "view.toolbars", label: "Toolbars", checkedKey: "show_toolbar" },
      sep("view.sep1"),
      { id: "view.gridlines", label: "Grid Lines", checkedKey: "show_gridlines" },
      { id: "view.value_labels", label: "Value Labels", checkedKey: "show_value_labels" },
      sep("view.sep2"),
      {
        id: "view.theme",
        label: "Theme",
        children: [
          { id: "view.theme.classic_light", label: "Classic Light", checkedKey: "theme_classic_light" },
          { id: "view.theme.modern_dark", label: "Modern Dark", checkedKey: "theme_modern_dark" },
        ],
      },
      {
        id: "view.output_mode",
        label: "Output Mode",
        children: [
          {
            id: "view.output_mode.classic",
            label: "Classic Viewer",
            checkedKey: "output_classic_viewer",
          },
          {
            id: "view.output_mode.workbook",
            label: "Workbook Mode",
            checkedKey: "output_workbook_mode",
          },
        ],
      },
      {
        id: "view.variables",
        label: "Variables",
        children: [
          { id: "view.variables.data", label: "Data View", checkedKey: "tab_data_view" },
          { id: "view.variables.variable", label: "Variable View", checkedKey: "tab_variable_view" },
        ],
      },
    ],
  },
  {
    id: "data",
    label: "Data",
    items: [
      planned("data.define_props", "Define Variable Properties...", "Tahap 6"),
      planned("data.set_measurement", "Set Measurement Level for Unknown", "Tahap 6"),
      planned("data.copy_props", "Copy Data Properties...", "Tahap 6"),
      planned("data.define_dates", "Define Dates and Times...", "Tahap 6"),
      { id: "data.define_mrsets", label: "Define Multiple Response Sets..." },
      sep("data.sep1"),
      {
        id: "data.validation",
        label: "Validation",
        children: [
          { id: "data.validation.validate", label: "Validate Data..." },
          { id: "data.validation.rules", label: "Define Rules..." },
        ],
      },
      { id: "data.duplicates", label: "Identify Duplicate Cases..." },
      { id: "data.unusual", label: "Identify Unusual Cases..." },
      sep("data.sep2"),
      { id: "data.sort_cases", label: "Sort Cases..." },
      { id: "data.sort_vars", label: "Sort Variables..." },
      { id: "data.transpose", label: "Transpose..." },
      {
        id: "data.merge",
        label: "Merge Files",
        children: [
          { id: "data.merge.add_cases", label: "Add Cases..." },
          { id: "data.merge.add_vars", label: "Add Variables..." },
        ],
      },
      { id: "data.restructure", label: "Restructure..." },
      { id: "data.aggregate", label: "Aggregate..." },
      { id: "data.orthogonal", label: "Orthogonal Design..." },
      sep("data.sep3"),
      { id: "data.split_file", label: "Split File..." },
      { id: "data.select_cases", label: "Select Cases..." },
      { id: "data.weight_cases", label: "Weight Cases..." },
    ],
  },
  {
    id: "transform",
    label: "Transform",
    items: [
      { id: "transform.compute", label: "Compute Variable..." },
      { id: "transform.count", label: "Count Values within Cases..." },
      { id: "transform.shift", label: "Shift Values..." },
      sep("transform.sep1"),
      { id: "transform.recode_same", label: "Recode into Same Variables..." },
      { id: "transform.recode_diff", label: "Recode into Different Variables..." },
      { id: "transform.auto_recode", label: "Automatic Recode..." },
      { id: "transform.dummy", label: "Create Dummy Variables..." },
      sep("transform.sep2"),
      { id: "transform.visual_bin", label: "Visual Binning..." },
      { id: "transform.optimal_bin", label: "Optimal Binning..." },
      {
        id: "transform.adp",
        label: "Prepare Data for Modeling",
        children: [
          { id: "transform.adp.auto", label: "Automatic..." },
          { id: "transform.adp.interactive", label: "Interactive..." },
        ],
      },
      { id: "transform.rank", label: "Rank Cases..." },
      sep("transform.sep3"),
      planned("transform.date_wizard", "Date and Time Wizard...", "Tahap 6"),
      planned("transform.time_series", "Create Time Series...", "Tahap 11"),
      { id: "transform.replace_missing", label: "Replace Missing Values..." },
      planned("transform.rng", "Random Number Generators...", "Tahap 6"),
    ],
  },
  {
    id: "analyze",
    label: "Analyze",
    items: [
      { id: "analyze.reports", label: "Reports (Custom Tables)..." },
      {
        id: "analyze.descriptives",
        label: "Descriptive Statistics",
        children: [
          { id: "analyze.desc.freq", label: "Frequencies..." },
          { id: "analyze.desc.desc", label: "Descriptives..." },
          { id: "analyze.desc.explore", label: "Explore..." },
          { id: "analyze.desc.crosstabs", label: "Crosstabs..." },
          { id: "analyze.desc.turf", label: "TURF / Direct Marketing..." },
          { id: "analyze.desc.ratio", label: "Ratio..." },
          { id: "analyze.desc.pp", label: "P-P Plots..." },
          { id: "analyze.desc.qq", label: "Q-Q Plots..." },
        ],
      },
      { id: "analyze.bayesian", label: "Bayesian Statistics..." },
      {
        id: "analyze.tables",
        label: "Tables",
        children: [{ id: "analyze.tables.custom", label: "Custom Tables..." }],
      },
      {
        id: "analyze.compare_means",
        label: "Compare Means and Proportions",
        children: [
          { id: "analyze.cm.means", label: "Means..." },
          { id: "analyze.cm.one_t", label: "One-Sample T Test..." },
          { id: "analyze.cm.ind_t", label: "Independent-Samples T Test..." },
          { id: "analyze.cm.paired_t", label: "Paired-Samples T Test..." },
          { id: "analyze.cm.anova", label: "One-Way ANOVA..." },
        ],
      },
      {
        id: "analyze.glm",
        label: "General Linear Model",
        children: [
          { id: "analyze.glm.univariate", label: "Univariate..." },
          { id: "analyze.glm.multivariate", label: "Multivariate..." },
          { id: "analyze.glm.repeated", label: "Repeated Measures..." },
          { id: "analyze.glm.varcomp", label: "Variance Components..." },
        ],
      },
      {
        id: "analyze.gzlm",
        label: "Generalized Linear Models",
        children: [
          { id: "analyze.gzlm.gzlm", label: "Generalized Linear Models..." },
          { id: "analyze.gzlm.gee", label: "Generalized Estimating Equations..." },
        ],
      },
      {
        id: "analyze.mixed",
        label: "Mixed Models",
        children: [
          { id: "analyze.mixed.linear", label: "Linear..." },
          { id: "analyze.mixed.generalized", label: "Generalized Linear..." },
        ],
      },
      {
        id: "analyze.correlate",
        label: "Correlate",
        children: [
          { id: "analyze.corr.bivariate", label: "Bivariate..." },
          { id: "analyze.corr.partial", label: "Partial..." },
          { id: "analyze.corr.distances", label: "Distances..." },
        ],
      },
      {
        id: "analyze.regression",
        label: "Regression",
        children: [
          { id: "analyze.reg.auto_linear", label: "Automatic Linear Modeling..." },
          { id: "analyze.reg.linear", label: "Linear..." },
          { id: "analyze.reg.curve", label: "Curve Estimation..." },
          { id: "analyze.reg.pls", label: "Partial Least Squares..." },
          { id: "analyze.reg.binary_log", label: "Binary Logistic..." },
          { id: "analyze.reg.multi_log", label: "Multinomial Logistic..." },
          { id: "analyze.reg.ordinal", label: "Ordinal..." },
          { id: "analyze.reg.probit", label: "Probit..." },
          { id: "analyze.reg.nonlinear", label: "Nonlinear..." },
          { id: "analyze.reg.weight", label: "Weight Estimation..." },
          { id: "analyze.reg.2sls", label: "2-Stage Least Squares..." },
          { id: "analyze.reg.quantile", label: "Quantile Regression..." },
        ],
      },
      { id: "analyze.loglinear", label: "Loglinear..." },
      {
        id: "analyze.neural",
        label: "Neural Networks",
        children: [
          { id: "analyze.nn.mlp", label: "Multilayer Perceptron..." },
          { id: "analyze.nn.rbf", label: "Radial Basis Function..." },
        ],
      },
      {
        id: "analyze.classify",
        label: "Classify",
        children: [
          { id: "analyze.cls.twostep", label: "TwoStep Cluster..." },
          { id: "analyze.cls.kmeans", label: "K-Means Cluster..." },
          { id: "analyze.cls.hier", label: "Hierarchical Cluster..." },
          { id: "analyze.cls.tree", label: "Tree..." },
          { id: "analyze.cls.discrim", label: "Discriminant..." },
          { id: "analyze.cls.knn", label: "Nearest Neighbor..." },
          { id: "analyze.cls.roc", label: "ROC Analysis..." },
        ],
      },
      {
        id: "analyze.dimred",
        label: "Dimension Reduction",
        children: [
          { id: "analyze.dim.factor", label: "Factor..." },
          { id: "analyze.dim.corresp", label: "Correspondence Analysis..." },
          { id: "analyze.dim.optscale", label: "Optimal Scaling..." },
        ],
      },
      {
        id: "analyze.scale",
        label: "Scale",
        children: [
          { id: "analyze.scale.reliability", label: "Reliability Analysis..." },
          { id: "analyze.scale.mds", label: "Multidimensional Scaling..." },
        ],
      },
      {
        id: "analyze.nonparam",
        label: "Nonparametric Tests",
        children: [
          { id: "analyze.np.one", label: "One Sample..." },
          { id: "analyze.np.ind", label: "Independent Samples..." },
          { id: "analyze.np.rel", label: "Related Samples..." },
          sep("analyze.np.sep1"),
          { id: "analyze.np.bootstrap_exact", label: "Bootstrap & Exact Tests..." },
        ],
      },
      {
        id: "analyze.forecasting",
        label: "Forecasting",
        children: [
          { id: "analyze.fc.traditional", label: "Create Traditional Models (ARIMA)..." },
          { id: "analyze.fc.tcm", label: "Create Temporal Causal Models..." },
          { id: "analyze.fc.seq", label: "Seasonal Decomposition..." },
          { id: "analyze.fc.acf", label: "Autocorrelations..." },
          { id: "analyze.fc.ccf", label: "Cross-Correlations..." },
          { id: "analyze.fc.spec", label: "Spectral Analysis..." },
        ],
      },
      {
        id: "analyze.survival",
        label: "Survival",
        children: [
          { id: "analyze.surv.life", label: "Life Tables..." },
          { id: "analyze.surv.km", label: "Kaplan-Meier..." },
          { id: "analyze.surv.cox", label: "Cox Regression..." },
        ],
      },
      {
        id: "analyze.mr",
        label: "Multiple Response",
        children: [
          { id: "analyze.mr.define", label: "Define Variable Sets..." },
          { id: "analyze.mr.freq", label: "Frequencies..." },
          { id: "analyze.mr.crosstabs", label: "Crosstabs..." },
        ],
      },
      { id: "analyze.mva", label: "Missing Value Analysis..." },
      { id: "analyze.mi", label: "Multiple Imputation..." },
      { id: "analyze.complex", label: "Complex Samples..." },
      { id: "analyze.simulation", label: "Simulation..." },
      {
        id: "analyze.qc",
        label: "Quality Control",
        children: [
          { id: "analyze.qc.control", label: "Control Charts..." },
          { id: "analyze.qc.pareto", label: "Pareto Charts..." },
        ],
      },
      { id: "analyze.roc", label: "ROC Analysis..." },
      { id: "analyze.spatial", label: "Spatial and Temporal Modeling..." },
      { id: "analyze.dm", label: "Direct Marketing & Conjoint..." },
      { id: "analyze.power", label: "Power Analysis..." },
      {
        id: "analyze.meta",
        label: "Meta-Analysis",
        children: [
          { id: "analyze.meta.cont", label: "Continuous Outcomes..." },
          { id: "analyze.meta.bin", label: "Binary Outcomes..." },
          { id: "analyze.meta.precalc", label: "Pre-Calculated Effect Sizes..." },
          { id: "analyze.meta.reg", label: "Meta-Regression..." },
        ],
      },
    ],
  },
  {
    id: "graphs",
    label: "Graphs",
    items: [
      { id: "graphs.chart_builder", label: "Chart Builder..." },
      { id: "graphs.graphboard", label: "Graphboard Template Chooser..." },
      { id: "graphs.compare_subgroups", label: "Compare Subgroups..." },
      { id: "graphs.reg_plots", label: "Regression Variable Plots..." },
      sep("graphs.sep1"),
      {
        id: "graphs.legacy",
        label: "Legacy Dialogs",
        children: [
          { id: "graphs.legacy.bar", label: "Bar..." },
          { id: "graphs.legacy.line", label: "Line..." },
          { id: "graphs.legacy.area", label: "Area..." },
          { id: "graphs.legacy.pie", label: "Pie..." },
          { id: "graphs.legacy.highlow", label: "High-Low..." },
          { id: "graphs.legacy.boxplot", label: "Boxplot..." },
          { id: "graphs.legacy.errorbar", label: "Error Bar..." },
          { id: "graphs.legacy.pyramid", label: "Population Pyramid..." },
          { id: "graphs.legacy.scatter", label: "Scatter/Dot..." },
          { id: "graphs.legacy.hist", label: "Histogram..." },
        ],
      },
    ],
  },
  {
    id: "utilities",
    label: "Utilities",
    items: [
      { id: "utilities.variables", label: "Variables..." },
      { id: "utilities.oms", label: "OMS Control Panel..." },
      { id: "utilities.scoring", label: "Scoring Wizard..." },
      { id: "utilities.production", label: "Production Facility..." },
      sep("utilities.sep1"),
      { id: "utilities.define_var_sets", label: "Define Variable Sets..." },
      { id: "utilities.use_var_sets", label: "Use Variable Sets..." },
    ],
  },
  {
    id: "extensions",
    label: "Extensions",
    items: [
      { id: "extensions.hub", label: "Extension Hub..." },
      { id: "extensions.dialog_builder", label: "Custom Dialog Builder..." },
      { id: "extensions.python_r", label: "Python / R Integration Settings..." },
    ],
  },
  {
    id: "window",
    label: "Window",
    items: [
      { id: "window.open.data", label: "Open Data Editor" },
      { id: "window.open.output", label: "Open Output Viewer" },
      { id: "window.open.syntax", label: "Open Syntax Editor" },
      sep("window.sep1"),
      { id: "window.dynamic_list", label: "Open Windows & Datasets", dynamicKind: "window_list" },
    ],
  },
  {
    id: "help",
    label: "Help",
    items: [
      { id: "help.docs", label: "Documentation" },
      { id: "help.shortcuts", label: "Keyboard Shortcuts" },
      { id: "help.engine_health", label: "Check Engine Health" },
      { id: "help.check_updates", label: "Check for Updates..." },
      { id: "help.licenses", label: "Open-Source Licenses" },
      sep("help.sep1"),
      { id: "help.about", label: "About StatNova..." },
    ],
  },
];
