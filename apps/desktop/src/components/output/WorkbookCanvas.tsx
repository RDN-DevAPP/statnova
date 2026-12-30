import React, { useCallback, useEffect, useRef, useState } from "react";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { autocompletion } from "@codemirror/autocomplete";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Code2,
  Loader2,
  Pencil,
  Play,
  PlaySquare,
  Plus,
  StickyNote,
  Trash2,
} from "lucide-react";
import {
  createSpssCompletionSource,
  spssDarkHighlight,
  spssLanguage,
  spssLightHighlight,
} from "../../lib/spssLanguage";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { OutputNode } from "../../types/ipc";
import { OutputItemCard } from "./OutputItemCard";

function buildWorkbookCellTheme(isDark: boolean) {
  return [
    isDark ? spssDarkHighlight : spssLightHighlight,
    EditorView.theme(
      {
        "&": {
          fontSize: "14px",
          lineHeight: "1.55",
          fontFamily: "'JetBrains Mono', Consolas, monospace",
          backgroundColor: isDark ? "#0F172A" : "#F8FAFC",
          color: isDark ? "#F1F5F9" : "#0F172A",
        },
        ".cm-content": { padding: "8px 10px" },
        ".cm-cursor": { borderLeftColor: isDark ? "#60A5FA" : "#0F4C81" },
      },
      { dark: isDark },
    ),
  ];
}

interface WorkbookSyntaxCellProps {
  node: OutputNode;
  code: string;
  lastRunStatus: string | null;
  isDark: boolean;
  onRun: (nodeId: string) => Promise<void>;
  onDelete: (nodeId: string) => void;
  running: boolean;
}

const WorkbookSyntaxCell: React.FC<WorkbookSyntaxCellProps> = ({
  node,
  code,
  lastRunStatus,
  isDark,
  onRun,
  onDelete,
  running,
}) => {
  const variableList = useAppStore((s) => s.variableList);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const themeCompRef = useRef(new Compartment());
  const varsRef = useRef<string[]>([]);
  const timerRef = useRef<number | null>(null);
  const sentContentsRef = useRef<string[]>([]);
  const suppressSyncRef = useRef(false);
  const onRunRef = useRef(onRun);

  varsRef.current = variableList.map((v) => v.name);
  onRunRef.current = onRun;

  const persistCode = useCallback(
    async (text: string) => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
      sentContentsRef.current = [...sentContentsRef.current.slice(-9), text];
      await tauriApi.updateWorkbookCell(node.id, text);
    },
    [node.id],
  );

  const persistRef = useRef(persistCode);
  persistRef.current = persistCode;

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const themeComp = themeCompRef.current;

    const state = EditorState.create({
      doc: code,
      extensions: [
        history(),
        spssLanguage,
        themeComp.of(buildWorkbookCellTheme(isDark)),
        autocompletion({
          override: [createSpssCompletionSource(() => varsRef.current)],
        }),
        keymap.of([
          {
            key: "Shift-Enter",
            run: () => {
              const txt = viewRef.current?.state.doc.toString() ?? "";
              void persistRef.current(txt).then(() => onRunRef.current(node.id));
              return true;
            },
          },
          ...defaultKeymap,
          ...historyKeymap,
        ]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged && !suppressSyncRef.current) {
            const next = u.state.doc.toString();
            if (timerRef.current !== null) window.clearTimeout(timerRef.current);
            timerRef.current = window.setTimeout(() => {
              timerRef.current = null;
              sentContentsRef.current = [...sentContentsRef.current.slice(-9), next];
              void tauriApi.updateWorkbookCell(node.id, next);
            }, 350);
          }
        }),
      ],
    });

    const view = new EditorView({ state, parent: host });
    viewRef.current = view;
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
        const pending = view.state.doc.toString();
        void tauriApi.updateWorkbookCell(node.id, pending);
      }
      view.destroy();
      viewRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [node.id]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({
      effects: themeCompRef.current.reconfigure(buildWorkbookCellTheme(isDark)),
    });
  }, [isDark]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    const idx = sentContentsRef.current.indexOf(code);
    if (idx !== -1) {
      sentContentsRef.current.splice(idx, 1);
      return;
    }
    const current = view.state.doc.toString();
    if (current !== code) {
      suppressSyncRef.current = true;
      view.dispatch({
        changes: { from: 0, to: current.length, insert: code },
      });
      suppressSyncRef.current = false;
    }
  }, [code]);

  const handleRunClick = async () => {
    const current = viewRef.current?.state.doc.toString() ?? code;
    if (timerRef.current !== null || current !== code) {
      await persistCode(current);
    }
    await onRun(node.id);
  };

  return (
    <div
      id={`out-node-${node.id}`}
      className="overflow-hidden rounded-sm border"
      style={{
        backgroundColor: "var(--snv-surface)",
        borderColor: "var(--snv-border)",
      }}
    >
      <div
        className="flex items-center justify-between border-b px-2.5 py-1 text-[12.5px]"
        style={{
          backgroundColor: "var(--snv-chrome-bg)",
          borderColor: "var(--snv-border)",
        }}
      >
        <div className="flex items-center gap-1.5 font-semibold text-[#7C3AED]">
          <Code2 className="h-3.5 w-3.5" />
          <span>SPSS Syntax Cell</span>
          {lastRunStatus && (
            <span className="font-mono font-normal text-emerald-700 dark:text-emerald-400">— {lastRunStatus}</span>
          )}
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            disabled={running}
            onClick={() => void handleRunClick()}
            className="flex items-center gap-1 rounded-sm px-2 py-0.5 text-[12.5px] font-medium text-white disabled:opacity-50"
            style={{ backgroundColor: "var(--snv-accent)" }}
            title="Run Cell (Shift+Enter)"
          >
            {running ? <Loader2 className="h-3 w-3 animate-spin" /> : <Play className="h-3 w-3" />}
            <span>Run Cell</span>
          </button>
          <button
            type="button"
            onClick={() => onDelete(node.id)}
            className="rounded-sm p-1 text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-950/50"
            title="Delete Syntax Cell"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
      <div ref={hostRef} />
    </div>
  );
};

interface WorkbookNoteCellProps {
  node: OutputNode;
  markdown: string;
  onDelete: (nodeId: string) => void;
}

const WorkbookNoteCell: React.FC<WorkbookNoteCellProps> = ({ node, markdown, onDelete }) => {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(markdown);

  useEffect(() => {
    setDraft(markdown);
  }, [markdown]);

  const saveEdit = async () => {
    setEditing(false);
    if (draft !== markdown) {
      await tauriApi.updateWorkbookCell(node.id, draft);
    }
  };

  const cancelEdit = () => {
    setDraft(markdown);
    setEditing(false);
  };

  return (
    <div
      id={`out-node-${node.id}`}
      className="rounded-sm border"
      style={{
        backgroundColor: "var(--snv-surface)",
        borderColor: "var(--snv-border)",
      }}
    >
      <div
        className="flex items-center justify-between border-b px-2.5 py-1 text-[12.5px]"
        style={{
          backgroundColor: "var(--snv-surface-muted)",
          borderColor: "var(--snv-border-subtle)",
        }}
      >
        <div className="flex items-center gap-1.5 font-semibold text-amber-700">
          <StickyNote className="h-3.5 w-3.5" />
          <span>Research Note (Markdown)</span>
          {editing && (
            <span className="font-normal text-xs text-[var(--snv-text-subtle)]">
              (Ctrl+Enter simpan · Esc batal)
            </span>
          )}
        </div>
        <div className="flex items-center gap-1">
          {editing ? (
            <button
              type="button"
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => void saveEdit()}
              className="flex items-center gap-1 rounded-sm px-2 py-0.5 text-[12.5px] font-medium text-white"
              style={{ backgroundColor: "var(--snv-accent)" }}
            >
              <Check className="h-3 w-3" />
              <span>Done</span>
            </button>
          ) : (
            <button
              type="button"
              onClick={() => setEditing(true)}
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Pencil className="h-3 w-3" />
              <span>Edit</span>
            </button>
          )}
          <button
            type="button"
            onClick={() => onDelete(node.id)}
            className="rounded-sm p-1 text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-950/50"
            title="Delete Note Cell"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <div className="p-3 text-[12.5px]">
        {editing ? (
          <textarea
            rows={5}
            autoFocus
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={() => void saveEdit()}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                e.preventDefault();
                void saveEdit();
              } else if (e.key === "Escape") {
                e.preventDefault();
                cancelEdit();
              }
            }}
            className="w-full rounded-sm border p-2 font-mono text-[12px]"
            style={{
              backgroundColor: "var(--snv-surface)",
              borderColor: "var(--snv-accent)",
            }}
          />
        ) : (
          <div className="space-y-1.5" onDoubleClick={() => setEditing(true)}>
            {markdown.split("\n").map((line, idx) => {
              const t = line.trim();
              if (!t) return <div key={idx} className="h-1" />;
              if (t.startsWith("# ")) {
                return (
                  <h3 key={idx} className="text-[14.5px] font-bold" style={{ color: "var(--snv-accent)" }}>
                    {t.slice(2)}
                  </h3>
                );
              }
              if (t.startsWith("## ")) {
                return (
                  <h4 key={idx} className="text-[13px] font-semibold">
                    {t.slice(3)}
                  </h4>
                );
              }
              if (t.startsWith("- ")) {
                return (
                  <div key={idx} className="flex gap-2 pl-2">
                    <span>•</span>
                    <span>{t.slice(2)}</span>
                  </div>
                );
              }
              return <p key={idx}>{t}</p>;
            })}
          </div>
        )}
      </div>
    </div>
  );
};

interface WorkbookCanvasProps {
  nodes: OutputNode[];
  isDark: boolean;
  onOpenPivotEditor: (nodeId: string, activeLayers: number[]) => void;
}

export const WorkbookCanvas: React.FC<WorkbookCanvasProps> = ({
  nodes,
  isDark,
  onOpenPivotEditor,
}) => {
  const pushToast = useAppStore((s) => s.pushToast);
  const [runningIds, setRunningIds] = useState<Record<string, boolean>>({});
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});

  const runSyntaxCell = async (nodeId: string) => {
    setRunningIds((p) => ({ ...p, [nodeId]: true }));
    try {
      await tauriApi.runWorkbookSyntaxCell(nodeId);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    } finally {
      setRunningIds((p) => ({ ...p, [nodeId]: false }));
    }
  };

  const runAllSyntaxCells = async () => {
    const syntaxNodes = nodes.filter((n) => n.kind.kind === "workbook_syntax");
    if (syntaxNodes.length === 0) {
      pushToast("Belum ada Syntax Cell di Workbook ini.", "info");
      return;
    }
    for (const sn of syntaxNodes) {
      await runSyntaxCell(sn.id);
    }
  };

  const handleDelete = (nodeId: string) => {
    void tauriApi.deleteOutputNodes([nodeId]);
  };

  return (
    <div
      className="flex-1 overflow-y-auto p-5"
      style={{ backgroundColor: "var(--snv-surface-muted)" }}
    >
      <div className="mx-auto max-w-4xl space-y-3 pb-12">
        {/* Floating Action Bar */}
        <div
          className="sticky top-0 z-10 flex flex-wrap items-center justify-between gap-2 rounded-sm border px-3 py-1.5 shadow-xs"
          style={{
            backgroundColor: "var(--snv-surface)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-1.5 text-[13px]">
            <button
              type="button"
              onClick={() =>
                void tauriApi.addWorkbookCell("note", "## Catatan Analisis\n\nTulis interpretasi temuan di sini...")
              }
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Plus className="h-3.5 w-3.5 text-amber-600" />
              <span>Add Note</span>
            </button>
            <button
              type="button"
              onClick={() =>
                void tauriApi.addWorkbookCell(
                  "syntax",
                  "* Tulis perintah SPSS di sini (Shift+Enter untuk run).\nTITLE 'Workbook Analysis'.\nEXECUTE.",
                )
              }
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Plus className="h-3.5 w-3.5 text-[#7C3AED]" />
              <span>Add Syntax</span>
            </button>
          </div>

          <button
            type="button"
            onClick={() => void runAllSyntaxCells()}
            className="flex items-center gap-1 rounded-sm px-2.5 py-0.5 text-[13px] font-medium text-white"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            <PlaySquare className="h-3.5 w-3.5" />
            <span>Run All Syntax Cells</span>
          </button>
        </div>

        {nodes.length === 0 ? (
          <div
            className="rounded-sm border p-6 text-center text-[12px]"
            style={{
              backgroundColor: "var(--snv-surface)",
              borderColor: "var(--snv-border)",
              color: "var(--snv-text-muted)",
            }}
          >
            Workbook masih kosong. Klik <strong>+ Add Note</strong>, <strong>+ Add Syntax</strong>,
            atau <strong>Load Sample Output</strong> di toolbar.
          </div>
        ) : (
          nodes
            .filter((n) => n.visible)
            .map((node) => {
              if (node.kind.kind === "workbook_note") {
                return (
                  <WorkbookNoteCell
                    key={node.id}
                    node={node}
                    markdown={node.kind.markdown}
                    onDelete={handleDelete}
                  />
                );
              }
              if (node.kind.kind === "workbook_syntax") {
                return (
                  <WorkbookSyntaxCell
                    key={node.id}
                    node={node}
                    code={node.kind.code}
                    lastRunStatus={node.kind.last_run_status}
                    isDark={isDark}
                    onRun={runSyntaxCell}
                    onDelete={handleDelete}
                    running={Boolean(runningIds[node.id])}
                  />
                );
              }
              if (node.kind.kind === "procedure_group") {
                const isCollapsed = Boolean(collapsedGroups[node.id]);
                return (
                  <div
                    key={node.id}
                    id={`out-node-${node.id}`}
                    className="rounded-sm border"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  >
                    <div
                      className="flex items-center justify-between border-b px-3 py-1.5 text-[12px]"
                      style={{
                        backgroundColor: "var(--snv-chrome-bg)",
                        borderColor: "var(--snv-border-subtle)",
                      }}
                    >
                      <button
                        type="button"
                        onClick={() =>
                          setCollapsedGroups((p) => ({ ...p, [node.id]: !p[node.id] }))
                        }
                        className="flex items-center gap-1.5 font-semibold"
                        style={{ color: "var(--snv-accent)" }}
                      >
                        {isCollapsed ? (
                          <ChevronRight className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronDown className="h-3.5 w-3.5" />
                        )}
                        <span>{node.label}</span>
                      </button>
                      <div className="flex items-center gap-2 text-xs text-[var(--snv-text-subtle)]">
                        <span className="font-mono">
                          {node.kind.procedure_id} · {node.kind.execution_time_ms}ms
                        </span>
                        <button
                          type="button"
                          onClick={() => handleDelete(node.id)}
                          className="text-red-600 dark:text-red-400 hover:underline"
                          title="Delete Output Group"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>
                    {!isCollapsed && (
                      <div className="space-y-3 p-3">
                        {node.kind.children
                          .filter((c) => c.visible)
                          .map((ch) =>
                            ch.kind.kind === "item" ? (
                              <OutputItemCard
                                key={ch.id}
                                nodeId={ch.id}
                                item={ch.kind.item}
                                onOpenPivotEditor={onOpenPivotEditor}
                              />
                            ) : null,
                          )}
                      </div>
                    )}
                  </div>
                );
              }
              if (node.kind.kind === "item") {
                return (
                  <OutputItemCard
                    key={node.id}
                    nodeId={node.id}
                    item={node.kind.item}
                    onOpenPivotEditor={onOpenPivotEditor}
                  />
                );
              }
              return null;
            })
        )}
      </div>
    </div>
  );
};
