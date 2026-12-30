import React from "react";
import { X } from "lucide-react";
import { useAppStore } from "../store/useAppStore";

export const AboutModal: React.FC = () => {
  const aboutOpen = useAppStore((s) => s.aboutOpen);
  const setAboutOpen = useAppStore((s) => s.setAboutOpen);
  const openDatasets = useAppStore((s) => s.openDatasets);

  if (!aboutOpen) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <div
        className="w-[460px] rounded-sm border shadow-xl"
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
          <span className="font-semibold">About StatNova</span>
          <button
            type="button"
            onClick={() => setAboutOpen(false)}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="space-y-3 p-4">
          <div className="flex items-center gap-3">
            <img
              src="/statnova-mark.png"
              alt="StatNova"
              className="h-12 w-12 rounded-md border"
              style={{ borderColor: "var(--snv-border)" }}
            />
            <div>
              <h2 className="text-[15px] font-bold tracking-tight" style={{ color: "var(--snv-accent)" }}>
                StatNova Statistical Desktop
              </h2>
              <p className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                Version 1.0.4 • Offline-First Rust + Polars + Tauri v2 Engine
              </p>
            </div>
          </div>

          <div
            className="rounded-sm border p-2.5 text-[12.5px] space-y-1"
            style={{
              borderColor: "var(--snv-border-subtle)",
              backgroundColor: "var(--snv-surface-muted)",
            }}
          >
            <div className="flex justify-between">
              <span className="font-medium">stat-core (Data & Metadata Model)</span>
              <span className="text-emerald-600 font-semibold">Active</span>
            </div>
            <div className="flex justify-between">
              <span className="font-medium">stat-io (.sav, .zsav, .por, .dta, .xlsx, .csv, .snv, SQLite)</span>
              <span className="text-emerald-600 font-semibold">Active</span>
            </div>
            <div className="flex justify-between">
              <span className="font-medium">Multi-Window Shell (Data / Output / Syntax)</span>
              <span className="text-emerald-600 font-semibold">Active</span>
            </div>
            <div className="flex justify-between">
              <span className="font-medium">Open Datasets in Session</span>
              <span className="font-semibold">{openDatasets.length}</span>
            </div>
          </div>

          <p className="text-[12.5px]" style={{ color: "var(--snv-text-subtle)" }}>
            Stage 3 desktop shell — full spreadsheet editor (Stage 4), data transforms (Stage 5),
            SPSS syntax engine (Stage 6), and statistical procedures (Stages 8–11) build directly
            on this architecture.
          </p>
        </div>

        <div
          className="flex justify-end border-t px-3 py-2"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <button
            type="button"
            onClick={() => setAboutOpen(false)}
            className="rounded-sm px-4 py-1 text-[12px] font-medium text-white"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            OK
          </button>
        </div>
      </div>
    </div>
  );
};
