const NATIVE_PROVIDER_PREFIX = "native:";
function isNativeProviderId(id: string | null | undefined): boolean {
  return Boolean(id?.trim().startsWith(NATIVE_PROVIDER_PREFIX));
}

const STORAGE_KEY = "agent-doctor.runtime-model-scope.v1";
const DEFAULT_PROVIDER_SCOPE = "__default__";

export interface ScopedModelSelection {
  providerId: string | null;
  providerTag?: string | null;
  model: string;
}

interface StoredModelScopes {
  byRuntime: Record<string, ScopedModelSelection>;
  byScope: Record<string, string>;
}

export interface SessionModelFields {
  runtime?: string | null;
  providerId?: string | null;
  providerTag?: string | null;
  model?: string | null;
}

function normalizeRuntimeKey(runtime: string | null | undefined): string {
  return (runtime ?? "").trim().toLowerCase();
}

export function modelScopeKey(
  runtime: string,
  providerId: string | null | undefined,
): string {
  const rt = normalizeRuntimeKey(runtime);
  const prov = providerId?.trim() || DEFAULT_PROVIDER_SCOPE;
  return `${rt}::${prov}`;
}

function readScopes(): StoredModelScopes {
  const empty: StoredModelScopes = { byRuntime: {}, byScope: {} };
  try {
    if (typeof localStorage === "undefined") return empty;
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return empty;
    const parsed = JSON.parse(raw) as Partial<StoredModelScopes>;
    return {
      byRuntime:
        parsed && typeof parsed.byRuntime === "object" && parsed.byRuntime
          ? { ...parsed.byRuntime }
          : {},
      byScope:
        parsed && typeof parsed.byScope === "object" && parsed.byScope
          ? { ...parsed.byScope }
          : {},
    };
  } catch {
    return empty;
  }
}

function writeScopes(data: StoredModelScopes): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
  } catch {
    // ignore storage quota / private-mode errors
  }
}

export function rememberRuntimeModelSelection(
  runtime: string,
  selection: ScopedModelSelection,
): void {
  const rt = normalizeRuntimeKey(runtime);
  const model = selection.model.trim();
  if (!rt || !model) return;
  const providerId = selection.providerId?.trim() || null;
  const providerTag = selection.providerTag?.trim() || null;
  const data = readScopes();
  data.byRuntime[rt] = { providerId, providerTag, model };
  data.byScope[modelScopeKey(rt, providerId)] = model;
  writeScopes(data);
}

export function recallRuntimeModelSelection(
  runtime: string,
): ScopedModelSelection | null {
  const rt = normalizeRuntimeKey(runtime);
  if (!rt) return null;
  const entry = readScopes().byRuntime[rt];
  if (!entry || typeof entry.model !== "string" || !entry.model.trim()) {
    return null;
  }
  return {
    providerId: entry.providerId?.trim() || null,
    providerTag: entry.providerTag?.trim() || null,
    model: entry.model.trim(),
  };
}

export function recallScopedModel(
  runtime: string,
  providerId: string | null | undefined,
): string | null {
  const key = modelScopeKey(runtime, providerId);
  const value = readScopes().byScope[key];
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

/**
 * Rebind a session's model fields when switching it to another runtime.
 * Never inherits a bare model from the previous runtime: restores the target
 * runtime's last explicit choice if one exists, otherwise clears to "no override".
 */
export function rebindSessionModelForRuntime(
  session: SessionModelFields,
  nextRuntime: string,
): boolean {
  if (normalizeRuntimeKey(session.runtime) === normalizeRuntimeKey(nextRuntime)) {
    return false;
  }
  const remembered = recallRuntimeModelSelection(nextRuntime);
  if (remembered) {
    session.providerId = remembered.providerId;
    session.providerTag = remembered.providerTag ?? null;
    session.model = remembered.model;
  } else {
    session.providerId = null;
    session.providerTag = null;
    session.model = "";
  }
  return true;
}

/**
 * Seed a brand-new empty session with its own runtime's last explicit model
 * choice, or leave unset so the runtime / active provider uses its own default.
 */
export function applyScopedModelToNewSession(session: SessionModelFields): void {
  if (session.providerId?.trim() || session.model?.trim() || !session.runtime?.trim()) return;
  const remembered = recallRuntimeModelSelection(session.runtime);
  if (!remembered) return;
  session.providerId = remembered.providerId;
  session.providerTag = remembered.providerTag ?? null;
  session.model = remembered.model;
}

/**
 * Resolve the providerId and model to send for a turn without leaking a bare
 * model across runtimes when the user switched runtime on an existing chat.
 */
export function resolveScopedModelForTurn(
  session: SessionModelFields,
  runtimeForTurn: string,
  doctorFallback: { providerId: string; model: string } | null,
): { providerId: string | null; model: string | null } {
  const sessionRt = normalizeRuntimeKey(session.runtime);
  const turnRt = normalizeRuntimeKey(runtimeForTurn);
  if (!sessionRt || sessionRt === turnRt) {
    return {
      providerId: session.providerId?.trim() || doctorFallback?.providerId || null,
      model: session.model?.trim() || doctorFallback?.model || null,
    };
  }
  const remembered = recallRuntimeModelSelection(runtimeForTurn);
  return {
    providerId: remembered?.providerId || doctorFallback?.providerId || null,
    model: remembered?.model || doctorFallback?.model || null,
  };
}

/**
 * Release remembered saved-service scopes that point to a deactivated provider,
 * while keeping native:* account pins and the newly active provider intact.
 */
export function releaseStaleModelScopes(activeId: string | null | undefined): void {
  if (!activeId) return;
  const data = readScopes();
  let changed = false;
  for (const [rt, entry] of Object.entries(data.byRuntime)) {
    if (!entry.providerId || entry.providerId === activeId) continue;
    if (isNativeProviderId(entry.providerId)) continue;
    delete data.byRuntime[rt];
    changed = true;
  }
  for (const key of Object.keys(data.byScope)) {
    const sep = key.indexOf("::");
    const prov = sep >= 0 ? key.slice(sep + 2) : "";
    if (!prov || prov === DEFAULT_PROVIDER_SCOPE || prov === activeId) continue;
    if (isNativeProviderId(prov)) continue;
    delete data.byScope[key];
    changed = true;
  }
  if (changed) writeScopes(data);
}

export function clearRuntimeModelScopes(): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.removeItem(STORAGE_KEY);
  } catch {
    // ignore
  }
}
