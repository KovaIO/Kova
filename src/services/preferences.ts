import { get } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";

import { preferences, normalizePreferences } from "$stores/preferences";
import type {
  AppearancePreferences,
  ClipboardPreferences,
  GeneralPreferences,
  Preferences,
  Shortcut,
} from "$types/preferences";
import {
  shortcutsForApi,
  normalizeStoredShortcuts,
} from "$utils/keyboard-shortcuts";

type UpdatableSection = keyof Pick<
  Preferences,
  "general" | "clipboard" | "appearance"
>;

const UPDATE_COMMANDS: Record<UpdatableSection, string> = {
  general: "update_general_preferences",
  clipboard: "update_clipboard_preferences",
  appearance: "update_appearance_preferences",
};

async function updateSection<S extends UpdatableSection>(
  section: S,
  patch: Partial<Preferences[S]>,
): Promise<void> {
  const current = get(preferences);
  if (!current) {
    throw new Error("Preferences not loaded");
  }

  const prefs = { ...current[section], ...patch };

  preferences.update((c) =>
    c ? ({ ...c, [section]: { ...c[section], ...patch } } as Preferences) : c,
  );

  try {
    await invoke(UPDATE_COMMANDS[section], { prefs });
  } catch (e) {
    preferences.update((c) =>
      c ? ({ ...c, [section]: current[section] } as Preferences) : c,
    );
    throw e;
  }
}

export function updateGeneral(patch: Partial<GeneralPreferences>) {
  return updateSection("general", patch);
}

export function updateClipboard(patch: Partial<ClipboardPreferences>) {
  return updateSection("clipboard", patch);
}

export function updateAppearance(patch: Partial<AppearancePreferences>) {
  return updateSection("appearance", patch);
}

export function updateShortcuts(shortcuts: Shortcut[]) {
  const normalized = normalizeStoredShortcuts(shortcuts);
  const previous = get(preferences)?.shortcuts;

  preferences.update((current) =>
    current
      ? normalizePreferences({ ...current, shortcuts: normalized })
      : current,
  );

  return invoke("update_shortcuts", {
    shortcuts: shortcutsForApi(normalized),
  }).catch((e) => {
    if (previous) {
      preferences.update((current) =>
        current ? { ...current, shortcuts: previous } : current,
      );
    }
    throw e;
  });
}

export function getBrightness(): Promise<number> {
  return invoke("get_brightness");
}
