import React, { useMemo, useState } from "react";
import { ArrowLeft, ArrowRight, Search } from "lucide-react";
import type { VariableMetadata } from "../../../types/ipc";
import { MeasureIcon } from "../../editor/MeasureIcon";

export interface TransferBucket {
  id: string;
  label: string;
  mode: "single" | "multiple";
  filter?: "all" | "numeric" | "string";
  selected: string[];
  onChange: (next: string[]) => void;
  heightClass?: string;
}

interface VariableTransferListProps {
  variables: VariableMetadata[];
  buckets: TransferBucket[];
  sourceFilter?: "all" | "numeric" | "string";
  sourceLabel?: string;
  sourceHeightClass?: string;
}

function matchesFilter(v: VariableMetadata, filter: "all" | "numeric" | "string" = "all"): boolean {
  if (filter === "numeric") return v.var_type.kind !== "string";
  if (filter === "string") return v.var_type.kind === "string";
  return true;
}

/**
 * Iconic IBM SPSS dual-pane variable selector with search filter, `<MeasureIcon />`,
 * center transfer arrows (`→` / `←`), and instant double-click transfer.
 */
export const VariableTransferList: React.FC<VariableTransferListProps> = ({
  variables,
  buckets,
  sourceFilter = "all",
  sourceLabel = "Variables:",
  sourceHeightClass = "h-56",
}) => {
  const [search, setSearch] = useState("");
  const [activeSource, setActiveSource] = useState<string | null>(null);
  const [activeTarget, setActiveTarget] = useState<{ bucketId: string; varName: string } | null>(
    null,
  );

  const usedSet = useMemo(() => {
    const s = new Set<string>();
    for (const b of buckets) {
      for (const v of b.selected) s.add(v);
    }
    return s;
  }, [buckets]);

  const available = useMemo(() => {
    const q = search.trim().toLowerCase();
    return variables.filter((v) => {
      if (!matchesFilter(v, sourceFilter)) return false;
      if (usedSet.has(v.name)) return false;
      if (!q) return true;
      return v.name.toLowerCase().includes(q) || (v.label?.toLowerCase().includes(q) ?? false);
    });
  }, [variables, sourceFilter, usedSet, search]);

  const varByName = useMemo(() => {
    const m = new Map<string, VariableMetadata>();
    for (const v of variables) m.set(v.name, v);
    return m;
  }, [variables]);

  const moveToBucket = (bucket: TransferBucket, varName: string) => {
    const meta = varByName.get(varName);
    if (!meta || !matchesFilter(meta, bucket.filter ?? "all")) return;
    if (bucket.mode === "single") {
      bucket.onChange([varName]);
    } else if (!bucket.selected.includes(varName)) {
      bucket.onChange([...bucket.selected, varName]);
    }
    setActiveSource(null);
  };

  const removeFromBucket = (bucket: TransferBucket, varName: string) => {
    bucket.onChange(bucket.selected.filter((n) => n !== varName));
    setActiveTarget(null);
  };

  return (
    <div className="grid grid-cols-12 gap-2.5">
      {/* Left: Available Source Variables */}
      <div className="col-span-5 flex flex-col gap-1">
        <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
          {sourceLabel}
        </span>
        <div className="relative">
          <Search
            className="pointer-events-none absolute left-2 top-2 h-3.5 w-3.5"
            style={{ color: "var(--snv-text-subtle)" }}
          />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Filter variabel..."
            className="h-7 w-full rounded-sm border pl-7 pr-2 text-[13px] outline-none"
            style={{
              backgroundColor: "var(--snv-surface)",
              borderColor: "var(--snv-border)",
              color: "var(--snv-text)",
            }}
          />
        </div>
        <div
          className={`overflow-y-auto rounded-sm border p-1 ${sourceHeightClass}`}
          style={{
            backgroundColor: "var(--snv-surface-muted)",
            borderColor: "var(--snv-border)",
          }}
        >
          {available.length === 0 ? (
            <div
              className="flex h-full items-center justify-center text-[12.5px]"
              style={{ color: "var(--snv-text-subtle)" }}
            >
              Tidak ada variabel tersisa
            </div>
          ) : (
            available.map((v) => {
              const selected = activeSource === v.name;
              return (
                <button
                  key={v.name}
                  type="button"
                  onClick={() => {
                    setActiveSource(v.name);
                    setActiveTarget(null);
                  }}
                  onDoubleClick={() => {
                    const target = buckets.find((b) => matchesFilter(v, b.filter ?? "all"));
                    if (target) moveToBucket(target, v.name);
                  }}
                  className="flex w-full items-center gap-1.5 rounded-sm px-1.5 py-0.5 text-left text-[13px]"
                  style={{
                    backgroundColor: selected ? "var(--snv-chrome-active)" : "transparent",
                  }}
                  title={v.label ? `${v.name} [${v.label}]` : v.name}
                >
                  <MeasureIcon measure={v.measure} varType={v.var_type} size={12} />
                  <span className="truncate font-medium">{v.name}</span>
                  {v.label && (
                    <span
                      className="ml-auto truncate text-xs"
                      style={{ color: "var(--snv-text-subtle)" }}
                    >
                      {v.label}
                    </span>
                  )}
                </button>
              );
            })
          )}
        </div>
      </div>

      {/* Right: One or more target buckets with individual arrows */}
      <div className="col-span-7 flex flex-col gap-2.5">
        {buckets.map((bucket) => {
          const canMoveIn =
            activeSource != null &&
            (() => {
              const m = varByName.get(activeSource);
              return Boolean(m && matchesFilter(m, bucket.filter ?? "all"));
            })();
          const canMoveOut =
            activeTarget !== null && activeTarget.bucketId === bucket.id;

          return (
            <div key={bucket.id} className="grid grid-cols-12 items-start gap-2">
              <div className="col-span-2 flex flex-col items-center justify-center gap-1 pt-5">
                <button
                  type="button"
                  disabled={!canMoveIn}
                  onClick={() => activeSource && moveToBucket(bucket, activeSource)}
                  className="flex h-6 w-8 items-center justify-center rounded-sm border hover:bg-[var(--snv-chrome-hover)] disabled:opacity-35"
                  style={{ borderColor: "var(--snv-border)" }}
                  title={`Pindahkan ke ${bucket.label}`}
                >
                  <ArrowRight className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  disabled={!canMoveOut}
                  onClick={() =>
                    activeTarget && removeFromBucket(bucket, activeTarget.varName)
                  }
                  className="flex h-6 w-8 items-center justify-center rounded-sm border hover:bg-[var(--snv-chrome-hover)] disabled:opacity-35"
                  style={{ borderColor: "var(--snv-border)" }}
                  title={`Keluarkan dari ${bucket.label}`}
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                </button>
              </div>

              <div className="col-span-10 flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  {bucket.label}
                </span>
                <div
                  className={`overflow-y-auto rounded-sm border p-1 ${
                    bucket.heightClass ?? (bucket.mode === "single" ? "min-h-[32px]" : "h-28")
                  }`}
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  {bucket.selected.length === 0 ? (
                    <div
                      className="px-1.5 py-0.5 text-[12.5px] italic"
                      style={{ color: "var(--snv-text-subtle)" }}
                    >
                      {bucket.mode === "single" ? "(Pilih 1 variabel)" : "(Kosong)"}
                    </div>
                  ) : (
                    bucket.selected.map((name) => {
                      const meta = varByName.get(name);
                      const isSel =
                        activeTarget?.bucketId === bucket.id &&
                        activeTarget.varName === name;
                      return (
                        <button
                          key={name}
                          type="button"
                          onClick={() => {
                            setActiveTarget({ bucketId: bucket.id, varName: name });
                            setActiveSource(null);
                          }}
                          onDoubleClick={() => removeFromBucket(bucket, name)}
                          className="flex w-full items-center gap-1.5 rounded-sm px-1.5 py-0.5 text-left text-[13px]"
                          style={{
                            backgroundColor: isSel ? "var(--snv-chrome-active)" : "transparent",
                          }}
                        >
                          {meta && (
                            <MeasureIcon
                              measure={meta.measure}
                              varType={meta.var_type}
                              size={12}
                            />
                          )}
                          <span className="truncate font-medium">{name}</span>
                        </button>
                      );
                    })
                  )}
                </div>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
