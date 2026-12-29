import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "./tauriApi";

const STARTUP_CHECK_KEY = "statnova_updater_check_on_startup";

interface RawUpdateMetadata {
  rid: number;
  version: string;
  currentVersion: string;
  body?: string | null;
}

export interface UpdateCheckResult {
  status: "up_to_date" | "available" | "offline_or_unconfigured";
  version?: string;
  body?: string | null;
  message: string;
  installAndRelaunch?: () => Promise<void>;
}

export function getCheckUpdatesOnStartup(): boolean {
  try {
    return localStorage.getItem(STARTUP_CHECK_KEY) === "true";
  } catch {
    return false;
  }
}

export function setCheckUpdatesOnStartup(enabled: boolean): void {
  try {
    localStorage.setItem(STARTUP_CHECK_KEY, enabled ? "true" : "false");
  } catch {
    // ignore storage errors
  }
}

/**
 * Checks for signed StatNova releases from GitHub Releases via `tauri-plugin-updater`.
 * Gracefully degrades when offline, when pubkey is unconfigured, or when endpoint returns 404.
 */
export async function checkForStatNovaUpdate(): Promise<UpdateCheckResult> {
  if (!isTauriRuntime()) {
    return {
      status: "offline_or_unconfigured",
      message: "Auto-updater hanya tersedia pada aplikasi desktop Tauri.",
    };
  }
  try {
    const update = await invoke<RawUpdateMetadata | null>("plugin:updater|check");
    if (!update) {
      return {
        status: "up_to_date",
        message: "StatNova sudah menggunakan versi terbaru.",
      };
    }
    return {
      status: "available",
      version: update.version,
      body: update.body ?? null,
      message: `Versi baru StatNova v${update.version} tersedia.`,
      installAndRelaunch: async () => {
        await invoke("plugin:updater|download_and_install", { rid: update.rid });
        await invoke("plugin:process|restart");
      },
    };
  } catch (err) {
    const raw = err instanceof Error ? err.message : String(err);
    const isUnconfigured =
      raw.toLowerCase().includes("pubkey") ||
      raw.toLowerCase().includes("public key") ||
      raw.toLowerCase().includes("404") ||
      raw.toLowerCase().includes("network") ||
      raw.toLowerCase().includes("dns") ||
      raw.toLowerCase().includes("connect");
    return {
      status: "offline_or_unconfigured",
      message: isUnconfigured
        ? "Pemeriksaan pembaruan tidak tersedia (mode offline, belum ada rilis bertanda tangan, atau pubkey updater belum diisi)."
        : `Pemeriksaan pembaruan dilewati: ${raw}`,
    };
  }
}
