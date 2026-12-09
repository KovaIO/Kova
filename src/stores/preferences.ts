import { writable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";

import type { Preferences } from "$types/preferences";
import { normalizeStoredShortcuts } from "$utils/keyboard-shortcuts";
import { applyAccentColor } from "$utils/accent-colors";

export const preferences = writable<Preferences | null>(null);

export function normalizePreferences(prefs: Preferences): Preferences {
  return {
    ...prefs,
    shortcuts: normalizeStoredShortcuts(prefs.shortcuts),
  };
}

let setSeq = 0;

export async function setPreferences(prefs: Preferences) {
  const seq = ++setSeq;
  const normalized = normalizePreferences(prefs);

  try {
    const realBrightness = await invoke<number>("get_brightness");
    normalized.general.monitor_dim = realBrightness;
  } catch {
    // keep DB value if brightness read fails
  }

  // A newer load superseded this one while we awaited brightness
  if (seq !== setSeq) return;

  applyAccentColor(normalized.appearance.accent_color);

  preferences.set(normalized);
}

export async function loadPreferences() {
  const prefs = await invoke<Preferences>("get_preferences");
  await setPreferences(prefs);
}

export async function refreshBrightness() {
  try {
    const realBrightness = await invoke<number>("get_brightness");
    preferences.update((current) =>
      current
        ? {
            ...current,
            general: { ...current.general, monitor_dim: realBrightness },
          }
        : current,
    );
    await invoke("save_monitor_dim", { dim: realBrightness });
  } catch {
    // brightness read failed, keep current value
  }
}
