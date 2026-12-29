import React, { useCallback, useEffect, useRef, useState } from "react";
import { EditorState, Compartment } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, highlightActiveLine, highlightActiveLineGutter } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { autocompletion, completionKeymap } from "@codemirror/autocomplete";
import { linter, lintGutter, type Diagnostic } from "@codemirror/lint";
import {
  AlertCircle,
  CheckCircle2,
  FileOutput,
  FilePlus2,
  FolderOpen,
  Info,
  ListTree,
  MessageSquare,
  Play,
  PlaySquare,
  Save,
  SaveAll,
  StepForward,
  Table2,
  Trash2,
  Wand2,
} from "lucide-react";
import { AboutModal } from "../components/AboutModal";
import { MenuBar } from "../components/MenuBar";
import { OpenFileModal } from "../components/OpenFileModal";
import { ProductionFacilityModal } from "../components/dialogs/ProductionFacilityModal";
import { ScriptBridgeSettingsModal } from "../components/dialogs/ScriptBridgeSettingsModal";
import { AnalyzeDialogsHost } from "../components/dialogs/analyze/AnalyzeDialogsHost";
import { OmsControlPanelModal } from "../components/output/OmsControlPanelModal";
import { StatusBar } from "../components/StatusBar";
import { ToastHost } from "../components/ToastHost";
import { UnsavedChangesModal, useUnsavedCloseGuard } from "../components/UnsavedChangesModal";
import {
  createSpssCompletionSource,
  spssDarkHighlight,
  spssLanguage,
  spssLightHighlight,
} from "../lib/spssLanguage";
import { extractErrorMessage, tauriApi } from "../lib/tauriApi";
import { useAppStore } from "../store/useAppStore";
import type { CommandOutlineEntry, SyntaxDiagnostic, SyntaxLogEntry } from "../types/ipc";

const themeCompartment = new Compartment();

function buildEditorTheme(isDark: boolean) {
  return [
    isDark ? spssDarkHighlight : spssLightHighlight,
    EditorView.theme(
      {
        "&": {
          height: "100%",
          fontSize: "12.5px",
          fontFamily: "'JetBrains Mono', 'Cascadia Code', Consolas, monospace",
          backgroundColor: isDark ? "#0F172A" : "#FFFFFF",
          color: isDark ? "#E2E8F0" : "#0F172A",
        },
        ".cm-scroller": { overflow: "auto" },
        ".cm-gutters": {
          backgroundColor: isDark ? "#1E293B" : "#F8FAFC",
          color: isDark ? "#64748B" : "#94A3B8",
          borderRight: `1px solid ${isDark ? "#334155" : "#E2E8F0"}`,
        },
        ".cm-activeLine": {
          backgroundColor: isDark ? "rgba(59, 130, 246, 0.12)" : "rgba(29, 78, 216, 0.06)",
        },
        ".cm-activeLineGutter": {
          backgroundColor: isDark ? "rgba(59, 130, 246, 0.2)" : "rgba(29, 78, 216, 0.1)",
        },
        ".cm-cursor": {
          borderLeftColor: isDark ? "#60A5FA" : "#0F4C81",
        },
      },
      { dark: isDark },
    ),
  ];
}

export const SyntaxEditorWindow: React.FC = () => {
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const openDatasets = useAppStore((s) => s.openDatasets);
  const variableList = useAppStore((s) => s.variableList);
  const syntaxDoc = useAppStore((s) => s.syntaxDoc);
  const lastSyntaxPaste = useAppStore((s) => s.lastSyntaxPaste);

  const openWindow = useAppStore((s) => s.openWindow);
  const setActiveDataset = useAppStore((s) => s.setActiveDataset);
  const newSyntaxDocument = useAppStore((s) => s.newSyntaxDocument);
  const openSyntaxFileFlow = useAppStore((s) => s.openSyntaxFileFlow);

  const { modalProps: unsavedModalProps, requestExitApp } = useUnsavedCloseGuard("syntax");
  const saveSyntaxFileFlow = useAppStore((s) => s.saveSyntaxFileFlow);
  const pushToast = useAppStore((s) => s.pushToast);

  const editorHostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const varsRef = useRef<string[]>([]);
  const suppressSyncRef = useRef(false);
  const syncTimerRef = useRef<number | null>(null);

  const [outline, setOutline] = useState<CommandOutlineEntry[]>([]);
  const [diagnostics, setDiagnostics] = useState<SyntaxDiagnostic[]>([]);
  const [logs, setLogs] = useState<SyntaxLogEntry[]>([]);
  const [running, setRunning] = useState(false);
  const [cursorLine, setCursorLine] = useState(1);
  const [showOutline, setShowOutline] = useState(true);
  const [lastRunMeta, setLastRunMeta] = useState<string | null>(null);

  varsRef.current = variableList.map((v) => v.name);
  const isDark = uiPrefs.theme === "modern_dark";

  const getCode = useCallback(() => {
    return viewRef.current?.state.doc.toString() ?? syntaxDoc?.content ?? "";
  }, [syntaxDoc?.content]);

  const refreshDiagnosticsAndOutline = useCallback(async (source: string) => {
    try {
      const res = await tauriApi.validateSyntax(source);
      setDiagnostics(res.diagnostics);
      setOutline(res.outline);
      return res.diagnostics;
    } catch {
      return [];
    }
  }, []);

  const executeSnippet = useCallback(
    async (snippet: string, modeLabel: string) => {
      const trimmed = snippet.trim();
      if (!trimmed) {
        pushToast("Tidak ada sintaks untuk dijalankan.", "warning");
        return;
      }
      setRunning(true);
      try {
        const res = await tauriApi.runSyntax(trimmed);
        setLogs((prev) => [...prev, ...res.logs]);
        setLastRunMeta(
          `${modeLabel}: ${res.succeeded} perintah sukses (${res.total_duration_ms}ms)`,
        );
        pushToast(
          `${modeLabel}: ${res.succeeded} perintah dieksekusi (${res.total_duration_ms}ms)`,
          "info",
        );
      } catch (err) {
        const msg = extractErrorMessage(err);
        setLogs((prev) => [
          ...prev,
          {
            command_name: modeLabel.toUpperCase(),
            line: cursorLine,
            status: "error",
            message: msg,
            duration_ms: 0,
            stdout: null,
            stderr: null,
          },
        ]);
        setLastRunMeta(`Error: ${msg}`);
        pushToast(msg, "error");
      } finally {
        setRunning(false);
      }
    },
    [cursorLine, pushToast],
  );

  const handleRunSelectionOrCurrent = useCallback(async () => {
    const view = viewRef.current;
    if (!view) return;
    const sel = view.state.selection.main;
    if (!sel.empty) {
      const selectedText = view.state.sliceDoc(sel.from, sel.to);
      await executeSnippet(selectedText, "Run Selection");
      return;
    }
    const lineNo = view.state.doc.lineAt(sel.head).number;
    const full = view.state.doc.toString();
    const extracted = await tauriApi.extractCurrentCommand(full, lineNo);
    if (extracted?.snippet) {
      await executeSnippet(extracted.snippet, `Run Current (L${extracted.span.start_line})`);
    } else {
      pushToast(`Tidak ada perintah SPSS pada baris ${lineNo}.`, "warning");
    }
  }, [executeSnippet, pushToast]);

  const handleRunToEnd = useCallback(async () => {
    const view = viewRef.current;
    if (!view) return;
    const lineObj = view.state.doc.lineAt(view.state.selection.main.head);
    const tail = view.state.sliceDoc(lineObj.from, view.state.doc.length);
    await executeSnippet(tail, `Run To End (from L${lineObj.number})`);
  }, [executeSnippet]);

  const handleRunAll = useCallback(async () => {
    await executeSnippet(getCode(), "Run All");
  }, [executeSnippet, getCode]);

  const handleToggleComment = useCallback(() => {
    const view = viewRef.current;
    if (!view) return;
    const sel = view.state.selection.main;
    const line = view.state.doc.lineAt(sel.head);
    const text = line.text;
    const replacement = text.trimStart().startsWith("*")
      ? text.replace(/^\s*\*\s?/, "")
      : `* ${text}`;
    view.dispatch({
      changes: { from: line.from, to: line.to, insert: replacement },
    });
    view.focus();
  }, []);

  const jumpToLine = useCallback((lineNumber: number) => {
    const view = viewRef.current;
    if (!view) return;
    const clamped = Math.max(1, Math.min(lineNumber, view.state.doc.lines));
    const line = view.state.doc.line(clamped);
    view.dispatch({
      selection: { anchor: line.from },
      effects: EditorView.scrollIntoView(line.from, { y: "center" }),
    });
    view.focus();
  }, []);

  // Keep latest handlers in refs for CodeMirror keymaps
  const runSelRef = useRef(handleRunSelectionOrCurrent);
  const runAllRef = useRef(handleRunAll);
  const saveRef = useRef(() => void saveSyntaxFileFlow(false, getCode()));
  runSelRef.current = handleRunSelectionOrCurrent;
  runAllRef.current = handleRunAll;
  saveRef.current = () => void saveSyntaxFileFlow(false, getCode());

  // Initialize CodeMirror 6 once
  useEffect(() => {
    const host = editorHostRef.current;
    if (!host) return;

    const spssLinter = linter(
      async (view): Promise<Diagnostic[]> => {
        const src = view.state.doc.toString();
        const diags = await refreshDiagnosticsAndOutline(src);
        const docLen = view.state.doc.length;
        return diags.map((d) => {
          const lineNum = Math.max(1, Math.min(d.span.start_line, view.state.doc.lines));
          const lineInfo = view.state.doc.line(lineNum);
          const from = Math.min(
            lineInfo.from + Math.max(0, d.span.start_col - 1),
            docLen,
          );
          const to = Math.max(
            Math.min(lineInfo.to, docLen),
            Math.min(from + 1, docLen),
          );
          return {
            from,
            to,
            severity: d.severity === "error" ? "error" : "warning",
            message: d.hint ? `${d.message} — ${d.hint}` : d.message,
          };
        });
      },
      { delay: 400 },
    );

    const state = EditorState.create({
      doc: syntaxDoc?.content ?? "* StatNova SPSS Syntax Editor.\n\n",
      extensions: [
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightActiveLine(),
        history(),
        spssLanguage,
        themeCompartment.of(buildEditorTheme(isDark)),
        autocompletion({
          override: [createSpssCompletionSource(() => varsRef.current)],
        }),
        lintGutter(),
        spssLinter,
        keymap.of([
          {
            key: "Mod-r",
            run: () => {
              void runSelRef.current();
              return true;
            },
          },
          {
            key: "Mod-Shift-r",
            run: () => {
              void runAllRef.current();
              return true;
            },
          },
          {
            key: "Mod-s",
            run: () => {
              saveRef.current();
              return true;
            },
          },
          ...completionKeymap,
          ...defaultKeymap,
          ...historyKeymap,
        ]),
        EditorView.updateListener.of((update) => {
          const headLine = update.state.doc.lineAt(update.state.selection.main.head).number;
          setCursorLine(headLine);
          if (update.docChanged && !suppressSyncRef.current) {
            const text = update.state.doc.toString();
            if (syncTimerRef.current !== null) {
              window.clearTimeout(syncTimerRef.current);
            }
            syncTimerRef.current = window.setTimeout(() => {
              void tauriApi.updateSyntaxContent(text);
            }, 350);
          }
        }),
      ],
    });

    const view = new EditorView({ state, parent: host });
    viewRef.current = view;
    void refreshDiagnosticsAndOutline(state.doc.toString());

    return () => {
      if (syncTimerRef.current !== null) {
        window.clearTimeout(syncTimerRef.current);
      }
      view.destroy();
      viewRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Reconfigure CodeMirror theme when user switches Light/Dark
  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({
      effects: themeCompartment.reconfigure(buildEditorTheme(isDark)),
    });
  }, [isDark]);

  // Sync incoming external syntax document updates (open file, new doc, Paste)
  useEffect(() => {
    const view = viewRef.current;
    if (!view || !syntaxDoc) return;
    const current = view.state.doc.toString();
    if (current !== syntaxDoc.content) {
      suppressSyncRef.current = true;
      view.dispatch({
        changes: { from: 0, to: current.length, insert: syntaxDoc.content },
      });
      suppressSyncRef.current = false;
      void refreshDiagnosticsAndOutline(syntaxDoc.content);
    }
  }, [syntaxDoc, refreshDiagnosticsAndOutline]);

  // Scroll & select newly pasted snippet when a dialog Paste event fires
  useEffect(() => {
    const view = viewRef.current;
    if (!view || !lastSyntaxPaste) return;
    const { inserted_from_line, inserted_to_line } = lastSyntaxPaste.payload;
    const fromL = Math.max(1, Math.min(inserted_from_line, view.state.doc.lines));
    const toL = Math.max(fromL, Math.min(inserted_to_line, view.state.doc.lines));
    const startPos = view.state.doc.line(fromL).from;
    const endPos = view.state.doc.line(toL).to;
    view.dispatch({
      selection: { anchor: startPos, head: endPos },
      effects: EditorView.scrollIntoView(startPos, { y: "center" }),
    });
    view.focus();
  }, [lastSyntaxPaste]);

  const handleMenuAction = (action: string) => {
    switch (action) {
      case "new":
        void newSyntaxDocument();
        break;
      case "open":
        void openSyntaxFileFlow();
        break;
      case "save":
        void saveSyntaxFileFlow(false, getCode());
        break;
      case "save_as":
        void saveSyntaxFileFlow(true, getCode());
        break;
      case "run_selection":
        void handleRunSelectionOrCurrent();
        break;
      case "run_all":
        void handleRunAll();
        break;
    }
  };

  const errorCount = diagnostics.filter((d) => d.severity === "error").length;

  return (
    <div className="flex h-screen flex-col overflow-hidden">
      <MenuBar
        onSyntaxAction={handleMenuAction}
        onRequestExit={() => void requestExitApp()}
      />

      {/* Syntax Toolbar */}
      {uiPrefs.show_toolbar && (
        <div
          className="flex h-8 shrink-0 items-center justify-between border-b px-2 text-[12px]"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-1">
            <button
              type="button"
              title="New Syntax"
              onClick={() => handleMenuAction("new")}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <FilePlus2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Open Syntax (.sps)"
              onClick={() => handleMenuAction("open")}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <FolderOpen className="h-3.5 w-3.5 text-[#D97706]" />
            </button>
            <button
              type="button"
              title="Save Syntax (Ctrl+S)"
              onClick={() => handleMenuAction("save")}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Save className="h-3.5 w-3.5 text-[#1D4ED8]" />
            </button>
            <button
              type="button"
              title="Save Syntax As..."
              onClick={() => handleMenuAction("save_as")}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <SaveAll className="h-3.5 w-3.5" />
            </button>

            <div className="mx-1 h-4 w-px" style={{ backgroundColor: "var(--snv-border)" }} />

            <button
              type="button"
              disabled={running}
              title="Run Selection or Current Command (Ctrl+R)"
              onClick={() => void handleRunSelectionOrCurrent()}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[11px] font-medium hover:bg-[var(--snv-chrome-hover)] disabled:opacity-50"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Play className="h-3.5 w-3.5 text-emerald-600" />
              <span>Run Selection</span>
            </button>
            <button
              type="button"
              disabled={running}
              title="Run From Cursor to End"
              onClick={() => void handleRunToEnd()}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[11px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-50"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <StepForward className="h-3.5 w-3.5 text-[#0F766E]" />
              <span>To End</span>
            </button>
            <button
              type="button"
              disabled={running}
              title="Run All Commands (Ctrl+Shift+R)"
              onClick={() => void handleRunAll()}
              className="flex h-6 items-center gap-1 rounded-sm px-2 text-[11px] font-medium text-white disabled:opacity-50"
              style={{ backgroundColor: "var(--snv-accent)" }}
            >
              <PlaySquare className="h-3.5 w-3.5" />
              <span>{running ? "Running..." : "Run All"}</span>
            </button>

            <div className="mx-1 h-4 w-px" style={{ backgroundColor: "var(--snv-border)" }} />

            <button
              type="button"
              title="Validate Syntax Now"
              onClick={() =>
                void refreshDiagnosticsAndOutline(getCode()).then((d) => {
                  const errs = d.filter((x) => x.severity === "error").length;
                  pushToast(
                    errs === 0
                      ? "Syntax valid — 0 errors."
                      : `Ditemukan ${errs} error sintaks.`,
                    errs === 0 ? "info" : "error",
                  );
                })
              }
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[11px] hover:bg-[var(--snv-chrome-hover)]"
            >
              <Wand2 className="h-3.5 w-3.5 text-[#7C3AED]" />
              <span>Validate</span>
            </button>
            <button
              type="button"
              title="Toggle Line Comment (*)"
              onClick={handleToggleComment}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[11px] hover:bg-[var(--snv-chrome-hover)]"
            >
              <MessageSquare className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Toggle Command Outline"
              onClick={() => setShowOutline((v) => !v)}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[11px] hover:bg-[var(--snv-chrome-hover)]"
              style={{
                backgroundColor: showOutline ? "var(--snv-chrome-active)" : undefined,
              }}
            >
              <ListTree className="h-3.5 w-3.5" />
            </button>
          </div>

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => void openWindow("output_viewer")}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[11px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <FileOutput className="h-3.5 w-3.5 text-[#0F766E]" />
              <span>Output Viewer</span>
            </button>
            <button
              type="button"
              onClick={() => void openWindow("data_editor")}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[11px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Table2 className="h-3.5 w-3.5 text-[#0F4C81]" />
              <span>Data Editor</span>
            </button>
          </div>
        </div>
      )}

      {/* Active Dataset & File Info Bar */}
      <div
        className="flex h-7 shrink-0 items-center justify-between border-b px-3 text-[11px]"
        style={{
          backgroundColor: "var(--snv-surface-muted)",
          borderColor: "var(--snv-border)",
        }}
      >
        <div className="flex items-center gap-2">
          <span className="font-semibold">
            {syntaxDoc?.title ?? "Syntax1"}
            {syntaxDoc?.is_modified ? " *" : ""}
          </span>
          <span className="text-[var(--snv-text-subtle)]">|</span>
          <span style={{ color: "var(--snv-text-muted)" }}>Active Dataset:</span>
          <select
            value={activeDataset?.id ?? ""}
            onChange={(e) => {
              if (e.target.value) void setActiveDataset(e.target.value);
            }}
            className="rounded-sm border px-1.5 py-0.5 text-[11px]"
            style={{
              backgroundColor: "var(--snv-surface)",
              borderColor: "var(--snv-border)",
            }}
          >
            {openDatasets.map((ds) => (
              <option key={ds.id} value={ds.id}>
                {ds.name} ({ds.row_count} × {ds.var_count})
              </option>
            ))}
          </select>
        </div>

        <div className="flex items-center gap-3 text-[11px]">
          <span style={{ color: "var(--snv-text-subtle)" }}>Ln {cursorLine}</span>
          {errorCount === 0 ? (
            <span className="flex items-center gap-1 text-emerald-700">
              <CheckCircle2 className="h-3.5 w-3.5" />
              <span>0 syntax errors</span>
            </span>
          ) : (
            <button
              type="button"
              onClick={() => {
                if (diagnostics[0]) jumpToLine(diagnostics[0].span.start_line);
              }}
              className="flex items-center gap-1 font-medium text-red-600 hover:underline"
            >
              <AlertCircle className="h-3.5 w-3.5" />
              <span>{errorCount} syntax error(s)</span>
            </button>
          )}
        </div>
      </div>

      {/* Main Split: Left Outline + Right CodeMirror Editor + Bottom Execution Log */}
      <div className="flex flex-1 overflow-hidden">
        {showOutline && (
          <div
            className="flex w-56 shrink-0 flex-col overflow-hidden border-r"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div
              className="flex items-center justify-between border-b px-2.5 py-1.5 text-[11px] font-semibold uppercase tracking-wider"
              style={{
                borderColor: "var(--snv-border)",
                color: "var(--snv-text-subtle)",
              }}
            >
              <span>Command Outline</span>
              <span>{outline.length}</span>
            </div>
            <div className="flex-1 overflow-y-auto p-1 text-[11px]">
              {outline.length === 0 ? (
                <div className="p-2 text-[var(--snv-text-subtle)]">
                  Belum ada perintah SPSS. Ketik sintaks atau klik <strong>Paste</strong> dari
                  dialog Data/Transform.
                </div>
              ) : (
                outline.map((entry, idx) => (
                  <button
                    key={`${entry.line}-${idx}`}
                    type="button"
                    onClick={() => jumpToLine(entry.line)}
                    className="mb-0.5 flex w-full flex-col rounded-sm px-2 py-1 text-left hover:bg-[var(--snv-chrome-hover)]"
                  >
                    <div className="flex items-center justify-between gap-1">
                      <span
                        className="truncate font-semibold"
                        style={{ color: "var(--snv-accent)" }}
                      >
                        {entry.command_name}
                      </span>
                      <span className="shrink-0 font-mono text-[10px] text-[var(--snv-text-subtle)]">
                        L{entry.line}
                      </span>
                    </div>
                    <span className="truncate text-[10.5px] text-[var(--snv-text-muted)]">
                      {entry.preview}
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>
        )}

        {/* Right column: CodeMirror + Execution Log */}
        <div className="flex flex-1 flex-col overflow-hidden">
          <div ref={editorHostRef} className="min-h-0 flex-1 overflow-hidden" />

          {/* Bottom Execution Log Pane */}
          <div
            className="flex h-44 shrink-0 flex-col border-t"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div
              className="flex h-7 shrink-0 items-center justify-between border-b px-2.5 text-[11px]"
              style={{
                backgroundColor: "var(--snv-chrome-bg)",
                borderColor: "var(--snv-border)",
              }}
            >
              <div className="flex items-center gap-2 font-semibold">
                <span>Execution Log</span>
                {lastRunMeta && (
                  <span className="font-normal text-[var(--snv-text-muted)]">— {lastRunMeta}</span>
                )}
              </div>
              <button
                type="button"
                onClick={() => {
                  setLogs([]);
                  setLastRunMeta(null);
                }}
                className="flex items-center gap-1 rounded-sm px-1.5 py-0.5 text-[11px] hover:bg-[var(--snv-chrome-hover)]"
                title="Clear Execution Log"
              >
                <Trash2 className="h-3 w-3" />
                <span>Clear</span>
              </button>
            </div>

            <div className="flex-1 overflow-y-auto p-1.5 font-mono text-[11px]">
              {logs.length === 0 ? (
                <div className="px-2 py-1 text-[var(--snv-text-subtle)]">
                  Siap. Tekan <strong>Ctrl+R</strong> untuk menjalankan perintah aktif/terpilih,
                  atau <strong>Ctrl+Shift+R</strong> untuk menjalankan seluruh skrip.
                </div>
              ) : (
                logs.map((entry, idx) => (
                  <div
                    key={idx}
                    className="mb-1 rounded-sm border px-2 py-1"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor:
                        entry.status === "error" ? "#FCA5A5" : "var(--snv-border-subtle)",
                    }}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5">
                        {entry.status === "error" ? (
                          <AlertCircle className="h-3.5 w-3.5 shrink-0 text-red-600" />
                        ) : entry.status === "success" ? (
                          <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-600" />
                        ) : (
                          <Info className="h-3.5 w-3.5 shrink-0 text-sky-600" />
                        )}
                        <button
                          type="button"
                          onClick={() => jumpToLine(entry.line)}
                          className="font-semibold hover:underline"
                          style={{ color: "var(--snv-accent)" }}
                        >
                          [L{entry.line}] {entry.command_name}
                        </button>
                        <span
                          className={
                            entry.status === "error" ? "text-red-700" : "text-[var(--snv-text)]"
                          }
                        >
                          {entry.message}
                        </span>
                      </div>
                      <span className="shrink-0 text-[10px] text-[var(--snv-text-subtle)]">
                        {entry.duration_ms}ms
                      </span>
                    </div>
                    {entry.stdout && (
                      <pre className="mt-1 whitespace-pre-wrap rounded-sm bg-slate-900 p-1.5 text-[10.5px] text-slate-100">
                        {entry.stdout}
                      </pre>
                    )}
                    {entry.stderr && (
                      <pre className="mt-1 whitespace-pre-wrap rounded-sm bg-red-950 p-1.5 text-[10.5px] text-red-100">
                        {entry.stderr}
                      </pre>
                    )}
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      </div>

      <StatusBar />
      <OpenFileModal />
      <AboutModal />
      <ProductionFacilityModal />
      <ScriptBridgeSettingsModal />
      <OmsControlPanelModal />
      <AnalyzeDialogsHost />
      <UnsavedChangesModal {...unsavedModalProps} />
      <ToastHost />
    </div>
  );
};
