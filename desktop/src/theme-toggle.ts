import { t } from "./i18n";
import {
  applyThemePreference,
  currentTheme,
  nextToggledTheme,
  onThemeApplied,
  readThemePreference,
} from "./theme";

/** Toolbox toolbar sun / moon button beside the language switch. */
export function bindThemeToggle(): void {
  const button = document.querySelector<HTMLButtonElement>("#theme-toggle");
  if (!button) return;

  const refresh = () => {
    const dark = currentTheme() === "dark";
    const label = dark ? t("chat.themeLight") : t("chat.themeDark");
    const preference = readThemePreference();
    const suffix = preference === "system" ? " · " + t("chat.settingsThemeSystem") : "";
    button.setAttribute("aria-label", label);
    button.title = label + suffix;
    button.dataset.themePref = preference;
  };

  button.addEventListener("click", (event) => {
    applyThemePreference(nextToggledTheme(currentTheme()));
    if (event.detail > 0) button.blur();
    refresh();
  });
  onThemeApplied(refresh);
  void import("@tauri-apps/api/event")
    .then(({ listen }) => listen("locale-changed", () => window.setTimeout(refresh, 0)))
    .catch(() => {});
  refresh();
}
