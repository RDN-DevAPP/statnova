import React, { useEffect, useState } from "react";
import { FolderOpen, Settings2, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { AppTheme, LogInfo, OutputViewMode } from "../../types/ipc";

export const OptionsModal: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const updatePrefs = useAppStore((s) => s.updatePrefs);
  const pushToast = useAppStore((s) => s.pushToast);

  const [theme, setTheme] = useState<AppTheme>(uiPrefs.theme);
  const [outputMode, setOutputMode] = useState<OutputViewMode>(uiPrefs.output_mode);
  const [showGridlines, setShowGridlines] = useState(uiPrefs.show_gridlines);
  const [showValueLabels, setShowValueLabels] = useState(uiPrefs.show_value_labels);
  const [showToolbar, setShowToolbar] = useState(uiPrefs.show_toolbar);
  const [showStatusBar, setShowStatusBar] = useState(uiPrefs.show_status_bar);
  const [logInfo, setLogInfo] = useState<LogInfo | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (activeDialog !== "edit_options") return;
    setTheme(uiPrefs.theme);
    setOutputMode(uiPrefs.output_mode);
    setShowGridlines(uiPrefs.show_gridlines);
    setShowValueLabels(uiPrefs.show_value_labels);
    setShowToolbar(uiPrefs.show_toolbar);
    setShowStatusBar(uiPrefs.show_status_bar);
    void tauriApi
      .getLogInfo()
      .then(setLogInfo)
      .catch(() => setLogInfo(null));
  }, [activeDialog, uiPrefs]);

  if (activeDialog !== "edit_options") return null;

  const handleSave = async () => {
    setSaving(true);
    try {
      await updatePrefs({
        theme,
        output_mode: outputMode,
        show_gridlines: showGridlines,
        show_value_labels: showValueLabels,
        show_toolbar: showToolbar,
        show_status_bar: showStatusBar,
      });
      pushToast("Pengaturan berhasil disimpan.", "info");
      closeDialog();
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleResetDefaults = () => {
    setTheme("classic_light");
    setOutputMode("classic_viewer");
    setShowGridlines(true);
    setShowValueLabels(false);
    setShowToolbar(true);
    setShowStatusBar(true);
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <div
        className="w-[500px] rounded-sm border shadow-xl"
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
            <Settings2 className="h-3.5 w-3.5 text-[var(--snv-accent)]" />
            <span>Options — Application Preferences</span>
          </div>
          <button
            type="button"
            onClick={closeDialog}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="space-y-4 p-4 text-[12px]">
          <section className="space-y-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--snv-text-subtle)]">
              Appearance & Layout
            </h3>
            <div className="grid grid-cols-2 gap-3">
              <label className="space-y-1">
                <span className="block text-[11px] text-[var(--snv-text-muted)]">UI Theme</span>
                <select
                  value={theme}
                  onChange={(e) => setTheme(e.target.value as AppTheme)}
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="classic_light">Classic Light</option>
                  <option value="modern_dark">Modern Dark</option>
                </select>
              </label>

              <label className="space-y-1">
                <span className="block text-[11px] text-[var(--snv-text-muted)]">
                  Output Viewer Mode
                </span>
                <select
                  value={outputMode}
                  onChange={(e) => setOutputMode(e.target.value as OutputViewMode)}
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="classic_viewer">Classic Viewer</option>
                  <option value="workbook_mode">Workbook Mode</option>
                </select>
              </label>
            </div>
          </section>

          <section className="space-y-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--snv-text-subtle)]">
              Data Editor Display
            </h3>
            <div
              className="grid grid-cols-2 gap-2 rounded-sm border p-2.5"
              style={{
                backgroundColor: "var(--snv-surface-muted)",
                borderColor: "var(--snv-border-subtle)",
              }}
            >
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={showGridlines}
                  onChange={(e) => setShowGridlines(e.target.checked)}
                />
                <span>Show Grid Lines</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={showValueLabels}
                  onChange={(e) => setShowValueLabels(e.target.checked)}
                />
                <span>Show Value Labels (1↔A)</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={showToolbar}
                  onChange={(e) => setShowToolbar(e.target.checked)}
                />
                <span>Show Toolbars</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={showStatusBar}
                  onChange={(e) => setShowStatusBar(e.target.checked)}
                />
                <span>Show Status Bar</span>
              </label>
            </div>
          </section>

          <section className="space-y-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--snv-text-subtle)]">
              Diagnostics & Logs
            </h3>
            <div
              className="flex items-center justify-between gap-2 rounded-sm border px-2.5 py-2 text-[11px]"
              style={{
                backgroundColor: "var(--snv-surface-muted)",
                borderColor: "var(--snv-border-subtle)",
              }}
            >
              <div className="min-w-0">
                <div className="font-medium">Application Log Directory</div>
                <div className="truncate font-mono text-[10.5px] text-[var(--snv-text-subtle)]">
                  {logInfo?.log_dir ?? "Local app data logs"}
                </div>
              </div>
              <button
                type="button"
                onClick={() => void tauriApi.openLogDirectory().catch((e) => pushToast(extractErrorMessage(e), "error"))}
                className="flex shrink-0 items-center gap-1 rounded-sm border px-2 py-1 hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <FolderOpen className="h-3.5 w-3.5" />
                <span>Open Folder</span>
              </button>
            </div>
          </section>
        </div>

        <div
          className="flex items-center justify-between border-t px-3 py-2"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <button
            type="button"
            onClick={handleResetDefaults}
            className="rounded-sm border px-3 py-1 text-[11.5px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Reset Defaults
          </button>
          <div className="flex items-center gap-2">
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
              disabled={saving}
              onClick={() => void handleSave()}
              className="rounded-sm px-4 py-1 text-[11.5px] font-medium text-white disabled:opacity-50"
              style={{ backgroundColor: "var(--snv-accent)" }}
            >
              {saving ? "Saving..." : "OK"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
