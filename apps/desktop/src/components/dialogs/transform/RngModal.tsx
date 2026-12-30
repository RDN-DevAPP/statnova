import React, { useState } from "react";
import { Dices, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";

type DistributionKind = "normal" | "uniform" | "bernoulli" | "poisson";

const STORAGE_SEED_KEY = "statnova.rng_seed";

function loadStoredSeed(): string {
  try {
    return window.localStorage.getItem(STORAGE_SEED_KEY) ?? "2000000";
  } catch {
    return "2000000";
  }
}

export const RngModal: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const applySnapshot = useAppStore((s) => s.applySnapshot);
  const pasteSyntaxToEditor = useAppStore((s) => s.pasteSyntaxToEditor);
  const pushToast = useAppStore((s) => s.pushToast);

  const [useFixedSeed, setUseFixedSeed] = useState(true);
  const [seedText, setSeedText] = useState(loadStoredSeed);
  const [generateVar, setGenerateVar] = useState(true);
  const [targetVar, setTargetVar] = useState("rand_var");
  const [dist, setDist] = useState<DistributionKind>("normal");
  const [paramA, setParamA] = useState("0");
  const [paramB, setParamB] = useState("1");
  const [running, setRunning] = useState(false);

  if (activeDialog !== "transform_rng") return null;

  const parsedSeed = useFixedSeed ? Number.parseInt(seedText, 10) : null;
  const seedValid = !useFixedSeed || (Number.isFinite(parsedSeed) && (parsedSeed ?? 0) >= 0);

  const buildExpression = (): string => {
    const a = paramA.trim() || "0";
    const b = paramB.trim() || "1";
    switch (dist) {
      case "normal":
        return `RV.NORMAL(${a}, ${b})`;
      case "uniform":
        return `RV.UNIFORM(${a}, ${b})`;
      case "bernoulli":
        return `RV.BERNOULLI(${a})`;
      case "poisson":
        return `RV.POISSON(${a})`;
    }
  };

  const buildSyntax = (): string => {
    const lines: string[] = [];
    if (useFixedSeed && seedValid && parsedSeed !== null) {
      lines.push(`SET RNG=MT MTINDEX=${parsedSeed}.`);
    } else {
      lines.push("SET RNG=MT MTINDEX=RANDOM.");
    }
    if (generateVar && targetVar.trim()) {
      lines.push(`COMPUTE ${targetVar.trim()} = ${buildExpression()}.`);
      lines.push("EXECUTE.");
    }
    return lines.join("\n");
  };

  const handleRun = async () => {
    if (!seedValid) {
      pushToast("Seed harus berupa bilangan bulat non-negatif.", "warning");
      return;
    }
    try {
      if (useFixedSeed && parsedSeed !== null) {
        window.localStorage.setItem(STORAGE_SEED_KEY, String(parsedSeed));
      }
    } catch {
      // ignore storage quota errors
    }

    if (!generateVar) {
      pushToast(
        useFixedSeed
          ? `Random Number Generator seed disetel ke ${parsedSeed}.`
          : "Random Number Generator disetel ke mode Random.",
        "info",
      );
      closeDialog();
      return;
    }

    if (!activeDataset || activeDataset.row_count === 0) {
      pushToast("Dataset aktif kosong. Buka dataset atau tambah baris terlebih dahulu.", "warning");
      return;
    }

    const name = targetVar.trim();
    if (!name) {
      pushToast("Nama variabel target wajib diisi.", "warning");
      return;
    }

    setRunning(true);
    try {
      const expr = buildExpression();
      const resp = await tauriApi.transformComputeVariable({
        target_variable: name,
        target_label: `Random (${expr})`,
        target_type: null,
        expression: expr,
        if_condition: null,
        random_seed: useFixedSeed && parsedSeed !== null ? parsedSeed : null,
      });
      await applySnapshot(resp.snapshot);
      pushToast(`Variabel acak '${name}' berhasil dibuat (${expr}).`, "info");
      closeDialog();
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    } finally {
      setRunning(false);
    }
  };

  const handlePaste = async () => {
    await pasteSyntaxToEditor(buildSyntax());
    closeDialog();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <div
        className="w-[480px] rounded-sm border shadow-xl"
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
            <Dices className="h-3.5 w-3.5 text-[var(--snv-accent)]" />
            <span>Random Number Generators</span>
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
            <div className="text-[12.5px] font-semibold uppercase tracking-wide text-[var(--snv-text-subtle)]">
              Starting Point (Mersenne Twister)
            </div>
            <div
              className="space-y-2 rounded-sm border p-2.5"
              style={{
                backgroundColor: "var(--snv-surface-muted)",
                borderColor: "var(--snv-border-subtle)",
              }}
            >
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="radio"
                  checked={!useFixedSeed}
                  onChange={() => setUseFixedSeed(false)}
                />
                <span>Random seed (berubah setiap kali dijalankan)</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="radio"
                  checked={useFixedSeed}
                  onChange={() => setUseFixedSeed(true)}
                />
                <span>Fixed value (reproducible):</span>
                <input
                  type="number"
                  min={0}
                  disabled={!useFixedSeed}
                  value={seedText}
                  onChange={(e) => setSeedText(e.target.value)}
                  className="w-32 rounded-sm border px-2 py-0.5 font-mono text-[13px] disabled:opacity-50"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            </div>
          </section>

          <section className="space-y-2">
            <label className="flex cursor-pointer items-center gap-2 font-medium">
              <input
                type="checkbox"
                checked={generateVar}
                onChange={(e) => setGenerateVar(e.target.checked)}
              />
              <span>Generate random variable into active dataset now</span>
            </label>

            {generateVar && (
              <div
                className="space-y-2.5 rounded-sm border p-2.5"
                style={{
                  backgroundColor: "var(--snv-surface-muted)",
                  borderColor: "var(--snv-border-subtle)",
                }}
              >
                <div className="grid grid-cols-2 gap-2.5">
                  <label className="space-y-1">
                    <span className="block text-[12.5px] text-[var(--snv-text-muted)]">
                      Target Variable
                    </span>
                    <input
                      type="text"
                      value={targetVar}
                      onChange={(e) => setTargetVar(e.target.value)}
                      placeholder="rand_var"
                      className="w-full rounded-sm border px-2 py-1 text-[12px]"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="block text-[12.5px] text-[var(--snv-text-muted)]">
                      Distribution
                    </span>
                    <select
                      value={dist}
                      onChange={(e) => {
                        const next = e.target.value as DistributionKind;
                        setDist(next);
                        if (next === "normal") {
                          setParamA("0");
                          setParamB("1");
                        } else if (next === "uniform") {
                          setParamA("0");
                          setParamB("1");
                        } else if (next === "bernoulli") {
                          setParamA("0.5");
                        } else {
                          setParamA("3");
                        }
                      }}
                      className="w-full rounded-sm border px-2 py-1 text-[12px]"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    >
                      <option value="normal">Normal (mean, sd)</option>
                      <option value="uniform">Uniform (min, max)</option>
                      <option value="bernoulli">Bernoulli (p)</option>
                      <option value="poisson">Poisson (lambda)</option>
                    </select>
                  </label>
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <label className="space-y-1">
                    <span className="block text-[12.5px] text-[var(--snv-text-muted)]">
                      {dist === "normal"
                        ? "Mean"
                        : dist === "uniform"
                          ? "Minimum"
                          : dist === "bernoulli"
                            ? "Probability (p)"
                            : "Lambda (mean)"}
                    </span>
                    <input
                      type="number"
                      step="any"
                      value={paramA}
                      onChange={(e) => setParamA(e.target.value)}
                      className="w-full rounded-sm border px-2 py-1 font-mono text-[12px]"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    />
                  </label>
                  {(dist === "normal" || dist === "uniform") && (
                    <label className="space-y-1">
                      <span className="block text-[12.5px] text-[var(--snv-text-muted)]">
                        {dist === "normal" ? "Std. Deviation" : "Maximum"}
                      </span>
                      <input
                        type="number"
                        step="any"
                        value={paramB}
                        onChange={(e) => setParamB(e.target.value)}
                        className="w-full rounded-sm border px-2 py-1 font-mono text-[12px]"
                        style={{
                          backgroundColor: "var(--snv-surface)",
                          borderColor: "var(--snv-border)",
                        }}
                      />
                    </label>
                  )}
                </div>

                <div className="font-mono text-[12.5px] text-[var(--snv-text-subtle)]">
                  Expression: <strong>{buildExpression()}</strong>
                </div>
              </div>
            )}
          </section>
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
            onClick={() => void handlePaste()}
            className="rounded-sm border px-3 py-1 text-[13px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Paste
          </button>
          <button
            type="button"
            onClick={closeDialog}
            className="rounded-sm border px-3 py-1 text-[13px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={running}
            onClick={() => void handleRun()}
            className="rounded-sm px-4 py-1 text-[13px] font-medium text-white disabled:opacity-50"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            {running ? "Running..." : "OK"}
          </button>
        </div>
      </div>
    </div>
  );
};
