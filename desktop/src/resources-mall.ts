
import { t } from "./i18n";
import { teamupsLoginFailure, teamupsMallInstallFailure, withErrorDetail } from "./friendly-error";
import type { TeamupsAccountStatus, TeamupsCatalogItem } from "./types";
import { resourcesState, toolFiltersEl, toolsListEl, toolsEmptyEl, toolsFootnoteEl, mallAccountEl, mallAccountStatusEl, mallLoginEl, mallLogoutEl } from "./resources-state";
import type { MallFilter } from "./resources-state";
import { defaultToolsFootnote, renderResourcesList, rowMatchesQuery, setSkillsFootnote, skillsPanelActive, syncSkillsFootnote } from "./resources";
import { buildMcpRows, loadMcpStatus } from "./resources-browser";
import { appendFilterChip, appendResourceRow, appendUnifiedSkillRow, entryFromMallItem, isStoreScope, loadSkills, mountSkill, renderSkillsList } from "./resources-skills";
import { listTeamupsMallCatalog, teamupsAccountStatus, startTeamupsLogin, signOutTeamups, installTeamupsMallItem, installTeamupsResource, openBrowserUrl } from "./ipc";

export function applyAccountOwnership(): void {
  if (!resourcesState.lastMallCatalog || !resourcesState.lastTeamupsAccount?.signed_in) return;
  const account = resourcesState.lastTeamupsAccount as TeamupsAccountStatus & {
    packCount?: number;
  };
  const owned = new Set(
    (account.packs ?? []).map((slug) => slug.trim()).filter(Boolean),
  );
  if (owned.size === 0) return;
  for (const item of resourcesState.lastMallCatalog.items) {
    if (owned.has(item.id) || (item.pack_slug && owned.has(item.pack_slug))) {
      item.owned = true;
    }
  }
  const base = resourcesState.lastMallCatalog.base_url.replace(/\/$/, "");
  for (const slug of owned) {
    if (resourcesState.lastMallCatalog.items.some((item) => item.id === slug)) continue;
    resourcesState.lastMallCatalog.items.push({
      id: slug,
      kind: "pack",
      name: slug,
      description: "",
      free: false,
      price_label: null,
      owned: true,
      installed: false,
      skill_count: null,
      pack_slug: slug,
      purchase_url: base ? `${base}/packs/${slug}` : null,
      version: null,
    });
  }
}

export function isMallToolItem(item: TeamupsCatalogItem): boolean {
  const kind = item.kind.trim().toLowerCase();
  return kind === "mcp" || kind === "tool" || kind === "tools";
}

export function mallToolPool(): TeamupsCatalogItem[] {
  return (resourcesState.lastMallCatalog?.items ?? []).filter(isMallToolItem);
}

/** Free items first (storefront resources + free packs), then owned, then paid. */
function mallSort(a: TeamupsCatalogItem, b: TeamupsCatalogItem): number {
  return Number(b.free) - Number(a.free) || Number(b.owned) - Number(a.owned);
}

export function filteredMallToolItems(): TeamupsCatalogItem[] {
  return mallToolPool()
    .filter((item) => {
      if (resourcesState.mallFilter === "free" && !item.free) return false;
      if (resourcesState.mallFilter === "paid" && item.free) return false;
      if (!resourcesState.resourceQuery) return true;
      const blob = `${item.name} ${item.description} ${item.id}`.toLowerCase();
      return blob.includes(resourcesState.resourceQuery);
    })
    .sort(mallSort);
}

export function filteredMallItems(): TeamupsCatalogItem[] {
  const items = resourcesState.lastMallCatalog?.items ?? [];
  return items
    .filter((item) => {
      if (resourcesState.mallFilter === "free" && !item.free) return false;
      if (resourcesState.mallFilter === "paid" && item.free) return false;
      if (resourcesState.mallFilter === "pack" && item.kind !== "pack") return false;
      if (resourcesState.mallFilter === "skill" && item.kind !== "skill") return false;
      if (!resourcesState.resourceQuery) return true;
      const blob = `${item.name} ${item.description} ${item.id} ${item.kind}`.toLowerCase();
      return blob.includes(resourcesState.resourceQuery);
    })
    .sort(mallSort);
}

export function renderToolsList(): void {
  if (isStoreScope()) {
    if (resourcesState.mallCatalogLoading && !resourcesState.lastMallCatalog) {
      toolsListEl.replaceChildren();
      toolsEmptyEl.hidden = false;
      toolsEmptyEl.textContent = t("resources.mallLoading");
      toolsFootnoteEl.textContent = t("resources.mallLoading");
      return;
    }
    if (resourcesState.mallFilter === "pack" || resourcesState.mallFilter === "skill") resourcesState.mallFilter = "all";
    toolFiltersEl.replaceChildren();
    const mallChips: Array<{ id: MallFilter; label: string }> = [
      { id: "all", label: t("resources.filterAll") },
      { id: "free", label: t("resources.mallFilterFree") },
      { id: "paid", label: t("resources.mallFilterPaid") },
    ];
    for (const chip of mallChips) {
      appendFilterChip(
        chip.label,
        resourcesState.mallFilter === chip.id,
        () => {
          resourcesState.mallFilter = chip.id;
          renderToolsList();
        },
        { mallFilter: chip.id },
        toolFiltersEl,
      );
    }
    const items = filteredMallToolItems();
    toolsListEl.replaceChildren();
    toolsEmptyEl.hidden = items.length > 0;
    toolsEmptyEl.textContent = resourcesState.resourceQuery ? t("chat.resourcesNoMatch") : t("resources.emptyToolsStore");
    for (const item of items) {
      const entry = entryFromMallItem(item);
      if (entry) appendUnifiedSkillRow(toolsListEl, entry);
    }
    toolsFootnoteEl.textContent = resourcesState.skillsStatusMessage ?? defaultToolsFootnote();
    return;
  }

  toolFiltersEl.replaceChildren();
  appendFilterChip(
    t("resources.filterAll"),
    resourcesState.toolFilter === "all",
    () => {
      resourcesState.toolFilter = "all";
      renderToolsList();
    },
    { toolFilter: "all" },
    toolFiltersEl,
  );
  appendFilterChip(
    t("resources.filterIssue"),
    resourcesState.toolFilter === "issue",
    () => {
      resourcesState.toolFilter = "issue";
      renderToolsList();
    },
    { toolFilter: "issue" },
    toolFiltersEl,
  );

  const allRows = buildMcpRows();
  const rows = allRows.filter((row) => {
    if (resourcesState.toolFilter === "issue" && !row.issue) return false;
    return rowMatchesQuery(row);
  });

  toolsListEl.replaceChildren();
  toolsEmptyEl.hidden = rows.length > 0;
  toolsEmptyEl.textContent = resourcesState.resourceQuery ? t("chat.resourcesNoMatch") : t("resources.emptyTools");
  for (const row of rows) {
    appendResourceRow(toolsListEl, row, t("resources.toolBadge"));
  }
  toolsFootnoteEl.textContent = resourcesState.skillsStatusMessage ?? defaultToolsFootnote();
}

export function canInstallMallItem(item: TeamupsCatalogItem): boolean {
  return item.free || item.owned;
}

export function renderMallAccount(): void {
  const signedIn = Boolean(resourcesState.lastTeamupsAccount?.signed_in);
  mallAccountEl.classList.toggle("is-signed-in", signedIn);
  mallLoginEl.hidden = signedIn;
  mallLogoutEl.hidden = !signedIn;
  mallLoginEl.disabled = resourcesState.mallLoginInFlight;
  mallLogoutEl.disabled = resourcesState.mallLoginInFlight;
  if (resourcesState.mallLoginInFlight) {
    mallAccountStatusEl.textContent = t("resources.mallLoggingIn");
  } else if (signedIn) {
    mallAccountStatusEl.textContent = t("resources.mallAccountSignedIn", {
      count: String(resourcesState.lastTeamupsAccount?.pack_count ?? 0),
    });
  } else {
    mallAccountStatusEl.textContent = t("resources.mallAccountSignedOut");
  }
}

/** Re-read the saved TeamUps login. The provider page and this window share one account. */
export async function refreshMallAccount(): Promise<void> {
  const account = await teamupsAccountStatus().catch(() => null);
  if (!account) return;
  resourcesState.lastTeamupsAccount = account;
  applyAccountOwnership();
  renderMallAccount();
  if (!isStoreScope()) return;
  if (resourcesState.activeSection === "tools") renderToolsList();
  else if (skillsPanelActive()) renderResourcesList();
}

let mallLoadInFlight: Promise<void> | null = null;

function paintMallPlaceholder(): void {
  if (skillsPanelActive() && isStoreScope()) renderSkillsList();
  else if (resourcesState.activeSection === "tools" && isStoreScope()) renderToolsList();
}

async function loadMallNow(): Promise<void> {
  // The account is a local read; paint the login banner as soon as it lands
  // instead of holding it behind the catalog's network fetch — a signed-in
  // banner must not wait on, or flash signed-out behind, a slow catalog.
  const firstLoad = !resourcesState.lastMallCatalog;
  if (firstLoad) resourcesState.mallCatalogLoading = true;
  void refreshMallAccount();
  try {
    resourcesState.lastMallCatalog = await listTeamupsMallCatalog();
  } catch (error) {
    resourcesState.mallCatalogLoading = false;
    if (!resourcesState.lastMallCatalog && isStoreScope()) {
      setSkillsFootnote(withErrorDetail(t("resources.mallLoadFailed"), error));
      renderMallAccount();
      paintMallPlaceholder();
    }
    return;
  }
  resourcesState.mallCatalogLoading = false;
  if (firstLoad && isStoreScope()) setSkillsFootnote(null);
  applyAccountOwnership();
  if (skillsPanelActive()) renderResourcesList();
  else if (resourcesState.activeSection === "tools" && isStoreScope()) renderToolsList();
}

export function loadMall(opts?: { force?: boolean }): Promise<void> {
  if (!resourcesState.lastMallCatalog && isStoreScope()) {
    resourcesState.mallCatalogLoading = true;
    setSkillsFootnote(t("resources.mallLoading"));
    paintMallPlaceholder();
  }
  if (!opts?.force && mallLoadInFlight) return mallLoadInFlight;
  const run = loadMallNow().finally(() => {
    if (mallLoadInFlight === run) mallLoadInFlight = null;
  });
  mallLoadInFlight = run;
  return run;
}

export function noteMallLoginFinished(status: string, message?: string): void {
  if (!resourcesState.mallLoginInFlight) return;
  resourcesState.mallLoginInFlight = false;
  if (status === "approved") {
    setSkillsFootnote(t("resources.mallLoginOk"));
    void loadMall({ force: true });
    return;
  }
  setSkillsFootnote(
    status === "expired" || status === "denied"
      ? t("resources.mallLoginExpired")
      : teamupsLoginFailure(message || ""),
  );
  renderMallAccount();
}

export async function startMallLogin(): Promise<void> {
  if (resourcesState.mallLoginInFlight) return;
  resourcesState.mallLoginInFlight = true;
  renderMallAccount();
  setSkillsFootnote(t("resources.mallLoggingIn"));
  try {
    const started = await startTeamupsLogin();
    await openBrowserUrl(started.verification_url);
  } catch (error) {
    resourcesState.mallLoginInFlight = false;
    setSkillsFootnote(teamupsLoginFailure(error));
    renderMallAccount();
  }
}

export async function signOutMallAccount(): Promise<void> {
  if (resourcesState.mallLoginInFlight) return;
  try {
    resourcesState.lastTeamupsAccount = await signOutTeamups();
    setSkillsFootnote(t("resources.mallLogoutOk"));
    await loadMall({ force: true });
  } catch (error) {
    setSkillsFootnote(withErrorDetail(t("resources.mallLoginFailed"), error));
  }
}

export async function openMallPurchase(item: TeamupsCatalogItem): Promise<void> {
  const url = item.purchase_url?.trim();
  if (!url) {
    setSkillsFootnote(t("resources.mallInstallFailed"));
    return;
  }
  try {
    await openBrowserUrl(url);
    resourcesState.skillsStatusMessage = null;
    syncSkillsFootnote();
  } catch (error) {
    setSkillsFootnote(withErrorDetail(t("resources.mallInstallFailed"), error));
  }
}

export async function installMallItem(
  item: TeamupsCatalogItem,
  button: HTMLButtonElement,
): Promise<void> {
  if (resourcesState.mallActionInFlight) {
    setSkillsFootnote(t("resources.mallBusy"));
    return;
  }
  resourcesState.mallActionInFlight = true;
  resourcesState.mallActionItemId = item.id;
  button.disabled = true;
  const previous = button.textContent;
  button.textContent = t("resources.mallInstalling");
  setSkillsFootnote(t("resources.mallInstalling"));
  try {
    // Storefront resources (/resources) install straight from their hosted zip;
    // TeamUps packs/skills go through the pack manifest sync.
    const report =
      item.origin === "resource"
        ? await installTeamupsResource({ id: item.id })
        : await installTeamupsMallItem({
            kind: item.kind,
            id: item.id,
            packSlug:
              item.kind === "skill"
                ? (item.pack_slug?.trim() || item.id)
                : item.pack_slug,
          });
    if (item.kind === "skill") {
      // One-click install: land the skill on this computer, then put it on the
      // agents right away — no second "one-click install" step to confuse.
      resourcesState.skillsStatusMessage = null;
      await mountSkill(item.id);
      await Promise.all([loadMall(), loadMcpStatus()]);
    } else {
      setSkillsFootnote(t("resources.mallInstallOk", {
        installed: String(report.installed),
      }));
      if (resourcesState.activeSection === "skills") {
        resourcesState.skillFilter = "issue";
        resourcesState.highlightSkillKey = null;
      }
      await Promise.all([loadMall(), loadSkills(), loadMcpStatus()]);
    }
  } catch (error) {
    setSkillsFootnote(teamupsMallInstallFailure(error));
    button.disabled = false;
    button.textContent = previous;
  } finally {
    resourcesState.mallActionInFlight = false;
    resourcesState.mallActionItemId = null;
    if (skillsPanelActive()) renderResourcesList();
  }
}
