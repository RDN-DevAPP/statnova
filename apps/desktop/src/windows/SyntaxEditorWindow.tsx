import React, { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import { EditorState, Compartment } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, highlightActiveLine, highlightActiveLineGutter } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, redo, selectAll, undo } from "@codemirror/commands";
import { autocompletion, completionKeymap } from "@codemirror/autocomplete";
import { linter, lintGutter, type Diagnostic } from "@codemirror/lint";
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  FileOutput,
  FilePlus2,
  FolderOpen,
  Info,
  ListTree,
  MessageSquare,
  Play,
  PlaySquare,
  Redo2,
  Replace,
  Save,
  SaveAll,
  Search,
  StepForward,
  Table2,
  Trash2,
  Undo2,
  Wand2,
  X,
} from "lucide-react";
import { MenuBar } from "../components/MenuBar";
import { AnalyzeDialogsHost } from "../components/dialogs/analyze/AnalyzeDialogsHost";
import { StatusBar } from "../components/StatusBar";
import { ToastHost } from "../components/ToastHost";
import { UnsavedChangesModal, useUnsavedCloseGuard } from "../components/UnsavedChangesModal";

const AboutModal = lazy(() =>
  import("../components/AboutModal").then((m) => ({ default: m.AboutModal })),
);
const OpenFileModal = lazy(() =>
  import("../components/OpenFileModal").then((m) => ({ default: m.OpenFileModal })),
);
const ProductionFacilityModal = lazy(() =>
  import("../components/dialogs/ProductionFacilityModal").then((m) => ({
    default: m.ProductionFacilityModal,
  })),
);
const ScriptBridgeSettingsModal = lazy(() =>
  import("../components/dialogs/ScriptBridgeSettingsModal").then((m) => ({
    default: m.ScriptBridgeSettingsModal,
  })),
);
const OmsControlPanelModal = lazy(() =>
  import("../components/output/OmsControlPanelModal").then((m) => ({
    default: m.OmsControlPanelModal,
  })),
);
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
          fontSize: "14px",
          lineHeight: "1.55",
          fontFamily: "'JetBrains Mono', 'Cascadia Code', Consolas, monospace",
          backgroundColor: isDark ? "#0F172A" : "#FFFFFF",
          color: isDark ? "#F1F5F9" : "#0F172A",
        },
        ".cm-scroller": { overflow: "auto" },
        ".cm-gutters": {
          backgroundColor: isDark ? "#1E293B" : "#F8FAFC",
          color: isDark ? "#94A3B8" : "#64748B",
          borderRight: `1px solid ${isDark ? "#334155" : "#E2E8F0"}`,
        },
        ".cm-activeLine": {
          backgroundColor: isDark ? "rgba(59, 130, 246, 0.14)" : "rgba(29, 78, 216, 0.06)",
        },
        ".cm-activeLineGutter": {
          backgroundColor: isDark ? "rgba(59, 130, 246, 0.24)" : "rgba(29, 78, 216, 0.1)",
        },
        ".cm-cursor": {
          borderLeftColor: isDark ? "#60A5FA" : "#0F4C81",
        },
      },
      { dark: isDark },
    ),
  ];
}

interface TextMatch {
  from: number;
  to: number;
}

function findAllMatches(text: string, query: string, matchCase: boolean): TextMatch[] {
  if (!query) return [];
  const haystack = matchCase ? text : text.toLowerCase();
  const needle = matchCase ? query : query.toLowerCase();
  const matches: TextMatch[] = [];
  let idx = 0;
  while (idx <= haystack.length) {
    const found = haystack.indexOf(needle, idx);
    if (found === -1) break;
    matches.push({ from: found, to: found + needle.length });
    idx = found + Math.max(1, needle.length);
  }
  return matches;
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

  const saveSyntaxFileFlow = useAppStore((s) => s.saveSyntaxFileFlow);
  const pushToast = useAppStore((s) => s.pushToast);

  const editorHostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const varsRef = useRef<string[]>([]);
  const suppressSyncRef = useRef(false);
  const syncTimerRef = useRef<number | null>(null);
  const sentContentsRef = useRef<string[]>([]);
  const lastDocIdRef = useRef<string | null>(syntaxDoc?.id ?? null);
  const findInputRef = useRef<HTMLInputElement | null>(null);
  const goToInputRef = useRef<HTMLInputElement | null>(null);

  const [outline, setOutline] = useState<CommandOutlineEntry[]>([]);
  const [diagnostics, setDiagnostics] = useState<SyntaxDiagnostic[]>([]);
  const [logs, setLogs] = useState<SyntaxLogEntry[]>([]);
  const [running, setRunning] = useState(false);
  const [cursorPos, setCursorPos] = useState({ line: 1, col: 1 });
  const [showOutline, setShowOutline] = useState(true);
  const [lastRunMeta, setLastRunMeta] = useState<string | null>(null);

  // Inline Find & Replace state
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchReplaceMode, setSearchReplaceMode] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [replaceQuery, setReplaceQuery] = useState("");
  const [matchCase, setMatchCase] = useState(false);
  const [matchSummary, setMatchSummary] = useState<{ index: number; total: number }>({
    index: 0,
    total: 0,
  });

  // Inline Go to Line state
  const [goToOpen, setGoToOpen] = useState(false);
  const [goToValue, setGoToValue] = useState("");

  varsRef.current = variableList.map((v) => v.name);
  const isDark = uiPrefs.theme === "modern_dark";

  const getCode = useCallback(() => {
    return viewRef.current?.state.doc.toString() ?? syntaxDoc?.content ?? "";
  }, [syntaxDoc?.content]);

  const flushPendingSync = useCallback(async () => {
    if (syncTimerRef.current !== null) {
      window.clearTimeout(syncTimerRef.current);
      syncTimerRef.current = null;
    }
    const view = viewRef.current;
    if (!view) return;
    const text = view.state.doc.toString();
    sentContentsRef.current = [...sentContentsRef.current.slice(-9), text];
    await tauriApi.updateSyntaxContent(text);
  }, []);

  const { modalProps: unsavedModalProps, requestExitApp } = useUnsavedCloseGuard("syntax", {
    onBeforeSave: flushPendingSync,
  });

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
        await flushPendingSync();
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
            line: cursorPos.line,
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
    [cursorPos.line, flushPendingSync, pushToast],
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
    const doc = view.state.doc;
    const fromLine = doc.lineAt(sel.from).number;
    let toLine = doc.lineAt(sel.to).number;
    if (sel.to > sel.from && doc.line(toLine).from === sel.to && toLine > fromLine) {
      toLine -= 1;
    }
    const lines = [];
    for (let ln = fromLine; ln <= toLine; ln++) {
      lines.push(doc.line(ln));
    }
    const nonEmpty = lines.filter((l) => l.text.trim().length > 0);
    const allCommented =
      nonEmpty.length > 0 && nonEmpty.every((l) => l.text.trimStart().startsWith("*"));

    const changes = lines.map((line) => ({
      from: line.from,
      to: line.to,
      insert: allCommented ? line.text.replace(/^(\s*)\*\s?/, "$1") : `* ${line.text}`,
    }));
    view.dispatch({ changes });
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

  const openSearchBar = useCallback((replaceMode: boolean) => {
    const view = viewRef.current;
    if (view) {
      const sel = view.state.selection.main;
      if (!sel.empty && sel.to - sel.from < 200) {
        const selected = view.state.sliceDoc(sel.from, sel.to);
        if (!selected.includes("\n")) {
          setFindQuery(selected);
        }
      }
    }
    setGoToOpen(false);
    setSearchOpen(true);
    setSearchReplaceMode(replaceMode);
    window.setTimeout(() => {
      findInputRef.current?.focus();
      findInputRef.current?.select();
    }, 0);
  }, []);

  const openGoToBar = useCallback(() => {
    setSearchOpen(false);
    setGoToOpen(true);
    setGoToValue(String(cursorPos.line));
    window.setTimeout(() => {
      goToInputRef.current?.focus();
      goToInputRef.current?.select();
    }, 0);
  }, [cursorPos.line]);

  const navigateMatch = useCallback(
    (backwards: boolean) => {
      const view = viewRef.current;
      if (!view || !findQuery) {
        setMatchSummary({ index: 0, total: 0 });
        return;
      }
      const matches = findAllMatches(view.state.doc.toString(), findQuery, matchCase);
      if (matches.length === 0) {
        setMatchSummary({ index: 0, total: 0 });
        pushToast(`Teks "${findQuery}" tidak ditemukan.`, "info");
        return;
      }
      const sel = view.state.selection.main;
      let targetIdx = 0;
      if (backwards) {
        targetIdx = matches.length - 1;
        for (let i = matches.length - 1; i >= 0; i--) {
          if (matches[i].from < sel.from) {
            targetIdx = i;
            break;
          }
        }
      } else {
        targetIdx = 0;
        for (let i = 0; i < matches.length; i++) {
          if (matches[i].from >= sel.to) {
            targetIdx = i;
            break;
          }
        }
      }
      const target = matches[targetIdx];
      setMatchSummary({ index: targetIdx + 1, total: matches.length });
      view.dispatch({
        selection: { anchor: target.from, head: target.to },
        effects: EditorView.scrollIntoView(target.from, { y: "center" }),
      });
    },
    [findQuery, matchCase, pushToast],
  );

  const handleReplaceCurrent = useCallback(() => {
    const view = viewRef.current;
    if (!view || !findQuery) return;
    const sel = view.state.selection.main;
    const selected = view.state.sliceDoc(sel.from, sel.to);
    const isMatch = matchCase
      ? selected === findQuery
      : selected.toLowerCase() === findQuery.toLowerCase();
    if (isMatch) {
      view.dispatch({
        changes: { from: sel.from, to: sel.to, insert: replaceQuery },
        selection: { anchor: sel.from + replaceQuery.length },
      });
    }
    navigateMatch(false);
  }, [findQuery, matchCase, navigateMatch, replaceQuery]);

  const handleReplaceAll = useCallback(() => {
    const view = viewRef.current;
    if (!view || !findQuery) return;
    const matches = findAllMatches(view.state.doc.toString(), findQuery, matchCase);
    if (matches.length === 0) {
      pushToast(`Tidak ada kecocokan untuk "${findQuery}".`, "info");
      return;
    }
    view.dispatch({
      changes: matches.map((m) => ({ from: m.from, to: m.to, insert: replaceQuery })),
    });
    setMatchSummary({ index: 0, total: 0 });
    pushToast(`Mengganti ${matches.length} kemunculan.`, "info");
  }, [findQuery, matchCase, pushToast, replaceQuery]);

  // Update match count live while typing in find box
  useEffect(() => {
    if (!searchOpen) return;
    const view = viewRef.current;
    if (!view || !findQuery) {
      setMatchSummary({ index: 0, total: 0 });
      return;
    }
    const matches = findAllMatches(view.state.doc.toString(), findQuery, matchCase);
    const sel = view.state.selection.main;
    const currentIdx = matches.findIndex((m) => m.from === sel.from && m.to === sel.to);
    setMatchSummary({ index: currentIdx >= 0 ? currentIdx + 1 : 0, total: matches.length });
  }, [findQuery, matchCase, searchOpen]);

  const handleSave = useCallback(
    async (saveAs: boolean) => {
      if (syncTimerRef.current !== null) {
        window.clearTimeout(syncTimerRef.current);
        syncTimerRef.current = null;
      }
      const code = getCode();
      sentContentsRef.current = [...sentContentsRef.current.slice(-9), code];
      await saveSyntaxFileFlow(saveAs, code);
    },
    [getCode, saveSyntaxFileFlow],
  );

  // Keep latest handlers in refs for CodeMirror keymaps
  const runSelRef = useRef(handleRunSelectionOrCurrent);
  const runAllRef = useRef(handleRunAll);
  const saveRef = useRef(() => void handleSave(false));
  const saveAsRef = useRef(() => void handleSave(true));
  const commentRef = useRef(handleToggleComment);
  const findRef = useRef(() => openSearchBar(false));
  const replaceRef = useRef(() => openSearchBar(true));
  const goToRef = useRef(openGoToBar);
  runSelRef.current = handleRunSelectionOrCurrent;
  runAllRef.current = handleRunAll;
  saveRef.current = () => void handleSave(false);
  saveAsRef.current = () => void handleSave(true);
  commentRef.current = handleToggleComment;
  findRef.current = () => openSearchBar(false);
  replaceRef.current = () => openSearchBar(true);
  goToRef.current = openGoToBar;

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
          {
            key: "Mod-Shift-s",
            run: () => {
              saveAsRef.current();
              return true;
            },
          },
          {
            key: "Mod-/",
            run: () => {
              commentRef.current();
              return true;
            },
          },
          {
            key: "Mod-f",
            run: () => {
              findRef.current();
              return true;
            },
          },
          {
            key: "Mod-h",
            run: () => {
              replaceRef.current();
              return true;
            },
          },
          {
            key: "Mod-g",
            run: () => {
              goToRef.current();
              return true;
            },
          },
          ...completionKeymap,
          ...defaultKeymap,
          ...historyKeymap,
        ]),
        EditorView.updateListener.of((update) => {
          if (update.selectionSet || update.docChanged) {
            const head = update.state.selection.main.head;
            const lineInfo = update.state.doc.lineAt(head);
            const headLine = lineInfo.number;
            const headCol = head - lineInfo.from + 1;
            setCursorPos((prev) =>
              prev.line === headLine && prev.col === headCol
                ? prev
                : { line: headLine, col: headCol },
            );
          }
          if (update.docChanged && !suppressSyncRef.current) {
            const text = update.state.doc.toString();
            if (syncTimerRef.current !== null) {
              window.clearTimeout(syncTimerRef.current);
            }
            syncTimerRef.current = window.setTimeout(() => {
              syncTimerRef.current = null;
              sentContentsRef.current = [...sentContentsRef.current.slice(-9), text];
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
        syncTimerRef.current = null;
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

  // Sync incoming external syntax document updates (open file, new doc, Paste),
  // ignoring self-echoes from debounced typing so cursor and keystrokes are never overwritten.
  useEffect(() => {
    const view = viewRef.current;
    if (!view || !syntaxDoc) return;

    const sameDoc = syntaxDoc.id === lastDocIdRef.current;
    if (sameDoc) {
      const echoIdx = sentContentsRef.current.indexOf(syntaxDoc.content);
      if (echoIdx !== -1) {
        sentContentsRef.current.splice(echoIdx, 1);
        return;
      }
    } else {
      lastDocIdRef.current = syntaxDoc.id;
      sentContentsRef.current = [];
    }

    const current = view.state.doc.toString();
    if (current !== syntaxDoc.content) {
      if (syncTimerRef.current !== null) {
        window.clearTimeout(syncTimerRef.current);
        syncTimerRef.current = null;
      }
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

  const handleMenuAction = useCallback(
    (action: string) => {
      const view = viewRef.current;
      switch (action) {
        case "new":
          void newSyntaxDocument();
          break;
        case "open":
          void openSyntaxFileFlow();
          break;
        case "save":
          void handleSave(false);
          break;
        case "save_as":
          void handleSave(true);
          break;
        case "print":
          window.print();
          break;
        case "undo":
          if (view) {
            undo(view);
            view.focus();
          }
          break;
        case "redo":
          if (view) {
            redo(view);
            view.focus();
          }
          break;
        case "cut":
          if (view) {
            const sel = view.state.selection.main;
            if (!sel.empty) {
              const txt = view.state.sliceDoc(sel.from, sel.to);
              void navigator.clipboard?.writeText(txt).catch(() => {});
              view.dispatch({ changes: { from: sel.from, to: sel.to, insert: "" } });
            }
            view.focus();
          }
          break;
        case "copy":
          if (view) {
            const sel = view.state.selection.main;
            if (!sel.empty) {
              const txt = view.state.sliceDoc(sel.from, sel.to);
              void navigator.clipboard?.writeText(txt).catch(() => {});
            }
            view.focus();
          }
          break;
        case "paste":
          if (view) {
            void navigator.clipboard
              ?.readText()
              .then((text) => {
                if (!text || !viewRef.current) return;
                const sel = viewRef.current.state.selection.main;
                viewRef.current.dispatch({
                  changes: { from: sel.from, to: sel.to, insert: text },
                  selection: { anchor: sel.from + text.length },
                });
                viewRef.current.focus();
              })
              .catch(() => {
                pushToast("Gunakan Ctrl+V untuk menempel dari clipboard.", "info");
              });
          }
          break;
        case "clear":
          if (view) {
            const sel = view.state.selection.main;
            if (!sel.empty) {
              view.dispatch({ changes: { from: sel.from, to: sel.to, insert: "" } });
            }
            view.focus();
          }
          break;
        case "select_all":
          if (view) {
            selectAll(view);
            view.focus();
          }
          break;
        case "find":
          openSearchBar(false);
          break;
        case "replace":
          openSearchBar(true);
          break;
        case "goto_line":
          openGoToBar();
          break;
        case "comment":
          handleToggleComment();
          break;
        case "run_selection":
          void handleRunSelectionOrCurrent();
          break;
        case "run_all":
          void handleRunAll();
          break;
      }
    },
    [
      handleRunAll,
      handleRunSelectionOrCurrent,
      handleSave,
      handleToggleComment,
      newSyntaxDocument,
      openGoToBar,
      openSearchBar,
      openSyntaxFileFlow,
      pushToast,
    ],
  );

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
          className="no-print flex h-9 shrink-0 items-center justify-between border-b px-2 text-[13px]"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-1">
            <button
              type="button"
              title="New Syntax (Ctrl+N)"
              onClick={() => handleMenuAction("new")}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <FilePlus2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Open Syntax (.sps) (Ctrl+O)"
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
              title="Save Syntax As... (Ctrl+Shift+S)"
              onClick={() => handleMenuAction("save_as")}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <SaveAll className="h-3.5 w-3.5" />
            </button>

            <div className="mx-1 h-4 w-px" style={{ backgroundColor: "var(--snv-border)" }} />

            <button
              type="button"
              title="Undo (Ctrl+Z)"
              onClick={() => handleMenuAction("undo")}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Undo2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Redo (Ctrl+Y)"
              onClick={() => handleMenuAction("redo")}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Redo2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Find (Ctrl+F)"
              onClick={() => handleMenuAction("find")}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Search className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Find and Replace (Ctrl+H)"
              onClick={() => handleMenuAction("replace")}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Replace className="h-3.5 w-3.5" />
            </button>

            <div className="mx-1 h-4 w-px" style={{ backgroundColor: "var(--snv-border)" }} />

            <button
              type="button"
              disabled={running}
              title="Run Selection or Current Command (Ctrl+R)"
              onClick={() => void handleRunSelectionOrCurrent()}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] font-medium hover:bg-[var(--snv-chrome-hover)] disabled:opacity-50"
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
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-50"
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
              className="flex h-6 items-center gap-1 rounded-sm px-2 text-[12.5px] font-medium text-white disabled:opacity-50"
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
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
            >
              <Wand2 className="h-3.5 w-3.5 text-[#7C3AED]" />
              <span>Validate</span>
            </button>
            <button
              type="button"
              title="Toggle Line Comment (*) (Ctrl+/)"
              onClick={handleToggleComment}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
            >
              <MessageSquare className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Toggle Command Outline"
              onClick={() => setShowOutline((v) => !v)}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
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
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <FileOutput className="h-3.5 w-3.5 text-[#0F766E]" />
              <span>Output Viewer</span>
            </button>
            <button
              type="button"
              onClick={() => void openWindow("data_editor")}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Table2 className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
              <span>Data Editor</span>
            </button>
          </div>
        </div>
      )}

      {/* Active Dataset & File Info Bar */}
      <div
        className="flex h-7 shrink-0 items-center justify-between border-b px-3 text-[12.5px]"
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
            className="rounded-sm border px-1.5 py-0.5 text-[12.5px]"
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

        <div className="flex items-center gap-3 text-[12.5px]">
          <button
            type="button"
            onClick={openGoToBar}
            title="Go to Line (Ctrl+G)"
            className="hover:underline"
            style={{ color: "var(--snv-text-subtle)" }}
          >
            Ln {cursorPos.line}, Col {cursorPos.col}
          </button>
          {errorCount === 0 ? (
            <span className="flex items-center gap-1 text-emerald-700 dark:text-emerald-400">
              <CheckCircle2 className="h-3.5 w-3.5" />
              <span>0 syntax errors</span>
            </span>
          ) : (
            <button
              type="button"
              onClick={() => {
                if (diagnostics[0]) jumpToLine(diagnostics[0].span.start_line);
              }}
              className="flex items-center gap-1 font-medium text-red-600 dark:text-red-400 hover:underline"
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
            className="no-print flex w-56 shrink-0 flex-col overflow-hidden border-r"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div
              className="flex items-center justify-between border-b px-2.5 py-1.5 text-[12.5px] font-semibold uppercase tracking-wider"
              style={{
                borderColor: "var(--snv-border)",
                color: "var(--snv-text-subtle)",
              }}
            >
              <span>Command Outline</span>
              <span>{outline.length}</span>
            </div>
            <div className="flex-1 overflow-y-auto p-1 text-[12.5px]">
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
                      <span className="shrink-0 font-mono text-xs text-[var(--snv-text-subtle)]">
                        L{entry.line}
                      </span>
                    </div>
                    <span className="truncate text-xs text-[var(--snv-text-muted)]">
                      {entry.preview}
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>
        )}

        {/* Right column: Inline Find/GoTo Bars + CodeMirror + Execution Log */}
        <div className="flex flex-1 flex-col overflow-hidden">
          {searchOpen && (
            <div
              className="no-print flex flex-wrap items-center gap-1.5 border-b px-2.5 py-1.5 text-[13px]"
              style={{
                backgroundColor: "var(--snv-chrome-bg)",
                borderColor: "var(--snv-border)",
              }}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  setSearchOpen(false);
                  viewRef.current?.focus();
                }
              }}
            >
              <div className="flex items-center gap-1">
                <Search className="h-3.5 w-3.5 text-[var(--snv-text-subtle)]" />
                <input
                  ref={findInputRef}
                  type="text"
                  value={findQuery}
                  onChange={(e) => setFindQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      navigateMatch(e.shiftKey);
                    }
                  }}
                  placeholder="Find in syntax..."
                  className="w-44 rounded-sm border px-2 py-0.5 text-[13px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
                <button
                  type="button"
                  onClick={() => navigateMatch(true)}
                  title="Previous Match (Shift+Enter)"
                  className="rounded-sm border p-0.5 hover:bg-[var(--snv-chrome-hover)]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  <ChevronUp className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => navigateMatch(false)}
                  title="Next Match (Enter)"
                  className="rounded-sm border p-0.5 hover:bg-[var(--snv-chrome-hover)]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  <ChevronDown className="h-3.5 w-3.5" />
                </button>
                <label className="ml-1 flex cursor-pointer items-center gap-1 text-[12.5px]">
                  <input
                    type="checkbox"
                    checked={matchCase}
                    onChange={(e) => setMatchCase(e.target.checked)}
                  />
                  <span>Aa</span>
                </label>
                <span className="min-w-12 text-center font-mono text-xs text-[var(--snv-text-subtle)]">
                  {findQuery
                    ? matchSummary.total > 0
                      ? `${matchSummary.index || 1}/${matchSummary.total}`
                      : "0/0"
                    : ""}
                </span>
              </div>

              {searchReplaceMode && (
                <div className="flex items-center gap-1">
                  <input
                    type="text"
                    value={replaceQuery}
                    onChange={(e) => setReplaceQuery(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        handleReplaceCurrent();
                      }
                    }}
                    placeholder="Replace with..."
                    className="w-40 rounded-sm border px-2 py-0.5 text-[13px]"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                  <button
                    type="button"
                    onClick={handleReplaceCurrent}
                    className="rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                    style={{ borderColor: "var(--snv-border)" }}
                  >
                    Replace
                  </button>
                  <button
                    type="button"
                    onClick={handleReplaceAll}
                    className="rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                    style={{ borderColor: "var(--snv-border)" }}
                  >
                    All
                  </button>
                </div>
              )}

              <button
                type="button"
                onClick={() => setSearchReplaceMode((v) => !v)}
                className="rounded-sm border px-1.5 py-0.5 text-xs hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                {searchReplaceMode ? "Hide Replace" : "Replace"}
              </button>
              <button
                type="button"
                onClick={() => {
                  setSearchOpen(false);
                  viewRef.current?.focus();
                }}
                title="Close (Esc)"
                className="ml-auto rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}

          {goToOpen && (
            <div
              className="no-print flex items-center gap-2 border-b px-2.5 py-1.5 text-[13px]"
              style={{
                backgroundColor: "var(--snv-chrome-bg)",
                borderColor: "var(--snv-border)",
              }}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  setGoToOpen(false);
                  viewRef.current?.focus();
                }
              }}
            >
              <span>Go to Line (1–{viewRef.current?.state.doc.lines ?? 1}):</span>
              <input
                ref={goToInputRef}
                type="number"
                min={1}
                max={viewRef.current?.state.doc.lines ?? 1}
                value={goToValue}
                onChange={(e) => setGoToValue(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    const parsed = Number.parseInt(goToValue, 10);
                    if (Number.isFinite(parsed) && parsed >= 1) {
                      jumpToLine(parsed);
                      setGoToOpen(false);
                    }
                  }
                }}
                className="w-24 rounded-sm border px-2 py-0.5 text-[13px]"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
              <button
                type="button"
                onClick={() => {
                  const parsed = Number.parseInt(goToValue, 10);
                  if (Number.isFinite(parsed) && parsed >= 1) {
                    jumpToLine(parsed);
                    setGoToOpen(false);
                  }
                }}
                className="rounded-sm px-2.5 py-0.5 text-[12.5px] font-medium text-white"
                style={{ backgroundColor: "var(--snv-accent)" }}
              >
                Go
              </button>
              <button
                type="button"
                onClick={() => {
                  setGoToOpen(false);
                  viewRef.current?.focus();
                }}
                className="ml-auto rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}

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
              className="flex h-7 shrink-0 items-center justify-between border-b px-2.5 text-[12.5px]"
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
                className="flex items-center gap-1 rounded-sm px-1.5 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                title="Clear Execution Log"
              >
                <Trash2 className="h-3 w-3" />
                <span>Clear</span>
              </button>
            </div>

            <div className="flex-1 overflow-y-auto p-1.5 font-mono text-[12.5px]">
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
                          <AlertCircle className="h-3.5 w-3.5 shrink-0 text-red-600 dark:text-red-400" />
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
                      <span className="shrink-0 text-xs text-[var(--snv-text-subtle)]">
                        {entry.duration_ms}ms
                      </span>
                    </div>
                    {entry.stdout && (
                      <pre className="mt-1 whitespace-pre-wrap rounded-sm bg-slate-900 p-1.5 text-xs text-slate-100">
                        {entry.stdout}
                      </pre>
                    )}
                    {entry.stderr && (
                      <pre className="mt-1 whitespace-pre-wrap rounded-sm bg-red-950 p-1.5 text-xs text-red-100">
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
      <Suspense fallback={null}>
        <SyntaxEditorModals />
      </Suspense>
      <AnalyzeDialogsHost />
      <UnsavedChangesModal {...unsavedModalProps} />
      <ToastHost />
    </div>
  );
};

const SyntaxEditorModals: React.FC = () => {
  const pendingImport = useAppStore((s) => s.pendingImport);
  const aboutOpen = useAppStore((s) => s.aboutOpen);
  const productionModalOpen = useAppStore((s) => s.productionModalOpen);
  const scriptBridgeModalOpen = useAppStore((s) => s.scriptBridgeModalOpen);
  const omsModalOpen = useAppStore((s) => s.omsModalOpen);

  return (
    <>
      {pendingImport && <OpenFileModal />}
      {aboutOpen && <AboutModal />}
      {productionModalOpen && <ProductionFacilityModal />}
      {scriptBridgeModalOpen && <ScriptBridgeSettingsModal />}
      {omsModalOpen && <OmsControlPanelModal />}
    </>
  );
};
