import { StreamLanguage, type StringStream } from "@codemirror/language";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import type { Completion, CompletionContext, CompletionResult } from "@codemirror/autocomplete";

const SPSS_COMMANDS = new Set([
  "DATA",
  "LIST",
  "FREE",
  "BEGIN",
  "END",
  "PROGRAM",
  "PYTHON",
  "PYTHON3",
  "R",
  "DATASET",
  "NAME",
  "ACTIVATE",
  "DECLARE",
  "COPY",
  "CLOSE",
  "EXECUTE",
  "EXEC",
  "TITLE",
  "SUBTITLE",
  "SET",
  "SEED",
  "TEMPORARY",
  "TEMP",
  "GET",
  "FILE",
  "SAVE",
  "OUTFILE",
  "TRANSLATE",
  "VARIABLE",
  "VAR",
  "VARIABLES",
  "VARS",
  "LABELS",
  "LAB",
  "VALUE",
  "VAL",
  "ADD",
  "MISSING",
  "MIS",
  "VALUES",
  "LEVEL",
  "ALIGNMENT",
  "ALIGN",
  "WIDTH",
  "FORMATS",
  "FORMAT",
  "RENAME",
  "DELETE",
  "MRSETS",
  "COMPUTE",
  "COMP",
  "IF",
  "RECODE",
  "INTO",
  "AUTORECODE",
  "COUNT",
  "SHIFT",
  "RMV",
  "RANK",
  "SORT",
  "CASES",
  "BY",
  "SPLIT",
  "WEIGHT",
  "USE",
  "ALL",
  "FILTER",
  "SELECT",
  "SAMPLE",
  "FROM",
  "AGGREGATE",
  "MATCH",
  "FILES",
  "TABLE",
  "VARSTOCASES",
  "CASESTOVARS",
  "FLIP",
  "OMS",
  "OMSEND",
  "FREQUENCIES",
  "FREQ",
  "DESCRIPTIVES",
  "DESC",
  "EXAMINE",
  "CROSSTABS",
  "MEANS",
  "T-TEST",
  "ONEWAY",
  "CORRELATIONS",
  "CORR",
  "NONPAR",
  "RELIABILITY",
  "REGRESSION",
  "LOGISTIC",
  "UNIANOVA",
  "GLM",
  "FACTOR",
  "CLUSTER",
  "QUICK",
  "NPAR",
  "TESTS",
  "KM",
  "COXREG",
  "TSMODEL",
  "META",
  "OFF",
  "ON",
  "LAYERED",
  "SEPARATE",
  "THRU",
  "LO",
  "LOWEST",
  "HI",
  "HIGHEST",
  "ELSE",
  "SYSMIS",
  "AND",
  "OR",
  "NOT",
  "EQ",
  "NE",
  "LT",
  "LE",
  "GT",
  "GE",
  "TO",
  "WITH",
]);

const SPSS_FUNCTIONS = new Set([
  "ABS",
  "SQRT",
  "LN",
  "LG10",
  "EXP",
  "MOD",
  "RND",
  "TRUNC",
  "SIN",
  "COS",
  "TAN",
  "ARSIN",
  "ARTAN",
  "SUM",
  "MEAN",
  "SD",
  "VARIANCE",
  "MIN",
  "MAX",
  "MEDIAN",
  "CFVAR",
  "NMISS",
  "NVALID",
  "ANY",
  "RANGE",
  "LOWER",
  "UPCASE",
  "UPPER",
  "LENGTH",
  "SUBSTR",
  "CONCAT",
  "LTRIM",
  "RTRIM",
  "TRIM",
  "REPLACE",
  "LPAD",
  "RPAD",
  "NUMBER",
  "STRING",
  "UNIFORM",
  "NORMAL",
  "DATEDIFF",
  "SMEAN",
  "LINT",
  "TREND",
  "NU",
  "NUMISS",
  "PGT",
  "PLT",
  "PIN",
  "FIRST",
  "LAST",
]);

interface SpssStreamState {
  inBlockComment: boolean;
  inRawBlock: "data" | "program" | null;
}

/**
 * CodeMirror 6 StreamLanguage tokenizer for IBM SPSS Statistics `.sps` syntax.
 */
export const spssLanguage = StreamLanguage.define<SpssStreamState>({
  startState: () => ({
    inBlockComment: false,
    inRawBlock: null,
  }),

  token(stream: StringStream, state: SpssStreamState): string | null {
    // Handle raw BEGIN DATA / BEGIN PROGRAM blocks
    if (state.inRawBlock !== null) {
      if (stream.sol()) {
        const rest = stream.string.trim().toUpperCase();
        if (
          (state.inRawBlock === "data" && rest.startsWith("END DATA")) ||
          (state.inRawBlock === "program" && rest.startsWith("END PROGRAM"))
        ) {
          state.inRawBlock = null;
          stream.skipToEnd();
          return "keyword";
        }
      }
      stream.skipToEnd();
      return state.inRawBlock === "program" ? "meta" : "number";
    }

    // Inside /* ... */ block comment
    if (state.inBlockComment) {
      while (!stream.eol()) {
        if (stream.match("*/")) {
          state.inBlockComment = false;
          break;
        }
        stream.next();
      }
      return "comment";
    }

    if (stream.eatSpace()) return null;

    // Start-of-line `* ...` or `COMMENT ...`
    if (stream.sol() || stream.string.slice(0, stream.pos).trim() === "") {
      if (stream.peek() === "*") {
        stream.skipToEnd();
        return "comment";
      }
      const rem = stream.string.slice(stream.pos).trim().toUpperCase();
      if (rem.startsWith("COMMENT ") || rem === "COMMENT.") {
        stream.skipToEnd();
        return "comment";
      }
      if (rem.startsWith("BEGIN DATA")) {
        state.inRawBlock = "data";
        stream.skipToEnd();
        return "keyword";
      }
      if (rem.startsWith("BEGIN PROGRAM")) {
        state.inRawBlock = "program";
        stream.skipToEnd();
        return "keyword";
      }
    }

    // Block comment start
    if (stream.match("/*")) {
      state.inBlockComment = true;
      while (!stream.eol()) {
        if (stream.match("*/")) {
          state.inBlockComment = false;
          break;
        }
        stream.next();
      }
      return "comment";
    }

    // Single or double quoted strings
    const ch = stream.peek();
    if (ch === "'" || ch === '"') {
      const q = stream.next();
      while (!stream.eol()) {
        if (stream.next() === q) {
          if (stream.peek() === q) {
            stream.next();
          } else {
            break;
          }
        }
      }
      return "string";
    }

    // Subcommand `/NAME`
    if (ch === "/") {
      stream.next();
      if (stream.match(/^[A-Za-z_][A-Za-z0-9_.]*/)) {
        return "attributeName";
      }
      return "operator";
    }

    // Numbers
    if (stream.match(/^(?:\d+\.\d+|\d+|\.\d+)(?:[eE][+-]?\d+)?/)) {
      return "number";
    }

    // Identifiers, functions, and keywords
    if (stream.match(/^[@$#A-Za-z_][A-Za-z0-9_.$#@]*/)) {
      const word = stream.current();
      const upper = word.toUpperCase();
      const base = upper.split(".")[0] ?? upper;
      if (SPSS_COMMANDS.has(upper)) return "keyword";
      if (
        SPSS_FUNCTIONS.has(base) ||
        upper.startsWith("RV.") ||
        upper.startsWith("CHAR.") ||
        upper.startsWith("XDATE.")
      ) {
        return "function";
      }
      return "variableName";
    }

    // Operators & punctuation
    if (stream.match(/^\*\*|<=|>=|<>|~=|!=|[=<>+\-*&|~(),.]/)) {
      return "operator";
    }

    stream.next();
    return null;
  },
});

export const spssLightHighlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: t.keyword, color: "#0F4C81", fontWeight: "700" },
    { tag: t.attributeName, color: "#7C3AED", fontWeight: "600" },
    { tag: t.function(t.variableName), color: "#0F766E", fontWeight: "600" },
    { tag: t.string, color: "#B45309" },
    { tag: t.number, color: "#0369A1" },
    { tag: t.comment, color: "#64748B", fontStyle: "italic" },
    { tag: t.operator, color: "#334155" },
    { tag: t.meta, color: "#4338CA" },
  ]),
);

export const spssDarkHighlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: t.keyword, color: "#60A5FA", fontWeight: "700" },
    { tag: t.attributeName, color: "#C084FC", fontWeight: "600" },
    { tag: t.function(t.variableName), color: "#2DD4BF", fontWeight: "600" },
    { tag: t.string, color: "#FBBF24" },
    { tag: t.number, color: "#38BDF8" },
    { tag: t.comment, color: "#94A3B8", fontStyle: "italic" },
    { tag: t.operator, color: "#CBD5E1" },
    { tag: t.meta, color: "#A5B4FC" },
  ]),
);

const COMMAND_COMPLETIONS: Completion[] = [
  { label: "COMPUTE", type: "keyword", info: "COMPUTE target = expression." },
  { label: "IF", type: "keyword", info: "IF (condition) target = expression." },
  { label: "RECODE", type: "keyword", info: "RECODE var (old=new) [INTO newvar]." },
  { label: "AUTORECODE", type: "keyword", info: "AUTORECODE VARIABLES=v /INTO v_num." },
  { label: "COUNT", type: "keyword", info: "COUNT target = v1 v2 (values)." },
  { label: "SHIFT VALUES", type: "keyword", info: "SHIFT VALUES VARIABLE=v RESULT=v_lag LAG=1." },
  { label: "RMV", type: "keyword", info: "RMV newvar = SMEAN(var)." },
  { label: "RANK", type: "keyword", info: "RANK VARIABLES=v (A) /RANK /NTILES(4)." },
  { label: "SORT CASES", type: "keyword", info: "SORT CASES BY var (A)." },
  { label: "SORT VARIABLES", type: "keyword", info: "SORT VARIABLES BY NAME (A)." },
  { label: "SPLIT FILE", type: "keyword", info: "SPLIT FILE LAYERED BY grp | OFF." },
  { label: "SELECT IF", type: "keyword", info: "SELECT IF (condition)." },
  { label: "FILTER", type: "keyword", info: "FILTER BY var | OFF." },
  { label: "USE ALL", type: "keyword", info: "USE ALL." },
  { label: "WEIGHT", type: "keyword", info: "WEIGHT BY var | OFF." },
  { label: "SAMPLE", type: "keyword", info: "SAMPLE 0.5. | SAMPLE 10 FROM 50." },
  { label: "AGGREGATE", type: "keyword", info: "AGGREGATE /OUTFILE=* MODE=ADDVARIABLES /BREAK=g /m=MEAN(x)." },
  { label: "ADD FILES", type: "keyword", info: "ADD FILES /FILE=* /FILE='other'." },
  { label: "MATCH FILES", type: "keyword", info: "MATCH FILES /FILE=* /TABLE='lookup' /BY id." },
  { label: "VARSTOCASES", type: "keyword", info: "VARSTOCASES /MAKE y FROM y1 y2 /INDEX=t." },
  { label: "CASESTOVARS", type: "keyword", info: "CASESTOVARS /ID=id /INDEX=t." },
  { label: "FLIP", type: "keyword", info: "FLIP /VARIABLES=v1 v2." },
  { label: "OMS", type: "keyword", info: "OMS /SELECT TABLES /DESTINATION FORMAT=DOCX OUTFILE='out.docx'." },
  { label: "OMSEND", type: "keyword", info: "OMSEND. (Flush all active OMS rules to disk)" },
  { label: "DATA LIST FREE", type: "keyword", info: "DATA LIST FREE / id x y.\nBEGIN DATA.\n...\nEND DATA." },
  { label: "DATASET NAME", type: "keyword", info: "DATASET NAME MyData." },
  { label: "DATASET ACTIVATE", type: "keyword", info: "DATASET ACTIVATE MyData." },
  { label: "DATASET COPY", type: "keyword", info: "DATASET COPY Backup." },
  { label: "DATASET CLOSE", type: "keyword", info: "DATASET CLOSE name | ALL." },
  { label: "GET FILE", type: "keyword", info: "GET FILE='data.sav'." },
  { label: "SAVE OUTFILE", type: "keyword", info: "SAVE OUTFILE='data.sav' /COMPRESSED." },
  { label: "SAVE TRANSLATE", type: "keyword", info: "SAVE TRANSLATE /OUTFILE='out.xlsx' /TYPE=XLSX /FIELDNAMES." },
  { label: "VARIABLE LABELS", type: "keyword", info: "VARIABLE LABELS var 'Description'." },
  { label: "VALUE LABELS", type: "keyword", info: "VALUE LABELS var 1 'Yes' 2 'No'." },
  { label: "MISSING VALUES", type: "keyword", info: "MISSING VALUES var (99, -9)." },
  { label: "VARIABLE LEVEL", type: "keyword", info: "VARIABLE LEVEL var (SCALE|ORDINAL|NOMINAL)." },
  { label: "FORMATS", type: "keyword", info: "FORMATS var (F8.2)." },
  { label: "RENAME VARIABLES", type: "keyword", info: "RENAME VARIABLES (old = new)." },
  { label: "DELETE VARIABLES", type: "keyword", info: "DELETE VARIABLES v1 v2." },
  { label: "EXECUTE", type: "keyword", info: "EXECUTE." },
  { label: "TITLE", type: "keyword", info: "TITLE 'Report Heading'." },
  { label: "SET SEED", type: "keyword", info: "SET SEED=12345." },
  { label: "BEGIN PROGRAM PYTHON3.", type: "keyword", info: "Run embedded Python 3 block with statnova helper." },
  { label: "BEGIN PROGRAM R.", type: "keyword", info: "Run embedded R block with statnova helper." },
  { label: "DESCRIPTIVES", type: "keyword", info: "DESCRIPTIVES VARIABLES=v1 v2 /STATISTICS=MEAN STDDEV." },
  { label: "FREQUENCIES", type: "keyword", info: "FREQUENCIES VARIABLES=v1." },
  { label: "MEAN()", type: "function", apply: "MEAN(", info: "Row-wise mean (supports MEAN.k)" },
  { label: "SUM()", type: "function", apply: "SUM(", info: "Row-wise sum (supports SUM.k)" },
  { label: "SD()", type: "function", apply: "SD(", info: "Row-wise standard deviation" },
  { label: "SYSMIS()", type: "function", apply: "SYSMIS(", info: "True if system-missing" },
  { label: "MISSING()", type: "function", apply: "MISSING(", info: "True if system- or user-missing" },
  { label: "RV.NORMAL()", type: "function", apply: "RV.NORMAL(", info: "Normal random variate(mean, sd)" },
  { label: "RV.UNIFORM()", type: "function", apply: "RV.UNIFORM(", info: "Uniform random variate(min, max)" },
  { label: "CHAR.SUBSTR()", type: "function", apply: "CHAR.SUBSTR(", info: "1-based substring(str, start, len)" },
];

/**
 * Builds a CodeMirror 6 completion source merging SPSS keywords/functions with
 * live active-dataset variable names.
 */
export function createSpssCompletionSource(getVariableNames: () => string[]) {
  return (context: CompletionContext): CompletionResult | null => {
    const word = context.matchBefore(/[A-Za-z_@$#][A-Za-z0-9_.$#@]*/);
    if (!word || (word.from === word.to && !context.explicit)) return null;

    const varCompletions: Completion[] = getVariableNames().map((v) => ({
      label: v,
      type: "variable",
      info: "Active dataset variable",
      boost: 2,
    }));

    return {
      from: word.from,
      options: [...varCompletions, ...COMMAND_COMPLETIONS],
      validFor: /^[A-Za-z0-9_.$#@]*$/,
    };
  };
}
