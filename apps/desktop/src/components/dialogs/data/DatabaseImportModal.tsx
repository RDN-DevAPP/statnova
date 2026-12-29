import React, { useState } from "react";
import { Database, FolderOpen, Play, Table2, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { TableInfo } from "../../../types/ipc";

export const DatabaseImportModal: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dbPath, setDbPath] = useState("");
  const [tables, setTables] = useState<TableInfo[]>([]);
  const [sql, setSql] = useState("SELECT * FROM my_table LIMIT 1000");
  const [datasetName, setDatasetName] = useState("");
  const [loadingTables, setLoadingTables] = useState(false);
  const [importing, setImporting] = useState(false);

  if (activeDialog !== "import_database") return null;

  const handleBrowse = async () => {
    const picked = await tauriApi.pickOpenSqliteFile();
    if (!picked) return;
    setDbPath(picked);
    setLoadingTables(true);
    try {
      const list = await tauriApi.listSqliteTables(picked);
      setTables(list);
      if (list.length > 0) {
        const first = list[0].name;
        const escaped = first.replace(/"/g, '""');
        setSql(`SELECT * FROM "${escaped}"`);
        setDatasetName(first);
      } else {
        pushToast("Tidak ada tabel ditemukan pada database SQLite tersebut.", "warning");
      }
    } catch (err) {
      setTables([]);
      pushToast(extractErrorMessage(err), "error");
    } finally {
      setLoadingTables(false);
    }
  };

  const handleSelectTable = (table: TableInfo) => {
    const escaped = table.name.replace(/"/g, '""');
    setSql(`SELECT * FROM "${escaped}"`);
    setDatasetName(table.name);
  };

  const handleImport = async () => {
    if (!dbPath.trim()) {
      pushToast("Pilih file database SQLite terlebih dahulu.", "warning");
      return;
    }
    if (!sql.trim()) {
      pushToast("Query SQL tidak boleh kosong.", "warning");
      return;
    }
    setImporting(true);
    try {
      const summary = await tauriApi.importSqliteQuery(
        dbPath.trim(),
        sql.trim(),
        datasetName.trim() || undefined,
      );
      pushToast(
        `Berhasil mengimpor '${summary.name}' (${summary.row_count} kasus, ${summary.var_count} variabel).`,
        "info",
      );
      closeDialog();
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    } finally {
      setImporting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <div
        className="w-[620px] rounded-sm border shadow-xl"
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text)",
        }}
      >
        <div
          className="flex items-center justify-between border-b px-3 py-2"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-1.5 font-semibold">
            <Database className="h-3.5 w-3.5 text-[var(--snv-accent)]" />
            <span>Database Import Wizard (SQLite)</span>
          </div>
          <button
            type="button"
            onClick={closeDialog}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="space-y-3 p-4 text-[12px]">
          <div className="space-y-1">
            <label className="block text-[11px] font-medium text-[var(--snv-text-muted)]">
              SQLite Database File (.db / .sqlite / .sqlite3)
            </label>
            <div className="flex gap-2">
              <input
                type="text"
                value={dbPath}
                onChange={(e) => setDbPath(e.target.value)}
                placeholder="Pilih file SQLite lokal..."
                className="flex-1 rounded-sm border px-2 py-1 font-mono text-[11.5px]"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
              <button
                type="button"
                onClick={() => void handleBrowse()}
                className="flex items-center gap-1 rounded-sm border px-2.5 py-1 text-[11.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <FolderOpen className="h-3.5 w-3.5 text-[#D97706]" />
                <span>Browse...</span>
              </button>
            </div>
          </div>

          <div className="grid grid-cols-3 gap-3">
            <div className="col-span-1 space-y-1">
              <div className="text-[11px] font-medium text-[var(--snv-text-muted)]">
                Tables & Views ({tables.length})
              </div>
              <div
                className="h-44 overflow-y-auto rounded-sm border p-1"
                style={{
                  backgroundColor: "var(--snv-surface-muted)",
                  borderColor: "var(--snv-border)",
                }}
              >
                {loadingTables ? (
                  <div className="p-2 text-[11px] text-[var(--snv-text-subtle)]">
                    Membaca skema...
                  </div>
                ) : tables.length === 0 ? (
                  <div className="p-2 text-[11px] text-[var(--snv-text-subtle)]">
                    Pilih file SQLite untuk melihat daftar tabel.
                  </div>
                ) : (
                  tables.map((t) => (
                    <button
                      key={`${t.schema ?? ""}-${t.name}`}
                      type="button"
                      onClick={() => handleSelectTable(t)}
                      className="flex w-full items-center gap-1.5 rounded-sm px-2 py-1 text-left text-[11.5px] hover:bg-[var(--snv-chrome-active)]"
                    >
                      <Table2 className="h-3 w-3 shrink-0 text-[var(--snv-accent)]" />
                      <span className="truncate">{t.name}</span>
                    </button>
                  ))
                )}
              </div>
            </div>

            <div className="col-span-2 flex flex-col space-y-2">
              <label className="space-y-1">
                <span className="block text-[11px] font-medium text-[var(--snv-text-muted)]">
                  SQL Query
                </span>
                <textarea
                  rows={5}
                  value={sql}
                  onChange={(e) => setSql(e.target.value)}
                  className="w-full rounded-sm border p-2 font-mono text-[11.5px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
              <label className="space-y-1">
                <span className="block text-[11px] font-medium text-[var(--snv-text-muted)]">
                  Dataset Name (optional)
                </span>
                <input
                  type="text"
                  value={datasetName}
                  onChange={(e) => setDatasetName(e.target.value)}
                  placeholder="SQLiteQuery"
                  className="w-full rounded-sm border px-2 py-1 text-[11.5px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            </div>
          </div>
        </div>

        <div
          className="flex items-center justify-end gap-2 border-t px-3 py-2"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <button
            type="button"
            onClick={closeDialog}
            className="rounded-sm border px-3 py-1 text-[11.5px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={importing || !dbPath.trim()}
            onClick={() => void handleImport()}
            className="flex items-center gap-1 rounded-sm px-4 py-1 text-[11.5px] font-medium text-white disabled:opacity-50"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            <Play className="h-3 w-3" />
            <span>{importing ? "Importing..." : "Import Dataset"}</span>
          </button>
        </div>
      </div>
    </div>
  );
};
