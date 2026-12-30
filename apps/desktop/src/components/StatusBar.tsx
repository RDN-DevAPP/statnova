import React from "react";
import { useAppStore } from "../store/useAppStore";

export const StatusBar: React.FC = () => {
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const statusMessage = useAppStore((s) => s.statusMessage);
  const openDialog = useAppStore((s) => s.openDialog);

  if (!uiPrefs.show_status_bar) {
    return null;
  }

  const splitActive = Boolean(activeDataset && activeDataset.split_file.mode !== "off");
  const filterActive = Boolean(activeDataset?.filter_variable);
  const weightActive = Boolean(activeDataset?.weight_variable);

  const splitText =
    activeDataset && activeDataset.split_file.mode !== "off"
      ? `Split File On (${activeDataset.split_file.variables.join(", ")})`
      : "Split: Off";

  return (
    <div
      className="flex h-7 shrink-0 items-center justify-between border-t px-2.5 text-xs"
      style={{
        backgroundColor: "var(--snv-status-bg)",
        borderColor: "var(--snv-border)",
        color: "var(--snv-text-muted)",
      }}
    >
      <div className="flex items-center gap-2 truncate">
        <span className="inline-block h-2 w-2 shrink-0 rounded-full bg-emerald-600" />
        <span className="truncate font-medium" style={{ color: "var(--snv-text)" }}>
          {statusMessage}
        </span>
      </div>

      <div className="flex shrink-0 items-center divide-x divide-[var(--snv-border)]">
        <span className="px-2">Unicode: ON</span>
        <span className="px-2">
          Cases: <strong style={{ color: "var(--snv-text)" }}>{activeDataset?.row_count ?? 0}</strong>
        </span>
        <span className="px-2">
          Vars: <strong style={{ color: "var(--snv-text)" }}>{activeDataset?.var_count ?? 0}</strong>
        </span>
        <button
          type="button"
          onClick={() => openDialog("weight_cases")}
          className="px-2 hover:underline"
          style={{
            color: weightActive ? "var(--snv-accent-text)" : undefined,
            fontWeight: weightActive ? 600 : 400,
          }}
          title="Klik untuk membuka Weight Cases"
        >
          {weightActive ? `Weight On (${activeDataset?.weight_variable})` : "Weight: Off"}
        </button>
        <button
          type="button"
          onClick={() => openDialog("select_cases")}
          className="px-2 hover:underline"
          style={{
            color: filterActive ? "var(--snv-accent-text)" : undefined,
            fontWeight: filterActive ? 600 : 400,
          }}
          title="Klik untuk membuka Select Cases"
        >
          {filterActive ? `Filter On (${activeDataset?.filter_variable})` : "Filter: Off"}
        </button>
        <button
          type="button"
          onClick={() => openDialog("split_file")}
          className="pl-2 hover:underline"
          style={{
            color: splitActive ? "var(--snv-accent-text)" : undefined,
            fontWeight: splitActive ? 600 : 400,
          }}
          title="Klik untuk membuka Split File"
        >
          {splitText}
        </button>
      </div>
    </div>
  );
};
