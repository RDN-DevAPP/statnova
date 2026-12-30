import React, { useCallback, useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, Save, X } from "lucide-react";
import {
  EVENT_CLOSE_CONFIRM_REQUESTED,
  extractErrorMessage,
  isTauriRuntime,
  tauriApi,
} from "../lib/tauriApi";
import { useAppStore } from "../store/useAppStore";
import type { UnsavedItem } from "../types/ipc";

export type UnsavedCloseScope = "all" | "output" | "syntax";

interface CloseConfirmPayload {
  target_label?: string;
  scope: UnsavedCloseScope;
  items: UnsavedItem[];
  full_exit: boolean;
}

interface UnsavedChangesModalProps {
  open: boolean;
  items: UnsavedItem[];
  busy: boolean;
  busyAction: "save" | "discard" | null;
  error: string | null;
  onSaveAndClose: () => void;
  onDontSave: () => void;
  onCancel: () => void;
}

export const UnsavedChangesModal: React.FC<UnsavedChangesModalProps> = ({
  open,
  items,
  busy,
  busyAction,
  error,
  onSaveAndClose,
  onDontSave,
  onCancel,
}) => {
  if (!open) return null;

  return (
    <div className="fixed inset-0 z-[100] flex items-center justify-center bg-black/50 p-4">
      <div className="w-full max-w-md rounded border border-slate-300 dark:border-slate-700 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 shadow-2xl overflow-hidden text-xs">
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-100 dark:bg-slate-800">
          <div className="flex items-center gap-2 font-semibold text-sm">
            <AlertTriangle className="h-4 w-4 text-amber-600" />
            <span>Save Changes Before Closing?</span>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={onCancel}
            className="p-1 rounded hover:bg-slate-200 dark:hover:bg-slate-700 disabled:opacity-50"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="p-4 space-y-3">
          <p className="text-slate-700 dark:text-slate-300">
            Perubahan berikut belum disimpan. Jika ditutup tanpa menyimpan, perubahan akan hilang:
          </p>
          <ul className="max-h-40 overflow-y-auto rounded border border-slate-200 dark:border-slate-700 divide-y divide-slate-200 dark:divide-slate-800 bg-slate-50 dark:bg-slate-950">
            {items.map((item) => (
              <li key={`${item.kind}-${item.id}`} className="px-2.5 py-1.5 flex items-center justify-between">
                <span className="font-medium truncate">{item.title}</span>
                <span className="ml-2 rounded bg-slate-200 dark:bg-slate-800 px-1.5 py-0.5 text-xs font-mono uppercase">
                  {item.kind}
                </span>
              </li>
            ))}
          </ul>
          {error && (
            <div className="rounded border border-red-300 bg-red-50 p-2 text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200 text-[12.5px]">
              {error}
            </div>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-50 dark:bg-slate-800/70">
          <button
            type="button"
            disabled={busy}
            onClick={onCancel}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-700 disabled:opacity-50"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={onDontSave}
            className="rounded border border-red-300 dark:border-red-800 px-3 py-1 text-red-700 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-950/60 disabled:opacity-50"
          >
            {busyAction === "discard" ? "Closing..." : "Don't Save"}
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={onSaveAndClose}
            className="flex items-center gap-1 rounded bg-[#0F4C81] px-4 py-1 font-medium text-white hover:bg-[#0D3D68] disabled:opacity-50"
          >
            <Save className="h-3.5 w-3.5" />
            <span>{busyAction === "save" ? "Saving..." : "Save"}</span>
          </button>
        </div>
      </div>
    </div>
  );
};

interface UseUnsavedCloseGuardOptions {
  onBeforeSave?: () => Promise<void>;
}

/**
 * Coordinates with the native Rust `WindowEvent::CloseRequested` handler so
 * clicking the OS `X` button always closes immediately when there are no unsaved
 * changes, and only displays the modal when Rust emits `statnova://close-confirm-requested`.
 */
export function useUnsavedCloseGuard(
  scope: UnsavedCloseScope,
  options?: UseUnsavedCloseGuardOptions,
) {
  const saveActiveFlow = useAppStore((s) => s.saveActiveFlow);
  const setActiveDataset = useAppStore((s) => s.setActiveDataset);
  const saveOutputFileFlow = useAppStore((s) => s.saveOutputFileFlow);
  const saveSyntaxFileFlow = useAppStore((s) => s.saveSyntaxFileFlow);
  const onBeforeSave = options?.onBeforeSave;

  const [pendingItems, setPendingItems] = useState<UnsavedItem[]>([]);
  const [modalOpen, setModalOpen] = useState(false);
  const [exitAppOnConfirm, setExitAppOnConfirm] = useState(false);
  const [busyAction, setBusyAction] = useState<"save" | "discard" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const busy = busyAction !== null;

  const fetchDirtyForScope = useCallback(async (checkScope: UnsavedCloseScope): Promise<UnsavedItem[]> => {
    if (!isTauriRuntime()) return [];
    const summary = await tauriApi.getUnsavedSummary();
    if (checkScope === "output") return summary.outputs;
    if (checkScope === "syntax") return summary.syntax;
    return [...summary.datasets, ...summary.outputs, ...summary.syntax];
  }, []);

  const performClose = useCallback(async (fullExit: boolean, discardUnsaved: boolean) => {
    if (!isTauriRuntime()) {
      setModalOpen(false);
      return;
    }
    try {
      await tauriApi.confirmCloseWindow(fullExit, discardUnsaved);
      setModalOpen(false);
    } catch (err) {
      // Fallback: force-close directly via Tauri window/process APIs if custom IPC failed.
      try {
        const currentWin = getCurrentWindow();
        if (fullExit) {
          await tauriApi.forceProcessExit(0);
        } else {
          await currentWin.destroy();
        }
        setModalOpen(false);
      } catch {
        setError(extractErrorMessage(err));
      }
    }
  }, []);

  const requestExitApp = useCallback(async () => {
    try {
      const items = await fetchDirtyForScope("all");
      if (items.length === 0) {
        await performClose(true, false);
        return;
      }
      setPendingItems(items);
      setExitAppOnConfirm(true);
      setError(null);
      setModalOpen(true);
    } catch {
      await performClose(true, true);
    }
  }, [fetchDirtyForScope, performClose]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let unlisten: (() => void) | null = null;
    let active = true;
    const currentWin = getCurrentWindow();

    void currentWin
      .listen<CloseConfirmPayload>(EVENT_CLOSE_CONFIRM_REQUESTED, (event) => {
        const payload = event.payload;
        if (payload?.target_label && payload.target_label !== currentWin.label) {
          return;
        }
        if (!payload || payload.items.length === 0) {
          void performClose(payload?.full_exit ?? scope === "all", false);
          return;
        }
        setPendingItems(payload.items);
        setExitAppOnConfirm(Boolean(payload.full_exit));
        setError(null);
        setModalOpen(true);
      })
      .then((fn) => {
        if (active) {
          unlisten = fn;
          void tauriApi.registerCloseGuard();
        } else {
          fn();
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      if (unlisten) unlisten();
      void tauriApi.unregisterCloseGuard();
    };
  }, [performClose, scope]);

  const handleSaveAndClose = useCallback(async () => {
    setBusyAction("save");
    setError(null);
    try {
      if (onBeforeSave) {
        await onBeforeSave();
      }
      for (const item of pendingItems) {
        let saved = false;
        if (item.kind === "dataset") {
          await setActiveDataset(item.id);
          saved = await saveActiveFlow(!item.file_path, undefined, true);
        } else if (item.kind === "output") {
          await tauriApi.setActiveOutputDocument(item.id);
          saved = await saveOutputFileFlow(!item.file_path, true);
        } else if (item.kind === "syntax") {
          saved = await saveSyntaxFileFlow(!item.file_path, undefined, true);
        }
        // User cancelled the native Save As dialog: stop cleanly without error.
        if (!saved) {
          const remaining = await fetchDirtyForScope(exitAppOnConfirm ? "all" : scope);
          setPendingItems(remaining);
          return;
        }
      }
      const remaining = await fetchDirtyForScope(exitAppOnConfirm ? "all" : scope);
      if (remaining.length > 0) {
        setPendingItems(remaining);
        return;
      }
      await performClose(exitAppOnConfirm, false);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusyAction(null);
    }
  }, [
    onBeforeSave,
    pendingItems,
    setActiveDataset,
    saveActiveFlow,
    saveOutputFileFlow,
    saveSyntaxFileFlow,
    fetchDirtyForScope,
    exitAppOnConfirm,
    scope,
    performClose,
  ]);

  const handleDontSave = useCallback(async () => {
    setBusyAction("discard");
    setError(null);
    try {
      await performClose(exitAppOnConfirm, true);
    } finally {
      setBusyAction(null);
    }
  }, [performClose, exitAppOnConfirm]);

  const handleCancel = useCallback(() => {
    setModalOpen(false);
    setError(null);
    void tauriApi.cancelCloseWindow();
  }, []);

  const modalProps: UnsavedChangesModalProps = {
    open: modalOpen,
    items: pendingItems,
    busy,
    busyAction,
    error,
    onSaveAndClose: () => void handleSaveAndClose(),
    onDontSave: () => void handleDontSave(),
    onCancel: handleCancel,
  };

  return { modalProps, requestExitApp };
}
