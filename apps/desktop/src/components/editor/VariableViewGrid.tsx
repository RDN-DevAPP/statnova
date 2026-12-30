import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  CellStyleModule,
  ClientSideRowModelModule,
  ColumnApiModule,
  ModuleRegistry,
  NumberEditorModule,
  RowApiModule,
  RowDragModule,
  ScrollApiModule,
  SelectEditorModule,
  TextEditorModule,
  colorSchemeDark,
  colorSchemeLight,
  themeQuartz,
  type CellContextMenuEvent,
  type CellDoubleClickedEvent,
  type CellFocusedEvent,
  type CellValueChangedEvent,
  type ColDef,
  type GridApi,
  type GridReadyEvent,
  type ICellRendererParams,
  type RowDragEndEvent,
} from "ag-grid-community";
import { AgGridReact } from "ag-grid-react";
import { useAppStore } from "../../store/useAppStore";
import type {
  Alignment,
  MeasureLevel,
  MissingValues,
  VariableMetadata,
  VariableRole,
  VariableType,
} from "../../types/ipc";
import { MeasureIcon } from "./MeasureIcon";

ModuleRegistry.registerModules([
  ClientSideRowModelModule,
  TextEditorModule,
  NumberEditorModule,
  SelectEditorModule,
  CellStyleModule,
  RowDragModule,
  ColumnApiModule,
  RowApiModule,
  ScrollApiModule,
]);

interface VariableGridRow {
  __isPhantom: boolean;
  __rowIndex: number;
  meta: VariableMetadata | null;
}

function formatVarTypeName(t: VariableType): string {
  switch (t.kind) {
    case "numeric":
      return "Numeric";
    case "comma":
      return "Comma";
    case "dot":
      return "Dot";
    case "scientific":
      return "Scientific";
    case "date":
      return "Date";
    case "dollar":
      return "Dollar";
    case "custom_currency":
      return `CC${String.fromCharCode(64 + t.id)}`;
    case "string":
      return "String";
    case "restricted_numeric":
      return "Restricted";
  }
}

function formatValueLabelsSummary(v: VariableMetadata): string {
  if (v.value_labels.length === 0) return "None";
  const first = v.value_labels[0];
  const base = `{${String(first.key.value)}, ${first.label}}`;
  return v.value_labels.length > 1 ? `${base}... (${v.value_labels.length})` : base;
}

function formatMissingSummary(m: MissingValues): string {
  switch (m.kind) {
    case "none":
      return "None";
    case "discrete_numeric":
    case "discrete_string":
      return m.value.map(String).join(", ");
    case "range_numeric": {
      const lo = m.value.low ?? "LO";
      const hi = m.value.high ?? "HI";
      const extra = m.value.discrete !== null ? `, ${m.value.discrete}` : "";
      return `${lo} THRU ${hi}${extra}`;
    }
  }
}

export const VariableViewGrid: React.FC = () => {
  const variableList = useAppStore((s) => s.variableList);
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const scrollRequest = useAppStore((s) => s.scrollRequest);
  const activeTab = useAppStore((s) => s.activeTab);

  const setFocusedCell = useAppStore((s) => s.setFocusedCell);
  const insertVariableAtFocused = useAppStore((s) => s.insertVariableAtFocused);
  const deleteVariable = useAppStore((s) => s.deleteVariable);
  const renameVariable = useAppStore((s) => s.renameVariable);
  const updateVariableMetadata = useAppStore((s) => s.updateVariableMetadata);
  const changeVariableType = useAppStore((s) => s.changeVariableType);
  const reorderVariables = useAppStore((s) => s.reorderVariables);
  const jumpToVariableInView = useAppStore((s) => s.jumpToVariableInView);
  const openVariableModal = useAppStore((s) => s.openVariableModal);
  const pushToast = useAppStore((s) => s.pushToast);

  const gridApiRef = useRef<GridApi<VariableGridRow> | null>(null);
  const [ctxMenu, setCtxMenu] = useState<{ x: number; y: number; varName: string | null } | null>(
    null,
  );

  const gridTheme = useMemo(() => {
    const scheme = uiPrefs.theme === "modern_dark" ? colorSchemeDark : colorSchemeLight;
    return themeQuartz.withPart(scheme).withParams({
      headerHeight: 34,
      rowHeight: 32,
      cellHorizontalPadding: 8,
      fontSize: 13.5,
      borderRadius: 0,
      wrapperBorderRadius: 0,
      columnBorder: uiPrefs.show_gridlines,
      rowBorder: uiPrefs.show_gridlines,
    });
  }, [uiPrefs.theme, uiPrefs.show_gridlines]);

  const rowData = useMemo<VariableGridRow[]>(() => {
    const real: VariableGridRow[] = variableList.map((meta, idx) => ({
      __isPhantom: false,
      __rowIndex: idx,
      meta,
    }));
    real.push({
      __isPhantom: true,
      __rowIndex: variableList.length,
      meta: null,
    });
    return real;
  }, [variableList]);

  const colDefs = useMemo<ColDef<VariableGridRow>[]>(() => {
    const openDialogButton = (
      text: string,
      onOpen: () => void,
    ) => (
      <div className="flex h-full w-full items-center justify-between gap-1">
        <span className="truncate">{text}</span>
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onOpen();
          }}
          className="shrink-0 rounded border px-1.5 text-xs font-bold leading-4 hover:bg-[var(--snv-chrome-hover)]"
          style={{
            borderColor: "var(--snv-border)",
            backgroundColor: "var(--snv-chrome-bg)",
          }}
        >
          ...
        </button>
      </div>
    );

    return [
      {
        colId: "__idx",
        headerName: "",
        width: 56,
        pinned: "left",
        editable: false,
        sortable: false,
        rowDrag: (p) => !p.data?.__isPhantom,
        cellStyle: {
          backgroundColor: "var(--snv-header-bg)",
          color: "var(--snv-text-subtle)",
          textAlign: "right",
        },
        valueGetter: (p) => (p.data?.__isPhantom ? "" : (p.data?.__rowIndex ?? 0) + 1),
      },
      {
        colId: "name",
        headerName: "Name",
        width: 130,
        editable: true,
        cellClass: "font-semibold",
        valueGetter: (p) => p.data?.meta?.name ?? "",
      },
      {
        colId: "type",
        headerName: "Type",
        width: 118,
        editable: false,
        cellRenderer: (p: ICellRendererParams<VariableGridRow>) => {
          const m = p.data?.meta;
          if (!m) return null;
          return openDialogButton(formatVarTypeName(m.var_type), () =>
            openVariableModal("type", m.name),
          );
        },
      },
      {
        colId: "width",
        headerName: "Width",
        width: 72,
        editable: (p) => !p.data?.__isPhantom,
        cellClass: "text-right tabular-nums",
        valueGetter: (p) => p.data?.meta?.width ?? "",
      },
      {
        colId: "decimals",
        headerName: "Decimals",
        width: 78,
        editable: (p) => !p.data?.__isPhantom && p.data?.meta?.var_type.kind !== "string",
        cellClass: "text-right tabular-nums",
        valueGetter: (p) => p.data?.meta?.decimals ?? "",
      },
      {
        colId: "label",
        headerName: "Label",
        width: 210,
        editable: (p) => !p.data?.__isPhantom,
        valueGetter: (p) => p.data?.meta?.label ?? "",
      },
      {
        colId: "values",
        headerName: "Values",
        width: 165,
        editable: false,
        cellRenderer: (p: ICellRendererParams<VariableGridRow>) => {
          const m = p.data?.meta;
          if (!m) return null;
          return openDialogButton(formatValueLabelsSummary(m), () =>
            openVariableModal("values", m.name),
          );
        },
      },
      {
        colId: "missing",
        headerName: "Missing",
        width: 120,
        editable: false,
        cellRenderer: (p: ICellRendererParams<VariableGridRow>) => {
          const m = p.data?.meta;
          if (!m) return null;
          return openDialogButton(formatMissingSummary(m.missing_values), () =>
            openVariableModal("missing", m.name),
          );
        },
      },
      {
        colId: "columns",
        headerName: "Columns",
        width: 78,
        editable: (p) => !p.data?.__isPhantom,
        cellClass: "text-right tabular-nums",
        valueGetter: (p) => p.data?.meta?.columns ?? "",
      },
      {
        colId: "align",
        headerName: "Align",
        width: 88,
        editable: (p) => !p.data?.__isPhantom,
        cellEditor: "agSelectCellEditor",
        cellEditorParams: { values: ["left", "right", "center"] },
        valueGetter: (p) => p.data?.meta?.align ?? "",
        valueFormatter: (p) =>
          p.value ? String(p.value).charAt(0).toUpperCase() + String(p.value).slice(1) : "",
      },
      {
        colId: "measure",
        headerName: "Measure",
        width: 112,
        editable: (p) => !p.data?.__isPhantom,
        cellEditor: "agSelectCellEditor",
        cellEditorParams: { values: ["scale", "ordinal", "nominal", "unknown"] },
        valueGetter: (p) => p.data?.meta?.measure ?? "",
        cellRenderer: (p: ICellRendererParams<VariableGridRow>) => {
          const m = p.data?.meta;
          if (!m) return null;
          const cap = m.measure.charAt(0).toUpperCase() + m.measure.slice(1);
          return (
            <div className="flex h-full items-center gap-1.5">
              <MeasureIcon measure={m.measure} varType={m.var_type} size={13} />
              <span>{cap}</span>
            </div>
          );
        },
      },
      {
        colId: "role",
        headerName: "Role",
        width: 96,
        editable: (p) => !p.data?.__isPhantom,
        cellEditor: "agSelectCellEditor",
        cellEditorParams: {
          values: ["input", "target", "both", "none", "partition", "split"],
        },
        valueGetter: (p) => p.data?.meta?.role ?? "",
        valueFormatter: (p) =>
          p.value ? String(p.value).charAt(0).toUpperCase() + String(p.value).slice(1) : "",
      },
    ];
  }, [openVariableModal]);

  useEffect(() => {
    if (!scrollRequest || activeTab !== "variable") return;
    const api = gridApiRef.current;
    if (!api) return;
    const targetRow = scrollRequest.varName
      ? variableList.findIndex((v) => v.name === scrollRequest.varName)
      : scrollRequest.rowIndex;
    if (targetRow >= 0) {
      api.ensureIndexVisible(targetRow, "middle");
      api.setFocusedCell(targetRow, "name");
    }
  }, [scrollRequest, activeTab, variableList]);

  useEffect(() => {
    if (!ctxMenu) return;
    const close = () => setCtxMenu(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [ctxMenu]);

  const onGridReady = (e: GridReadyEvent<VariableGridRow>) => {
    gridApiRef.current = e.api;
  };

  const onCellFocused = (e: CellFocusedEvent<VariableGridRow>) => {
    if (e.rowIndex == null) return;
    const meta = variableList[e.rowIndex];
    setFocusedCell({
      rowIndex: e.rowIndex,
      colIndex: 1,
      varName: meta?.name ?? null,
      rawText: meta?.name ?? "",
      displayText: meta?.name ?? "",
    });
  };

  const onCellValueChanged = (e: CellValueChangedEvent<VariableGridRow>) => {
    const row = e.data;
    const colId = e.column.getColId();
    if (!row) return;

    if (row.__isPhantom && colId === "name") {
      const nextName = String(e.newValue ?? "").trim();
      if (nextName) {
        void insertVariableAtFocused(nextName);
      }
      return;
    }

    const meta = row.meta;
    if (!meta) return;

    void (async () => {
      switch (colId) {
        case "name": {
          const nextName = String(e.newValue ?? "").trim();
          if (nextName && nextName !== meta.name) {
            const ok = await renameVariable(meta.name, nextName);
            if (!ok) gridApiRef.current?.refreshCells({ force: true });
          }
          return;
        }
        case "width": {
          const w = Number.parseInt(String(e.newValue ?? ""), 10);
          if (!Number.isFinite(w) || w < 1) {
            pushToast("Width harus berupa bilangan bulat >= 1", "warning");
            gridApiRef.current?.refreshCells({ force: true });
            return;
          }
          const nextType: VariableType =
            meta.var_type.kind === "string"
              ? { kind: "string", max_bytes: Math.min(32767, w) }
              : meta.var_type;
          const ok = await changeVariableType(meta.name, nextType, w, meta.decimals);
          if (!ok) gridApiRef.current?.refreshCells({ force: true });
          return;
        }
        case "decimals": {
          const d = Number.parseInt(String(e.newValue ?? ""), 10);
          if (!Number.isFinite(d) || d < 0 || d > 16) {
            pushToast("Decimals harus antara 0 sampai 16", "warning");
            gridApiRef.current?.refreshCells({ force: true });
            return;
          }
          const ok = await changeVariableType(meta.name, meta.var_type, meta.width, d);
          if (!ok) gridApiRef.current?.refreshCells({ force: true });
          return;
        }
        case "label": {
          const lbl = String(e.newValue ?? "").trim();
          await updateVariableMetadata(meta.name, {
            ...meta,
            label: lbl === "" ? null : lbl,
          });
          return;
        }
        case "columns": {
          const c = Number.parseInt(String(e.newValue ?? ""), 10);
          if (!Number.isFinite(c) || c < 1 || c > 255) {
            pushToast("Columns harus antara 1 sampai 255", "warning");
            gridApiRef.current?.refreshCells({ force: true });
            return;
          }
          await updateVariableMetadata(meta.name, { ...meta, columns: c });
          return;
        }
        case "align":
          await updateVariableMetadata(meta.name, {
            ...meta,
            align: e.newValue as Alignment,
          });
          return;
        case "measure":
          await updateVariableMetadata(meta.name, {
            ...meta,
            measure: e.newValue as MeasureLevel,
          });
          return;
        case "role":
          await updateVariableMetadata(meta.name, {
            ...meta,
            role: e.newValue as VariableRole,
          });
          return;
      }
    })();
  };

  const onCellDoubleClicked = (e: CellDoubleClickedEvent<VariableGridRow>) => {
    const colId = e.column.getColId();
    const meta = e.data?.meta;
    if (!meta) return;
    if (colId === "__idx") {
      jumpToVariableInView(meta.name, "data");
    } else if (colId === "type") {
      openVariableModal("type", meta.name);
    } else if (colId === "values") {
      openVariableModal("values", meta.name);
    } else if (colId === "missing") {
      openVariableModal("missing", meta.name);
    }
  };

  const onRowDragEnd = (e: RowDragEndEvent<VariableGridRow>) => {
    const ordered: string[] = [];
    e.api.forEachNode((node) => {
      if (node.data && !node.data.__isPhantom && node.data.meta) {
        ordered.push(node.data.meta.name);
      }
    });
    if (ordered.length === variableList.length) {
      void reorderVariables(ordered);
    }
  };

  const onCellContextMenu = (e: CellContextMenuEvent<VariableGridRow>) => {
    const mev = e.event as MouseEvent | undefined;
    if (!mev) return;
    mev.preventDefault();
    setCtxMenu({
      x: mev.clientX,
      y: mev.clientY,
      varName: e.data?.meta?.name ?? null,
    });
  };

  return (
    <div className="relative flex-1 overflow-hidden">
      <AgGridReact<VariableGridRow>
        theme={gridTheme}
        rowData={rowData}
        columnDefs={colDefs}
        rowDragManaged={true}
        animateRows={true}
        getRowId={(p) => (p.data.__isPhantom ? "__phantom_var" : p.data.meta?.name ?? String(p.data.__rowIndex))}
        stopEditingWhenCellsLoseFocus={true}
        preventDefaultOnContextMenu={true}
        onGridReady={onGridReady}
        onCellFocused={onCellFocused}
        onCellValueChanged={onCellValueChanged}
        onCellDoubleClicked={onCellDoubleClicked}
        onRowDragEnd={onRowDragEnd}
        onCellContextMenu={onCellContextMenu}
      />

      {ctxMenu && (
        <div
          onMouseDown={(e) => e.stopPropagation()}
          className="fixed z-50 min-w-[200px] rounded border py-1 text-[12px]"
          style={{
            left: Math.min(ctxMenu.x, window.innerWidth - 220),
            top: Math.min(ctxMenu.y, window.innerHeight - 160),
            backgroundColor: "var(--snv-surface)",
            borderColor: "var(--snv-border)",
            color: "var(--snv-text)",
            boxShadow: "var(--snv-menu-shadow)",
          }}
        >
          <button
            type="button"
            onClick={() => {
              setCtxMenu(null);
              void insertVariableAtFocused();
            }}
            className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
          >
            Insert Variable
          </button>
          {ctxMenu.varName && (
            <>
              <button
                type="button"
                onClick={() => {
                  const name = ctxMenu.varName!;
                  setCtxMenu(null);
                  jumpToVariableInView(name, "data");
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Go to Data View
              </button>
              <button
                type="button"
                onClick={() => {
                  const name = ctxMenu.varName!;
                  setCtxMenu(null);
                  void deleteVariable(name);
                }}
                className="flex w-full px-3 py-1.5 text-left text-red-600 dark:text-red-400 hover:bg-[var(--snv-chrome-hover)]"
              >
                Clear / Delete Variable '{ctxMenu.varName}'
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
};
