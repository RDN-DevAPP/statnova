import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  CellStyleModule,
  ColumnApiModule,
  CustomEditorModule,
  InfiniteRowModelModule,
  ModuleRegistry,
  RenderApiModule,
  RowApiModule,
  ScrollApiModule,
  TextEditorModule,
  TooltipModule,
  colorSchemeDark,
  colorSchemeLight,
  themeQuartz,
  type CellContextMenuEvent,
  type CellFocusedEvent,
  type CellKeyDownEvent,
  type CellStyle,
  type CellValueChangedEvent,
  type ColDef,
  type GridApi,
  type GridReadyEvent,
  type ICellEditorParams,
  type IDatasource,
  type IGetRowsParams,
  type IHeaderParams,
} from "ag-grid-community";
import { AgGridReact } from "ag-grid-react";
import { tauriApi } from "../../lib/tauriApi";
import {
  cellDisplayFormattedText,
  cellDisplayRawText,
  useAppStore,
} from "../../store/useAppStore";
import type { CellDisplayValue, VariableMetadata } from "../../types/ipc";
import { MeasureIcon } from "./MeasureIcon";

ModuleRegistry.registerModules([
  InfiniteRowModelModule,
  TextEditorModule,
  CustomEditorModule,
  CellStyleModule,
  ColumnApiModule,
  RowApiModule,
  ScrollApiModule,
  RenderApiModule,
  TooltipModule,
]);

interface DataGridRow {
  __rowIndex: number;
  __cells: CellDisplayValue[];
  __isPhantom: boolean;
}

interface ContextMenuState {
  x: number;
  y: number;
  kind: "cell" | "row" | "header";
  rowIndex?: number;
  colIndex?: number;
  varName?: string;
}

// ---------------------------------------------------------------------------
// Custom AG Grid Header & Value-Label Editor Components
// ---------------------------------------------------------------------------

interface VarHeaderExtraParams {
  meta?: VariableMetadata;
  colIndex: number;
  isPhantom: boolean;
  onJumpToVariableView: (varName: string) => void;
  onHeaderContextMenu: (e: React.MouseEvent, meta: VariableMetadata, colIndex: number) => void;
}

const DataVariableHeader: React.FC<IHeaderParams & VarHeaderExtraParams> = ({
  displayName,
  meta,
  colIndex,
  isPhantom,
  onJumpToVariableView,
  onHeaderContextMenu,
}) => {
  if (isPhantom || !meta) {
    return (
      <div
        className="flex h-full w-full items-center justify-center italic opacity-50 select-none"
        title="Kolom kosong — ketik nilai di sel untuk membuat variabel baru"
      >
        var
      </div>
    );
  }
  return (
    <div
      className="flex h-full w-full cursor-pointer items-center gap-1.5 overflow-hidden select-none"
      title={meta.label ? `${meta.name}: ${meta.label}` : meta.name}
      onDoubleClick={() => onJumpToVariableView(meta.name)}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onHeaderContextMenu(e, meta, colIndex);
      }}
    >
      <MeasureIcon measure={meta.measure} varType={meta.var_type} size={13} />
      <span className="truncate font-semibold">{displayName}</span>
    </div>
  );
};

interface ValueLabelEditorParams extends ICellEditorParams<DataGridRow> {
  meta?: VariableMetadata;
}

const ValueLabelCellEditor = React.forwardRef<unknown, ValueLabelEditorParams>(
  ({ value, meta, stopEditing }, ref) => {
    const [text, setText] = useState<string>(value != null ? String(value) : "");
    const textRef = useRef(text);
    textRef.current = text;
    const inputRef = useRef<HTMLInputElement>(null);

    React.useImperativeHandle(ref, () => ({
      getValue: () => textRef.current,
    }));

    useEffect(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    }, []);

    const labels = meta?.value_labels ?? [];

    return (
      <div
        className="relative flex h-full w-full flex-col"
        style={{ backgroundColor: "var(--snv-surface)" }}
      >
        <input
          ref={inputRef}
          type="text"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              stopEditing();
            } else if (e.key === "Escape") {
              stopEditing(true);
            }
          }}
          className="h-full w-full border border-[var(--snv-accent)] px-1.5 text-[12px] outline-none"
          style={{
            backgroundColor: "var(--snv-surface)",
            color: "var(--snv-text)",
          }}
        />
        {labels.length > 0 && (
          <div
            className="absolute left-0 top-full z-50 max-h-44 min-w-[180px] overflow-y-auto rounded border shadow-lg"
            style={{
              backgroundColor: "var(--snv-surface)",
              borderColor: "var(--snv-border)",
              color: "var(--snv-text)",
            }}
          >
            {labels.map((entry, idx) => (
              <button
                key={`${String(entry.key.value)}-${idx}`}
                type="button"
                onMouseDown={(e) => {
                  e.preventDefault();
                  const nextVal = String(entry.key.value);
                  textRef.current = nextVal;
                  setText(nextVal);
                  stopEditing();
                }}
                className="flex w-full items-center justify-between gap-2 px-2 py-1 text-left text-[13px] hover:bg-[var(--snv-chrome-hover)]"
              >
                <span className="truncate font-medium">{entry.label}</span>
                <span
                  className="font-mono-code text-[12.5px]"
                  style={{ color: "var(--snv-text-subtle)" }}
                >
                  {String(entry.key.value)}
                </span>
              </button>
            ))}
          </div>
        )}
      </div>
    );
  },
);

// ---------------------------------------------------------------------------
// DataViewGrid Component
// ---------------------------------------------------------------------------

export const DataViewGrid: React.FC = () => {
  const activeDataset = useAppStore((s) => s.activeDataset);
  const variableList = useAppStore((s) => s.variableList);
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const dataVersion = useAppStore((s) => s.dataVersion);
  const scrollRequest = useAppStore((s) => s.scrollRequest);
  const activeTab = useAppStore((s) => s.activeTab);
  const selectedCaseRows = useAppStore((s) => s.selectedCaseRows);

  const setFocusedCell = useAppStore((s) => s.setFocusedCell);
  const setSelectedCaseRows = useAppStore((s) => s.setSelectedCaseRows);
  const setCellValue = useAppStore((s) => s.setCellValue);
  const setCellByColIndex = useAppStore((s) => s.setCellByColIndex);
  const clearFocusedOrSelectedCells = useAppStore((s) => s.clearFocusedOrSelectedCells);
  const copyFocusedCellToClipboard = useAppStore((s) => s.copyFocusedCellToClipboard);
  const cutFocusedCellToClipboard = useAppStore((s) => s.cutFocusedCellToClipboard);
  const pasteFromClipboardAtFocused = useAppStore((s) => s.pasteFromClipboardAtFocused);
  const insertCaseAtFocused = useAppStore((s) => s.insertCaseAtFocused);
  const deleteCases = useAppStore((s) => s.deleteCases);
  const insertVariableAtFocused = useAppStore((s) => s.insertVariableAtFocused);
  const deleteVariable = useAppStore((s) => s.deleteVariable);
  const jumpToVariableInView = useAppStore((s) => s.jumpToVariableInView);
  const openVariableModal = useAppStore((s) => s.openVariableModal);

  const gridApiRef = useRef<GridApi<DataGridRow> | null>(null);
  const selectedRowsRef = useRef<number[]>(selectedCaseRows);
  const selectedRowsSetRef = useRef<Set<number>>(new Set(selectedCaseRows));
  const rowCountRef = useRef<number>(activeDataset?.row_count ?? 0);
  selectedRowsRef.current = selectedCaseRows;
  selectedRowsSetRef.current = new Set(selectedCaseRows);
  rowCountRef.current = activeDataset?.row_count ?? 0;

  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

  useEffect(() => {
    gridApiRef.current?.refreshCells({ columns: ["__case_num"], force: true });
  }, [selectedCaseRows]);

  const gridTheme = useMemo(() => {
    const scheme = uiPrefs.theme === "modern_dark" ? colorSchemeDark : colorSchemeLight;
    return themeQuartz.withPart(scheme).withParams({
      headerHeight: 34,
      rowHeight: 30,
      cellHorizontalPadding: 8,
      fontSize: 13.5,
      borderRadius: 0,
      wrapperBorderRadius: 0,
      columnBorder: uiPrefs.show_gridlines,
      rowBorder: uiPrefs.show_gridlines,
    });
  }, [uiPrefs.theme, uiPrefs.show_gridlines]);

  const handleHeaderContextMenu = useCallback(
    (e: React.MouseEvent, meta: VariableMetadata, colIndex: number) => {
      setContextMenu({
        x: e.clientX,
        y: e.clientY,
        kind: "header",
        varName: meta.name,
        colIndex,
      });
    },
    [],
  );

  const colDefs = useMemo<ColDef<DataGridRow>[]>(() => {
    const showValueLabels = uiPrefs.show_value_labels;
    const cols: ColDef<DataGridRow>[] = [
      {
        colId: "__case_num",
        headerName: "",
        pinned: "left",
        width: 54,
        minWidth: 46,
        maxWidth: 72,
        editable: false,
        sortable: false,
        suppressMovable: true,
        lockPosition: "left",
        resizable: false,
        cellClass: "select-none font-mono-code text-[12.5px] text-right",
        cellStyle: (params): CellStyle => {
          const rowIdx = params.node?.rowIndex ?? -1;
          const isSelected = rowIdx >= 0 && selectedRowsSetRef.current.has(rowIdx);
          return {
            backgroundColor: isSelected ? "var(--snv-chrome-active)" : "var(--snv-header-bg)",
            color: isSelected ? "var(--snv-accent)" : "var(--snv-text-subtle)",
            fontWeight: isSelected ? 700 : 400,
            cursor: "pointer",
          };
        },
        valueGetter: (params) =>
          params.node?.rowIndex != null ? params.node.rowIndex + 1 : "",
        onCellClicked: (params) => {
          const rowIdx = params.node?.rowIndex;
          if (rowIdx == null) return;
          const totalRows = rowCountRef.current;
          if (rowIdx >= totalRows) {
            setSelectedCaseRows([]);
            return;
          }
          const currentSelected = selectedRowsRef.current;
          const ev = params.event as MouseEvent | undefined;
          if (ev?.ctrlKey || ev?.metaKey) {
            const exists = selectedRowsSetRef.current.has(rowIdx);
            setSelectedCaseRows(
              exists
                ? currentSelected.filter((r) => r !== rowIdx)
                : [...currentSelected, rowIdx],
            );
          } else if (ev?.shiftKey && currentSelected.length > 0) {
            const anchor = currentSelected[currentSelected.length - 1];
            const lo = Math.min(anchor, rowIdx);
            const hi = Math.max(anchor, rowIdx);
            const range: number[] = [];
            for (let r = lo; r <= hi; r++) range.push(r);
            setSelectedCaseRows(range);
          } else {
            setSelectedCaseRows([rowIdx]);
          }
        },
      },
    ];

    variableList.forEach((meta, colIdx) => {
      const useLabelDropdown = showValueLabels && meta.value_labels.length > 0;
      const alignClass =
        meta.align === "left"
          ? "text-left"
          : meta.align === "center"
            ? "text-center"
            : "text-right";

      cols.push({
        colId: meta.name,
        headerName: meta.name,
        width: Math.max(76, Math.min(280, meta.columns * 11)),
        minWidth: 56,
        editable: true,
        sortable: false,
        headerComponent: DataVariableHeader,
        headerComponentParams: {
          meta,
          colIndex: colIdx,
          isPhantom: false,
          onJumpToVariableView: (name: string) => jumpToVariableInView(name, "variable"),
          onHeaderContextMenu: handleHeaderContextMenu,
        },
        cellClass: `tabular-nums ${alignClass}`,
        cellStyle: (params): CellStyle | null => {
          const row = params.data;
          if (!row || row.__isPhantom) return null;
          const cell = row.__cells[colIdx];
          if (!cell || cell.kind === "system_missing") {
            return { color: "var(--snv-sysmis-fg)" };
          }
          if (cell.kind === "labeled" && showValueLabels) {
            const style: CellStyle = {
              color: cell.is_user_missing ? "var(--snv-missing-fg)" : "var(--snv-accent)",
              fontWeight: 500,
              textAlign: "left",
            };
            if (cell.is_user_missing) {
              style.backgroundColor = "var(--snv-missing-bg)";
            }
            return style;
          }
          if (cell.is_user_missing) {
            return {
              backgroundColor: "var(--snv-missing-bg)",
              color: "var(--snv-missing-fg)",
              fontStyle: "italic",
            };
          }
          return null;
        },
        valueFormatter: (params) => {
          const row = params.data;
          if (!row || row.__isPhantom) return "";
          const cell = row.__cells[colIdx];
          if (!cell || cell.kind === "system_missing") return ".";
          if (cell.kind === "labeled" && showValueLabels) return cell.label;
          return cellDisplayFormattedText(cell);
        },
        tooltipValueGetter: (params) => {
          const row = params.data;
          if (!row || row.__isPhantom) return null;
          const cell = row.__cells[colIdx];
          if (!cell || cell.kind === "system_missing") return null;
          if (cell.kind === "labeled" && showValueLabels) {
            return `${String(cell.raw.value)} = "${cell.label}"${cell.is_user_missing ? " (User Missing)" : ""}`;
          }
          const text = cellDisplayFormattedText(cell);
          return cell.is_user_missing ? `${text} (User Missing)` : text;
        },
        cellEditor: useLabelDropdown ? ValueLabelCellEditor : "agTextCellEditor",
        cellEditorParams: useLabelDropdown ? { meta } : undefined,
        valueGetter: (params) => {
          const row = params.data;
          if (!row || row.__isPhantom) return "";
          return cellDisplayRawText(row.__cells[colIdx]);
        },
        valueSetter: () => true,
      });
    });

    const phantomCount = Math.max(10, 16 - variableList.length);
    for (let p = 0; p < phantomCount; p++) {
      const absColIdx = variableList.length + p;
      cols.push({
        colId: `__phantom_${absColIdx}`,
        headerName: "var",
        width: 82,
        minWidth: 64,
        editable: true,
        sortable: false,
        headerComponent: DataVariableHeader,
        headerComponentParams: {
          colIndex: absColIdx,
          isPhantom: true,
          onJumpToVariableView: () => {},
          onHeaderContextMenu: () => {},
        },
        valueGetter: () => "",
        valueSetter: () => true,
      });
    }

    return cols;
  }, [
    variableList,
    uiPrefs.show_value_labels,
    setSelectedCaseRows,
    jumpToVariableInView,
    handleHeaderContextMenu,
  ]);

  const datasource = useMemo<IDatasource<DataGridRow>>(
    () => ({
      getRows: (params: IGetRowsParams<DataGridRow>) => {
        const limit = Math.max(1, params.endRow - params.startRow);
        void (async () => {
          try {
            const page = await tauriApi.getDataPage(params.startRow, limit);
            const virtualTotal = Math.max(page.total_rows + 50, 100);
            const rows: DataGridRow[] = [];
            for (let i = 0; i < limit; i++) {
              const absRow = params.startRow + i;
              if (absRow >= virtualTotal) break;
              if (i < page.rows.length) {
                rows.push({
                  __rowIndex: absRow,
                  __cells: page.rows[i],
                  __isPhantom: false,
                });
              } else {
                rows.push({
                  __rowIndex: absRow,
                  __cells: [],
                  __isPhantom: true,
                });
              }
            }
            params.successCallback(rows, virtualTotal);
          } catch {
            params.failCallback();
          }
        })();
      },
    }),
    // Recreate datasource when active dataset, mutation version, or value-labels mode changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [activeDataset?.id, dataVersion, uiPrefs.show_value_labels],
  );

  useEffect(() => {
    const api = gridApiRef.current;
    if (!api) return;
    api.setGridOption("datasource", datasource);
  }, [datasource]);

  useEffect(() => {
    if (!scrollRequest || activeTab !== "data") return;
    const api = gridApiRef.current;
    if (!api) return;
    const targetColId =
      scrollRequest.varName ??
      variableList[scrollRequest.colIndex]?.name ??
      `__phantom_${scrollRequest.colIndex}`;
    api.ensureIndexVisible(scrollRequest.rowIndex, "middle");
    api.ensureColumnVisible(targetColId);
    api.setFocusedCell(scrollRequest.rowIndex, targetColId);
  }, [scrollRequest, activeTab, variableList]);

  useEffect(() => {
    if (!contextMenu) return;
    const close = () => setContextMenu(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [contextMenu]);

  const onGridReady = (e: GridReadyEvent<DataGridRow>) => {
    gridApiRef.current = e.api;
    e.api.setGridOption("datasource", datasource);
  };

  const onCellFocused = (e: CellFocusedEvent<DataGridRow>) => {
    if (e.rowIndex == null || !e.column) return;
    const colId = typeof e.column === "string" ? e.column : e.column.getColId();
    if (colId === "__case_num") return;

    const rowNode = gridApiRef.current?.getDisplayedRowAtIndex(e.rowIndex);
    if (colId.startsWith("__phantom_")) {
      const absCol = Number.parseInt(colId.slice("__phantom_".length), 10);
      setFocusedCell({
        rowIndex: e.rowIndex,
        colIndex: Number.isFinite(absCol) ? absCol : variableList.length,
        varName: null,
        rawText: "",
        displayText: "",
      });
      return;
    }

    const colIdx = variableList.findIndex((v) => v.name === colId);
    const cell = rowNode?.data && !rowNode.data.__isPhantom ? rowNode.data.__cells[colIdx] : undefined;
    setFocusedCell({
      rowIndex: e.rowIndex,
      colIndex: colIdx >= 0 ? colIdx : 0,
      varName: colId,
      rawText: cellDisplayRawText(cell),
      displayText: cellDisplayFormattedText(cell),
    });
  };

  const onCellValueChanged = (e: CellValueChangedEvent<DataGridRow>) => {
    if (e.rowIndex == null || !e.column) return;
    const colId = e.column.getColId();
    if (colId === "__case_num") return;
    const nextStr = e.newValue != null ? String(e.newValue) : "";
    const payload = nextStr === "" ? null : nextStr;

    void (async () => {
      let ok = false;
      if (colId.startsWith("__phantom_")) {
        if (payload === null) return;
        const absCol = Number.parseInt(colId.slice("__phantom_".length), 10);
        ok = await setCellByColIndex(e.rowIndex!, absCol, payload);
      } else {
        ok = await setCellValue(e.rowIndex!, colId, payload);
      }
      if (!ok) {
        gridApiRef.current?.refreshInfiniteCache();
      }
    })();
  };

  const onCellKeyDown = (e: CellKeyDownEvent<DataGridRow>) => {
    const kev = e.event as KeyboardEvent | undefined;
    if (!kev) return;
    const editingCells = gridApiRef.current?.getEditingCells() ?? [];
    if (editingCells.length > 0) return;

    if (kev.key === "Delete" || kev.key === "Backspace") {
      kev.preventDefault();
      void clearFocusedOrSelectedCells();
    } else if ((kev.ctrlKey || kev.metaKey) && kev.key.toLowerCase() === "c") {
      kev.preventDefault();
      void copyFocusedCellToClipboard();
    } else if ((kev.ctrlKey || kev.metaKey) && kev.key.toLowerCase() === "x") {
      kev.preventDefault();
      void cutFocusedCellToClipboard();
    } else if ((kev.ctrlKey || kev.metaKey) && kev.key.toLowerCase() === "v") {
      kev.preventDefault();
      void pasteFromClipboardAtFocused();
    }
  };

  const onCellContextMenu = (e: CellContextMenuEvent<DataGridRow>) => {
    const mev = e.event as MouseEvent | undefined;
    if (!mev) return;
    mev.preventDefault();
    const colId = e.column.getColId();
    const rowIndex = e.rowIndex ?? 0;

    if (colId === "__case_num") {
      if (!selectedCaseRows.includes(rowIndex) && rowIndex < (activeDataset?.row_count ?? 0)) {
        setSelectedCaseRows([rowIndex]);
      }
      setContextMenu({
        x: mev.clientX,
        y: mev.clientY,
        kind: "row",
        rowIndex,
      });
      return;
    }

    const colIdx = colId.startsWith("__phantom_")
      ? Number.parseInt(colId.slice("__phantom_".length), 10)
      : variableList.findIndex((v) => v.name === colId);

    setContextMenu({
      x: mev.clientX,
      y: mev.clientY,
      kind: "cell",
      rowIndex,
      colIndex: colIdx >= 0 ? colIdx : 0,
      varName: colId.startsWith("__phantom_") ? undefined : colId,
    });
  };

  return (
    <div
      className="relative flex-1 overflow-hidden"
      onPaste={(e) => {
        const target = e.target as HTMLElement | null;
        if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) {
          return;
        }
        const text = e.clipboardData?.getData("text/plain");
        if (text) {
          e.preventDefault();
          const lines = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n").split("\n");
          if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
          const matrix = lines.map((line) => line.split("\t"));
          const fc = useAppStore.getState().focusedCell;
          void useAppStore.getState().bulkPasteCells(fc.rowIndex, fc.colIndex, matrix);
        }
      }}
    >
      <AgGridReact<DataGridRow>
        theme={gridTheme}
        columnDefs={colDefs}
        rowModelType="infinite"
        cacheBlockSize={100}
        maxBlocksInCache={12}
        rowBuffer={10}
        infiniteInitialRowCount={Math.max((activeDataset?.row_count ?? 0) + 50, 100)}
        suppressCellFocus={false}
        singleClickEdit={false}
        stopEditingWhenCellsLoseFocus={true}
        preventDefaultOnContextMenu={true}
        onGridReady={onGridReady}
        onCellFocused={onCellFocused}
        onCellValueChanged={onCellValueChanged}
        onCellKeyDown={onCellKeyDown}
        onCellContextMenu={onCellContextMenu}
      />

      {contextMenu && (
        <div
          onMouseDown={(e) => e.stopPropagation()}
          className="fixed z-50 min-w-[200px] rounded border py-1 text-[12px]"
          style={{
            left: Math.min(contextMenu.x, window.innerWidth - 220),
            top: Math.min(contextMenu.y, window.innerHeight - 220),
            backgroundColor: "var(--snv-surface)",
            borderColor: "var(--snv-border)",
            color: "var(--snv-text)",
            boxShadow: "var(--snv-menu-shadow)",
          }}
        >
          {contextMenu.kind === "row" && (
            <>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void insertCaseAtFocused();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Insert Case
              </button>
              <button
                type="button"
                disabled={selectedCaseRows.length === 0}
                onClick={() => {
                  const targets = [...selectedCaseRows];
                  setContextMenu(null);
                  void deleteCases(targets);
                }}
                className="flex w-full px-3 py-1.5 text-left text-red-600 dark:text-red-400 hover:bg-[var(--snv-chrome-hover)] disabled:opacity-40"
              >
                Clear / Delete Case(s) ({selectedCaseRows.length})
              </button>
            </>
          )}

          {contextMenu.kind === "header" && contextMenu.varName && (
            <>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void insertVariableAtFocused();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Insert Variable
              </button>
              <button
                type="button"
                onClick={() => {
                  const name = contextMenu.varName!;
                  setContextMenu(null);
                  void deleteVariable(name);
                }}
                className="flex w-full px-3 py-1.5 text-left text-red-600 dark:text-red-400 hover:bg-[var(--snv-chrome-hover)]"
              >
                Clear / Delete Variable '{contextMenu.varName}'
              </button>
              <div className="my-1 border-t" style={{ borderColor: "var(--snv-border-subtle)" }} />
              <button
                type="button"
                onClick={() => {
                  const name = contextMenu.varName!;
                  setContextMenu(null);
                  jumpToVariableInView(name, "variable");
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Go to Variable in Variable View
              </button>
              <button
                type="button"
                onClick={() => {
                  const name = contextMenu.varName!;
                  setContextMenu(null);
                  openVariableModal("type", name);
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Edit Variable Type...
              </button>
              <button
                type="button"
                onClick={() => {
                  const name = contextMenu.varName!;
                  setContextMenu(null);
                  openVariableModal("values", name);
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Edit Value Labels...
              </button>
              <button
                type="button"
                onClick={() => {
                  const name = contextMenu.varName!;
                  setContextMenu(null);
                  openVariableModal("missing", name);
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Edit Missing Values...
              </button>
            </>
          )}

          {contextMenu.kind === "cell" && (
            <>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void cutFocusedCellToClipboard();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Cut
              </button>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void copyFocusedCellToClipboard();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Copy
              </button>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void pasteFromClipboardAtFocused();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Paste
              </button>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void clearFocusedOrSelectedCells();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Clear Cell
              </button>
              <div className="my-1 border-t" style={{ borderColor: "var(--snv-border-subtle)" }} />
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void insertCaseAtFocused();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Insert Case
              </button>
              <button
                type="button"
                onClick={() => {
                  setContextMenu(null);
                  void insertVariableAtFocused();
                }}
                className="flex w-full px-3 py-1.5 text-left hover:bg-[var(--snv-chrome-hover)]"
              >
                Insert Variable
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
};
