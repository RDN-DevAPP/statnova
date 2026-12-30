import React, { useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  BarChart3,
  ChevronDown,
  ChevronRight,
  Code2,
  Eye,
  EyeOff,
  FileText,
  Folder,
  FolderOpen,
  Heading,
  Pencil,
  StickyNote,
  Table,
  Trash2,
} from "lucide-react";
import type { MoveDirection, OutputNode } from "../../types/ipc";

interface OutputOutlineTreeProps {
  nodes: OutputNode[];
  selectedIds: string[];
  onSelect: (id: string, multi: boolean) => void;
  onToggleVisibility: (id: string, visible: boolean) => void;
  onRename: (id: string, newLabel: string) => void;
  onMove: (id: string, direction: MoveDirection) => void;
  onDelete: (ids: string[]) => void;
}

function NodeIcon({ node, expanded }: { node: OutputNode; expanded?: boolean }) {
  switch (node.kind.kind) {
    case "procedure_group":
      return expanded ? (
        <FolderOpen className="h-3.5 w-3.5 shrink-0 text-[#D97706]" />
      ) : (
        <Folder className="h-3.5 w-3.5 shrink-0 text-[#D97706]" />
      );
    case "workbook_note":
      return <StickyNote className="h-3.5 w-3.5 shrink-0 text-amber-600" />;
    case "workbook_syntax":
      return <Code2 className="h-3.5 w-3.5 shrink-0 text-[#7C3AED]" />;
    case "item":
      switch (node.kind.item.type) {
        case "pivot_table":
          return <Table className="h-3.5 w-3.5 shrink-0 text-[var(--snv-accent-text)]" />;
        case "chart":
          return <BarChart3 className="h-3.5 w-3.5 shrink-0 text-[#0F766E]" />;
        case "warning":
          return <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-600" />;
        case "title":
          return <Heading className="h-3.5 w-3.5 shrink-0 text-sky-600" />;
        default:
          return <FileText className="h-3.5 w-3.5 shrink-0 text-[var(--snv-text-subtle)]" />;
      }
  }
}

export const OutputOutlineTree: React.FC<OutputOutlineTreeProps> = ({
  nodes,
  selectedIds,
  onSelect,
  onToggleVisibility,
  onRename,
  onMove,
  onDelete,
}) => {
  const [collapsedMap, setCollapsedMap] = useState<Record<string, boolean>>({});
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draftLabel, setDraftLabel] = useState("");

  const toggleExpand = (id: string) => {
    setCollapsedMap((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const startRename = (node: OutputNode) => {
    setEditingId(node.id);
    setDraftLabel(node.label);
  };

  const commitRename = () => {
    if (editingId && draftLabel.trim()) {
      onRename(editingId, draftLabel.trim());
    }
    setEditingId(null);
  };

  const renderNode = (node: OutputNode, depth: number) => {
    const isGroup = node.kind.kind === "procedure_group";
    const expanded = !collapsedMap[node.id];
    const isSelected = selectedIds.includes(node.id);

    return (
      <div key={node.id}>
        <div
          onClick={(e) => onSelect(node.id, e.ctrlKey || e.metaKey)}
          className="group flex cursor-pointer items-center gap-1 rounded-sm px-1 py-0.5 text-[13px] hover:bg-[var(--snv-chrome-hover)]"
          style={{
            paddingLeft: `${depth * 14 + 4}px`,
            backgroundColor: isSelected ? "var(--snv-chrome-active)" : undefined,
            opacity: node.visible ? 1 : 0.48,
          }}
        >
          {isGroup ? (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                toggleExpand(node.id);
              }}
              className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              {expanded ? (
                <ChevronDown className="h-3 w-3 shrink-0" />
              ) : (
                <ChevronRight className="h-3 w-3 shrink-0" />
              )}
            </button>
          ) : (
            <span className="inline-block w-4 shrink-0" />
          )}

          <NodeIcon node={node} expanded={expanded} />

          {editingId === node.id ? (
            <input
              type="text"
              autoFocus
              value={draftLabel}
              onClick={(e) => e.stopPropagation()}
              onChange={(e) => setDraftLabel(e.target.value)}
              onBlur={commitRename}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitRename();
                if (e.key === "Escape") setEditingId(null);
              }}
              className="h-5 flex-1 rounded-sm border px-1 text-[12.5px]"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-accent)",
              }}
            />
          ) : (
            <span
              className={`flex-1 truncate ${isGroup ? "font-semibold" : ""}`}
              title={node.label}
              onDoubleClick={(e) => {
                e.stopPropagation();
                startRename(node);
              }}
            >
              {node.label}
            </span>
          )}

          {/* Hover quick actions */}
          <div className="flex shrink-0 items-center gap-0.5 opacity-60 group-hover:opacity-100">
            <button
              type="button"
              title={node.visible ? "Hide in Output" : "Show in Output"}
              onClick={(e) => {
                e.stopPropagation();
                onToggleVisibility(node.id, !node.visible);
              }}
              className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              {node.visible ? (
                <Eye className="h-3 w-3" />
              ) : (
                <EyeOff className="h-3 w-3 text-amber-600" />
              )}
            </button>
            <button
              type="button"
              title="Rename"
              onClick={(e) => {
                e.stopPropagation();
                startRename(node);
              }}
              className="hidden rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)] group-hover:inline-flex"
            >
              <Pencil className="h-3 w-3" />
            </button>
            <button
              type="button"
              title="Move Up"
              onClick={(e) => {
                e.stopPropagation();
                onMove(node.id, "up");
              }}
              className="hidden rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)] group-hover:inline-flex"
            >
              <ArrowUp className="h-3 w-3" />
            </button>
            <button
              type="button"
              title="Move Down"
              onClick={(e) => {
                e.stopPropagation();
                onMove(node.id, "down");
              }}
              className="hidden rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)] group-hover:inline-flex"
            >
              <ArrowDown className="h-3 w-3" />
            </button>
            <button
              type="button"
              title="Delete"
              onClick={(e) => {
                e.stopPropagation();
                onDelete([node.id]);
              }}
              className="hidden rounded-sm p-0.5 text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-950/50 group-hover:inline-flex"
            >
              <Trash2 className="h-3 w-3" />
            </button>
          </div>
        </div>

        {isGroup && expanded && node.kind.kind === "procedure_group" && (
          <div>{node.kind.children.map((ch) => renderNode(ch, depth + 1))}</div>
        )}
      </div>
    );
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <div
        className="flex items-center justify-between border-b px-2.5 py-1.5 text-[12.5px] font-semibold uppercase tracking-wider"
        style={{
          borderColor: "var(--snv-border)",
          color: "var(--snv-text-subtle)",
        }}
      >
        <span>Outline ({nodes.length})</span>
        {selectedIds.length > 0 && (
          <button
            type="button"
            onClick={() => onDelete(selectedIds)}
            className="flex items-center gap-0.5 rounded-sm px-1 text-xs font-normal normal-case text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-950/50"
            title="Delete selected items"
          >
            <Trash2 className="h-3 w-3" />
            <span>Delete ({selectedIds.length})</span>
          </button>
        )}
      </div>

      <div className="flex-1 overflow-y-auto p-1">
        {nodes.length === 0 ? (
          <div className="p-2 text-[12.5px] text-[var(--snv-text-subtle)]">
            Dokumen output kosong. Klik <strong>Load Sample Output</strong> atau jalankan sintaks
            dari Syntax Editor.
          </div>
        ) : (
          nodes.map((n) => renderNode(n, 0))
        )}
      </div>
    </div>
  );
};
