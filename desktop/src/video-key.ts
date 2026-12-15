import { t } from "./i18n";
import {
  getVideoConfig,
  selectVideoProvider,
  setVideoModel,
  upsertPersonalProvider,
  verifyVideoKey,
} from "./ipc";
import { setProviderBrandIcon } from "./provider-brand";
import type { PersonalProviderListItem, VideoConfigDocument, VideoKeyChoice } from "./types";

const SLOTS = [
  {
    vendor: "happywan",
    url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    model: "qwen3.8-max",
    providerName: "HappyWan",
  },
  {
    vendor: "seedance",
    url: "https://ark.cn-beijing.volces.com/api/v3",
    model: "doubao-seed-evolving",
    providerName: "Seedance",
  },
] as const;

const EMPTY_DOC: VideoConfigDocument = {
  choices: [],
  vendor: null,
  selected_provider_id: null,
  model: "happywan",
  verified: false,
  status: "",
};

function nameLabel(vendor: string): string {
  return vendor === "seedance" ? t("resources.videoSeedanceName") : t("resources.videoHappyWanName");
}

function sourceLabel(vendor: string): string {
  return vendor === "seedance"
    ? t("resources.videoSeedanceSource")
    : t("resources.videoHappyWanSource");
}

function brandAvatar(vendor: string): HTMLElement {
  const avatar = document.createElement("span");
  avatar.className = "provider-avatar";
  avatar.setAttribute("aria-hidden", "true");
  const preset = vendor === "seedance" ? "volcengine" : "qwen";
  setProviderBrandIcon(avatar, preset);
  uniquifySvgIds(avatar, `video-${vendor}`);
  return avatar;
}

/** Two cards on one page must not share a gradient id. */
function uniquifySvgIds(el: HTMLElement, suffix: string): void {
  const ids = [...el.innerHTML.matchAll(/\bid="([^"]+)"/g)].map((match) => match[1]);
  let html = el.innerHTML;
  for (const id of ids) {
    const next = `${id}-${suffix}`;
    html = html.split(`id="${id}"`).join(`id="${next}"`).split(`url(#${id})`).join(`url(#${next})`);
  }
  if (html !== el.innerHTML) el.innerHTML = html;
}

function pasteLabel(vendor: string): string {
  return vendor === "seedance" ? t("resources.videoPasteSeedance") : t("resources.videoPasteHappyWan");
}

function statusLine(doc: VideoConfigDocument): string {
  if (doc.status === "bad_key") return t("resources.videoBadKey");
  if (doc.status === "unreachable") return t("resources.videoUnreachable");
  if (doc.status === "missing") return t("resources.videoEmpty");
  if (doc.status === "ok" || doc.verified) return t("resources.videoReady");
  if (doc.selected_provider_id) return t("resources.videoNeedVerify");
  return "";
}

/** Coding-plan hosts write code. They are not a video key. */
export function isCodingPlanUrl(url: string): boolean {
  const lower = url.toLowerCase();
  return (
    lower.includes("coding.dashscope") ||
    lower.includes("coding-intl.dashscope") ||
    lower.includes("/api/coding")
  );
}

export function videoProviderDraft(vendor: "happywan" | "seedance"): {
  name: string;
  url: string;
  model: string;
} {
  const slot = SLOTS.find((item) => item.vendor === vendor) ?? SLOTS[0];
  return { name: slot.providerName, url: slot.url, model: slot.model };
}

export function videoProviderMatches(url: string, vendor: string, name = ""): boolean {
  if (isCodingPlanUrl(url)) return false;
  if (matchesVendor(url, vendor)) return true;
  const trimmed = name.trim().toLowerCase();
  return trimmed === vendor;
}

function matchesVendor(url: string, vendor: string): boolean {
  if (isCodingPlanUrl(url)) return false;
  const lower = url.toLowerCase();
  if (vendor === "happywan") return lower.includes("happywan") || lower.includes("dashscope");
  return (
    lower.includes("seedance") ||
    lower.includes("volces.com") ||
    lower.includes("volcengine.com")
  );
}

export type VideoKeyFormOptions = {
  onSaved?: () => void;
  /** Opens the shared provider form. Without this, the row keeps a key box. */
  onEdit?: (vendor: "happywan" | "seedance", providerId: string | null) => void;
};

/** The shared video-key form. With onEdit, each row opens that form instead of an inline key box. */
export async function paintVideoKeyForm(
  root: HTMLElement,
  options: VideoKeyFormOptions,
  existing?: VideoConfigDocument,
): Promise<void> {
  root.replaceChildren();
  let doc = existing ?? EMPTY_DOC;
  let loadFailed = false;
  if (!existing) {
    try {
      doc = await getVideoConfig();
    } catch {
      loadFailed = true;
      doc = EMPTY_DOC;
    }
  }

  const note = document.createElement("p");
  note.className = "section-footnote";
  note.textContent = loadFailed ? t("resources.videoReadFailed") : statusLine(doc);

  const list = document.createElement("ul");
  list.className = "provider-list";
  for (const slot of SLOTS) {
    const saved = doc.choices.filter((choice) => choice.vendor === slot.vendor);
    if (saved.length === 0) {
      list.appendChild(pasteRow(root, options, slot, note));
      continue;
    }
    for (const choice of saved) {
      list.appendChild(choiceRow(root, options, choice, note));
    }
  }
  root.appendChild(list);
  root.appendChild(note);

  if (doc.vendor === "happywan" && doc.selected_provider_id) {
    root.appendChild(speedRow(root, options, doc, note));
  }
}

function choiceRow(
  root: HTMLElement,
  options: VideoKeyFormOptions,
  choice: VideoKeyChoice,
  note: HTMLElement,
): HTMLLIElement {
  const li = document.createElement("li");
  li.className = `provider-item${choice.selected ? " is-active" : ""}`;

  const main = document.createElement("div");
  main.className = "provider-item-main";
  const title = document.createElement("p");
  title.className = "provider-item-title";
  const name = document.createElement("span");
  name.className = "provider-item-name";
  name.textContent = choice.name.trim() || nameLabel(choice.vendor);
  title.appendChild(name);
  const sub = document.createElement("p");
  sub.className = "provider-item-sub";
  const meta = document.createElement("span");
  meta.className = "provider-item-note";
  meta.textContent = choice.api_key_hint
    ? `${sourceLabel(choice.vendor)} · ${choice.api_key_hint}`
    : sourceLabel(choice.vendor);
  sub.appendChild(meta);
  main.append(title, sub);

  const actions = document.createElement("div");
  actions.className = "provider-item-actions";
  if (choice.selected) {
    const using = document.createElement("span");
    using.className = "provider-badge";
    using.textContent = t("resources.videoInUse");
    title.appendChild(using);
    if (options.onEdit) {
      actions.appendChild(editButton(options, choice.vendor as "happywan" | "seedance", choice.provider_id));
    } else {
      const verify = document.createElement("button");
      verify.type = "button";
      verify.className = "btn-secondary btn-compact";
      verify.textContent = t("resources.videoVerify");
      verify.addEventListener("click", () => {
        verify.disabled = true;
        void verifyVideoKey()
          .then((next) => paintVideoKeyForm(root, options, next))
          .catch(() => {
            verify.disabled = false;
            note.textContent = t("resources.videoUnreachable");
          });
      });
      actions.appendChild(verify);
    }
  } else {
    const use = document.createElement("button");
    use.type = "button";
    use.className = "btn-secondary btn-compact";
    use.textContent = t("resources.videoUse");
    use.addEventListener("click", () => {
      use.disabled = true;
      void selectVideoProvider(choice.provider_id)
        .then((next) => paintVideoKeyForm(root, options, next))
        .catch(() => {
          use.disabled = false;
          note.textContent = t("resources.videoReadFailed");
        });
    });
    actions.appendChild(use);
    if (options.onEdit && (choice.vendor === "happywan" || choice.vendor === "seedance")) {
      actions.appendChild(editButton(options, choice.vendor, choice.provider_id));
    }
  }
  li.append(brandAvatar(choice.vendor), main, actions);
  return li;
}

function editButton(
  options: VideoKeyFormOptions,
  vendor: "happywan" | "seedance",
  providerId: string | null,
): HTMLButtonElement {
  const edit = document.createElement("button");
  edit.type = "button";
  edit.className = "btn-secondary btn-compact";
  edit.textContent = t("personal.edit");
  edit.addEventListener("click", () => {
    options.onEdit?.(vendor, providerId);
  });
  return edit;
}

function pasteRow(
  root: HTMLElement,
  options: VideoKeyFormOptions,
  slot: (typeof SLOTS)[number],
  note: HTMLElement,
): HTMLLIElement {
  if (options.onEdit) {
    const li = document.createElement("li");
    li.className = "provider-item";
    const main = document.createElement("div");
    main.className = "provider-item-main";
    const title = document.createElement("p");
    title.className = "provider-item-title";
    const name = document.createElement("span");
    name.className = "provider-item-name";
    name.textContent = nameLabel(slot.vendor);
    title.appendChild(name);
    const sub = document.createElement("p");
    sub.className = "provider-item-sub";
    const meta = document.createElement("span");
    meta.className = "provider-item-note";
    meta.textContent = sourceLabel(slot.vendor);
    sub.appendChild(meta);
    main.append(title, sub);
    const actions = document.createElement("div");
    actions.className = "provider-item-actions";
    actions.appendChild(editButton(options, slot.vendor, null));
    li.append(brandAvatar(slot.vendor), main, actions);
    return li;
  }

  const li = document.createElement("li");
  li.className = "provider-item";

  const main = document.createElement("div");
  main.className = "provider-item-main";
  const title = document.createElement("p");
  title.className = "provider-item-title";
  const name = document.createElement("span");
  name.className = "provider-item-name";
  name.textContent = nameLabel(slot.vendor);
  title.appendChild(name);
  const input = document.createElement("input");
  input.type = "password";
  input.className = "field-input video-key-input";
  input.autocomplete = "off";
  input.spellcheck = false;
  input.placeholder = pasteLabel(slot.vendor);
  input.setAttribute("aria-label", pasteLabel(slot.vendor));
  main.append(title, input);

  const actions = document.createElement("div");
  actions.className = "provider-item-actions";
  const save = document.createElement("button");
  save.type = "button";
  save.className = "btn-secondary btn-compact";
  save.textContent = t("resources.videoVerify");
  save.addEventListener("click", () => {
    const key = input.value.trim();
    if (!key) {
      note.textContent = t("resources.videoNeedKey");
      input.focus();
      return;
    }
    save.disabled = true;
    void savePastedKey(slot, key)
      .then(async (next) => {
        await paintVideoKeyForm(root, options, next);
        options.onSaved?.();
      })
      .catch(() => {
        save.disabled = false;
        note.textContent = t("resources.videoReadFailed");
      });
  });
  actions.appendChild(save);
  li.append(brandAvatar(slot.vendor), main, actions);
  return li;
}

async function savePastedKey(
  slot: (typeof SLOTS)[number],
  key: string,
): Promise<VideoConfigDocument> {
  const saved = await upsertPersonalProvider({
    id: null,
    name: slot.providerName,
    url: slot.url,
    key,
    model: slot.model,
    protocol: "openai",
    activate: false,
  });
  const created = newestVendorProvider(saved.providers, slot.vendor);
  if (!created) throw new Error("provider missing");
  await selectVideoProvider(created.id);
  return verifyVideoKey();
}

function newestVendorProvider(
  providers: PersonalProviderListItem[],
  vendor: string,
): PersonalProviderListItem | undefined {
  return [...providers].reverse().find((item) => matchesVendor(item.url, vendor));
}

function speedRow(
  root: HTMLElement,
  options: VideoKeyFormOptions,
  doc: VideoConfigDocument,
  note: HTMLElement,
): HTMLDivElement {
  const speed = document.createElement("div");
  speed.className = "video-key-speed";
  const label = document.createElement("span");
  label.textContent = t("resources.videoSpeed");
  speed.appendChild(label);
  for (const [model, copy] of [
    ["happywan", t("resources.videoSpeedStandard")],
    ["happywan-prime", t("resources.videoSpeedFast")],
  ] as const) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = `btn-secondary btn-compact${doc.model === model ? " is-on" : ""}`;
    button.textContent = copy;
    button.addEventListener("click", () => {
      if (doc.model === model) return;
      button.disabled = true;
      void setVideoModel(model)
        .then((next) => paintVideoKeyForm(root, options, next))
        .catch(() => {
          button.disabled = false;
          note.textContent = t("resources.videoReadFailed");
        });
    });
    speed.appendChild(button);
  }
  return speed;
}
