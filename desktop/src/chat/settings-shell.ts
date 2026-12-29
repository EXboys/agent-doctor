import type { UiCustomization, UiSettingsShell } from "../ipc";

/** Stable section ids — must match `data-settings-nav` / panel ids in chat.html. */
export const SETTINGS_NAV_IDS = [
  "appearance",
  "conversation",
  "voice",
  "phrases",
  "control",
  "phone",
  "language",
  "archive",
  "feedback",
  "about",
] as const;

export type SettingsNavId = (typeof SETTINGS_NAV_IDS)[number];

/** Stable settings row ids — must match `data-settings-item` in chat.html. */
export const SETTINGS_ITEM_IDS = [
  "theme",
  "island",
  "island_idle",
  "read_comfort",
  "custom_shell",
  "voice",
  "enter_send",
  "phrases",
  "phrases_list",
  "import_chat",
  "archived",
  "read_image",
  "auto_approve",
  "knowledge_sync",
  "computer",
  "browser",
  "phone_qr",
  "phone_channel",
  "phone_node",
  "phone_node_relax",
  "phone_transcript",
  "language",
  "about_version",
  "feedback",
] as const;

export type SettingsItemId = (typeof SETTINGS_ITEM_IDS)[number];

/** Official filled catalog used as merge baseline and render fallback. */
export function officialSettingsShell(): UiSettingsShell {
  const nav: UiSettingsShell["nav"] = {};
  SETTINGS_NAV_IDS.forEach((id, index) => {
    nav[id] = { visible: true, order: (index + 1) * 10 };
  });
  const items: UiSettingsShell["items"] = {};
  SETTINGS_ITEM_IDS.forEach((id, index) => {
    items[id] = { visible: true, order: (index + 1) * 10 };
  });
  return { nav, items };
}

/** Merge sparse user overrides onto the official catalog. */
export function resolveSettingsShell(custom?: UiSettingsShell | null): UiSettingsShell {
  const base = officialSettingsShell();
  if (!custom) return base;
  for (const id of SETTINGS_NAV_IDS) {
    const override = custom.nav?.[id];
    if (override) {
      base.nav[id] = {
        visible: override.visible !== false,
        order: typeof override.order === "number" ? override.order : base.nav[id]!.order,
      };
    }
  }
  for (const id of SETTINGS_ITEM_IDS) {
    const override = custom.items?.[id];
    if (override) {
      base.items[id] = {
        visible: override.visible !== false,
        order: typeof override.order === "number" ? override.order : base.items[id]!.order,
      };
    }
  }
  // Safety: never hide every nav section; keep customization recovery row.
  if (SETTINGS_NAV_IDS.every((id) => base.nav[id] && !base.nav[id]!.visible)) {
    base.nav.appearance = { visible: true, order: base.nav.appearance?.order ?? 10 };
  }
  base.items.custom_shell = {
    visible: true,
    order: base.items.custom_shell?.order ?? 40,
  };
  return base;
}

/**
 * Apply nav / item visibility and order to the live settings DOM.
 * Behavior bindings stay on stable ids; this only rearranges what the user sees.
 */
export function applySettingsShellToDom(custom: UiCustomization): void {
  if (typeof document === "undefined" || typeof document.querySelector !== "function") return;
  const shell = resolveSettingsShell(custom.settings);

  const menu = document.querySelector<HTMLElement>(".chat-settings-menu");
  if (menu) {
    const buttons = [
      ...menu.querySelectorAll<HTMLElement>("[data-settings-nav]"),
    ];
    buttons.sort((a, b) => {
      const idA = a.dataset.settingsNav ?? "";
      const idB = b.dataset.settingsNav ?? "";
      return (shell.nav[idA]?.order ?? 999) - (shell.nav[idB]?.order ?? 999);
    });
    for (const button of buttons) {
      const id = button.dataset.settingsNav ?? "";
      const entry = shell.nav[id];
      const visible = entry ? entry.visible : true;
      button.hidden = !visible;
      button.dataset.settingsNavHidden = visible ? "0" : "1";
      menu.appendChild(button);
    }
  }

  const rows = [
    ...document.querySelectorAll<HTMLElement>("[data-settings-item]"),
  ];
  // Group by parent card so order only reshuffles siblings.
  const byParent = new Map<HTMLElement, HTMLElement[]>();
  for (const row of rows) {
    const parent = row.parentElement;
    if (!parent) continue;
    const list = byParent.get(parent) ?? [];
    list.push(row);
    byParent.set(parent, list);
  }
  for (const [parent, siblings] of byParent) {
    siblings.sort((a, b) => {
      const idA = a.dataset.settingsItem ?? "";
      const idB = b.dataset.settingsItem ?? "";
      return (shell.items[idA]?.order ?? 999) - (shell.items[idB]?.order ?? 999);
    });
    for (const row of siblings) {
      const id = row.dataset.settingsItem ?? "";
      const entry = shell.items[id];
      const visible = entry ? entry.visible : true;
      row.hidden = !visible;
      row.dataset.settingsItemHidden = visible ? "0" : "1";
    }
    // A lone row is not a reorder. Moving it would shove a card such as the
    // phone download block to the end of the page.
    if (siblings.length < 2) continue;
    for (const row of siblings) {
      parent.appendChild(row);
    }
  }
}

/** Nav ids currently allowed by customization (ignores search filter). */
export function visibleSettingsNavIds(custom?: UiCustomization | null): SettingsNavId[] {
  const shell = resolveSettingsShell(custom?.settings);
  return SETTINGS_NAV_IDS.filter((id) => shell.nav[id]?.visible !== false);
}

/**
 * Search text for one settings section, ignoring rows/nav the customization layer hid.
 * Hidden DOM still has textContent; scanning it would resurface buried entries.
 */
export function collectVisibleSettingsSearchText(
  nav: HTMLElement | null,
  panel: HTMLElement | null,
): string {
  if (!nav || nav.hidden || nav.dataset.settingsNavHidden === "1") return "";
  const parts: string[] = [nav.textContent ?? ""];
  if (!panel) return parts.join(" ");
  const items = [...panel.querySelectorAll<HTMLElement>("[data-settings-item]")];
  if (items.length === 0) {
    if (!panel.hidden) parts.push(panel.textContent ?? "");
    return parts.join(" ");
  }
  for (const item of items) {
    if (item.hidden || item.dataset.settingsItemHidden === "1") continue;
    parts.push(item.textContent ?? "");
  }
  return parts.join(" ");
}
