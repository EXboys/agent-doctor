import { t } from "./i18n";
import { focusMainTab, getVideoConfig, selectVideoProvider, setVideoModel, verifyVideoKey } from "./ipc";
import type { VideoConfigDocument } from "./types";

function vendorLabel(vendor: string): string {
  return vendor === "seedance" ? t("resources.videoSeedance") : t("resources.videoHappyWan");
}

function statusLine(doc: VideoConfigDocument): string {
  if (doc.status === "bad_key") return t("resources.videoBadKey");
  if (doc.status === "unreachable") return t("resources.videoUnreachable");
  if (doc.status === "missing") return t("resources.videoEmpty");
  if (doc.status === "ok" || doc.verified) return t("resources.videoReady");
  if (doc.selected_provider_id) return t("resources.videoNeedVerify");
  return "";
}

/** The shared video-key form. Choices are keys already saved for Qwen or Volcengine. */
export async function paintVideoKeyForm(
  root: HTMLElement,
  options: { goProvider: boolean },
  existing?: VideoConfigDocument,
): Promise<void> {
  root.replaceChildren();
  let doc: VideoConfigDocument;
  try {
    doc = existing ?? (await getVideoConfig());
  } catch {
    const fail = document.createElement("p");
    fail.className = "section-footnote";
    fail.textContent = t("resources.videoReadFailed");
    root.appendChild(fail);
    return;
  }

  if (doc.choices.length === 0) {
    const empty = document.createElement("p");
    empty.className = "section-footnote";
    empty.textContent = t("resources.videoEmpty");
    root.appendChild(empty);
    if (options.goProvider) {
      const go = document.createElement("button");
      go.type = "button";
      go.className = "btn-secondary btn-compact";
      go.textContent = t("resources.videoGoProvider");
      go.addEventListener("click", () => {
        void focusMainTab({ tab: "provider" });
      });
      root.appendChild(go);
    }
    return;
  }

  const note = document.createElement("p");
  note.className = "section-footnote";
  note.textContent = statusLine(doc);

  const list = document.createElement("ul");
  list.className = "video-key-list";
  for (const choice of doc.choices) {
    const li = document.createElement("li");
    li.className = `video-key-choice${choice.selected ? " is-selected" : ""}`;

    const main = document.createElement("div");
    main.className = "video-key-choice-main";
    const name = document.createElement("strong");
    name.textContent = choice.name.trim() || vendorLabel(choice.vendor);
    const meta = document.createElement("span");
    meta.textContent = `${vendorLabel(choice.vendor)} · ${choice.api_key_hint}`;
    main.append(name, meta);

    const actions = document.createElement("div");
    actions.className = "video-key-choice-actions";
    if (choice.selected) {
      const using = document.createElement("span");
      using.className = "video-key-using";
      using.textContent = t("resources.videoInUse");
      actions.appendChild(using);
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
    }
    li.append(main, actions);
    list.appendChild(li);
  }
  root.appendChild(list);
  root.appendChild(note);

  if (doc.vendor === "happywan" && doc.selected_provider_id) {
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
    root.appendChild(speed);
  }

  if (doc.selected_provider_id) {
    const verify = document.createElement("button");
    verify.type = "button";
    verify.className = "btn-primary btn-compact";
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
    root.appendChild(verify);
  }
}
