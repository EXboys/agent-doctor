import { activeSession, cancelAsk, flushPendingTextSync, publishActiveRuntime, renderActiveMessages, renderSessionList, resolveSendWorkspace, saveStore, selectedRuntime, setActiveSessionAutoApprove, setStatus, updateContextMeter } from "../chat";
import { perfMark } from "../chat/perf-probe";
import { cancelPromptSession, listInstalledAskAgents, listPersonalProviders, nativeAccountStatus, refreshSubscriptionModels, teamupsAccountStatus, teamupsChannelChats, teamupsChannelConnected, teamupsChannelImage, teamupsChannelInventory, teamupsChannelNote, teamupsChannelPref, teamupsChannelReply, teamupsChannelSetEnabled, teamupsChannelSetNodeEnabled, teamupsChannelSetNodeRelax, teamupsChannelSetTranscriptEnabled, teamupsChannelSince, type ChannelReplyImage } from "../ipc";
import { applyChannelSync, bindChannelSync, channelSyncSince } from "../chat/channel-sync";
import { chatState } from "../chat-state";
import { t } from "../i18n";
import { deskChatKey, setDeskTranscriptConnected, setDeskTranscriptEnabled, syncDeskTranscripts } from "../chat/desk-transcripts";
import { bindPhoneChats, publishPhoneChats } from "../chat/phone-chats";
import { defaultWorkspaceName, projectDisplayLabel, sessionWorkspaceName, sessionWorkspacePath, taskWorkspaceName } from "../chat/session-workspace";
import { applyChannelAnswer, channelSessionForJob, channelSessionWaiting, choiceVerdict, pendingChoiceCount, takePendingChoices } from "../chat/channel-ask";
import { isChatRunning, liveRuns } from "../chat/live-runs";
import { orderedProjectNames } from "../chat/project-order";
import { listen } from "@tauri-apps/api/event";
import { createChannelLedger } from "../chat/channel-ledger";
import type { ChatSession } from "../chat/types";
import { decidePhoneStop } from "../chat/channel-stop";
import { advanceChannelCursor, assistantForChannelTurn, channelConfirmAction, channelDelta, channelProgressCue, channelQueueLength, channelTurnSteps, channelTurnTrace, dropChannelJob, enqueueChannelJob, setChannelSessionIdle, settleChannelAnswer, takeNextChannelJob, unshiftChannelJob, type ChannelQueued } from "../chat/channel-lane";
import { readAutoApproveDefault } from "../chat/confirm-pref";
import { accountSupportsModelList, nativeAccountLabel } from "../chat/model-picker";
import { agentRows, applyPick, modelRows, phoneInventoryProviders, pickOf } from "../chat/phone-agents";
import { OFFICIAL_GIFT_MODEL, OFFICIAL_PROVIDER_ID, officialLineUsable, officialQuotaState } from "../official-quota";
import { modelOptionLabel, modelsForProviderUrl, providerChipForUrl } from "../provider-models";
import { createEmptySession } from "../chat/store";
import { finalizeProactiveTurn, inferTaskSpecFromScheduleJob, isScheduleChannel, prepareProactiveTurn, tryInterceptFeishuPlanReply } from "../chat/proactive/orchestrator";
import { getScheduleBindingForChat } from "../chat/proactive/schedule-bindings";
import { isAskRuntime } from "../chat/runtime";
import { channelSessionTitle, deskChatIdOf, findChannelSession, placeChannelChat } from "../chat/channel-route";
import type { SendAskResult } from "../chat/send";
import { takeBackupFailure } from "../chat/task-backup";
import { refreshProactiveSurfacesLazy } from "../chat/schedule-lazy";
import { contextLimitForModel, estimateTokens, sessionContextText } from "../chat/context";
import { collectChannelReplyImages } from "../chat/channel-images";
import { pruneSilentProactiveTurn } from "../chat/silent-turn-prune";
export function transcriptOf(session: ReturnType<typeof activeSession>): { title: string; text: string } | null {
  const lines = session.messages
    .filter((message) => (message.role === "user" || message.role === "assistant") && message.content.trim())
    .map((message) => `## ${message.role === "user" ? "User" : "Assistant"}\n\n${message.content.trim()}`);
  if (!lines.length) return null;
  const title = session.title.trim() || "聊天";
  return { title, text: `# ${title}\n\n${lines.join("\n\n")}\n` };
}

/** Hand the site this computer's per-conversation archive cursors. */
export function pushChannelSince(): void {
  perfMark("channel-since");
  void teamupsChannelSince(channelSyncSince(chatState.store?.sessions ?? [])).catch(() => {});
}
export function bindPhoneChannel(): { paintChannel: () => void } {
  let channelOn = false;
  let channelEnabled = true;
  let channelSignedIn = false;
  let transcriptEnabled = false;
  let nodeEnabled = false;
  let nodeRelax = false;
  const channelSwitch = () => document.querySelector<HTMLInputElement>("#chat-settings-channel-switch");
  const nodeSwitch = () => document.querySelector<HTMLInputElement>("#chat-settings-node-switch");
  const nodeRelaxSwitch = () =>
    document.querySelector<HTMLInputElement>("#chat-settings-node-relax-switch");
  const transcriptSwitch = () =>
    document.querySelector<HTMLInputElement>("#chat-settings-transcript-switch");
  const paintTranscript = () => {
    const input = transcriptSwitch();
    if (input) {
      input.checked = transcriptEnabled;
      input.disabled = !channelEnabled || !channelSignedIn;
      input.setAttribute("aria-checked", transcriptEnabled ? "true" : "false");
      input.setAttribute("aria-label", t("chat.settingsTranscriptSwitch"));
    }
    const el = document.querySelector<HTMLElement>("#chat-settings-transcript");
    if (!el) return;
    const live = channelSignedIn && channelEnabled && transcriptEnabled;
    el.classList.toggle("is-on", live);
    if (!channelSignedIn) el.textContent = t("chat.settingsChannelSignedOut");
    else if (!channelEnabled) el.textContent = t("chat.settingsChannelClosed");
    else el.textContent = transcriptEnabled
      ? t("chat.settingsTranscriptOn")
      : t("chat.settingsTranscriptOff");
  };
  const paintNode = () => {
    const canMount = channelEnabled && channelSignedIn;
    const input = nodeSwitch();
    if (input) {
      input.checked = nodeEnabled && canMount;
      input.disabled = !canMount;
      input.setAttribute("aria-checked", nodeEnabled && canMount ? "true" : "false");
      input.setAttribute("aria-label", t("chat.settingsNodeSwitch"));
    }
    const el = document.querySelector<HTMLElement>("#chat-settings-node");
    if (el) {
      if (!channelSignedIn) el.textContent = t("chat.settingsChannelSignedOut");
      else if (!channelEnabled) el.textContent = t("chat.settingsNodeNeedChannel");
      else el.textContent = nodeEnabled ? t("chat.settingsNodeOn") : t("chat.settingsNodeOff");
    }
    const relax = nodeRelaxSwitch();
    if (relax) {
      relax.checked = nodeRelax;
      relax.disabled = !nodeEnabled || !canMount;
      relax.setAttribute("aria-checked", nodeRelax ? "true" : "false");
      relax.setAttribute("aria-label", t("chat.settingsNodeRelaxSwitch"));
    }
    const relaxEl = document.querySelector<HTMLElement>("#chat-settings-node-relax");
    if (relaxEl) {
      relaxEl.textContent = nodeRelax ? t("chat.settingsNodeRelaxOn") : t("chat.settingsNodeRelaxOff");
    }
  };
  const paintChannel = () => {
    const el = document.querySelector<HTMLElement>("#chat-settings-channel");
    const input = channelSwitch();
    if (input) {
      input.checked = channelEnabled;
      input.setAttribute("aria-checked", channelEnabled ? "true" : "false");
      input.setAttribute("aria-label", t("chat.settingsChannelSwitch"));
    }
    if (!el) return;
    const live = channelEnabled && channelSignedIn && channelOn;
    el.classList.toggle("is-on", live);
    document.querySelector("#chat-phone-open")?.classList.toggle("is-live", live);
    if (!channelEnabled) el.textContent = t("chat.settingsChannelClosed");
    else if (!channelSignedIn) el.textContent = t("chat.settingsChannelSignedOut");
    else el.textContent = channelOn ? t("chat.settingsChannelOn") : t("chat.settingsChannelOff");
    paintTranscript();
    paintNode();
  };
  let channelClientId = "";
  const loadChannelPref = () => {
    void teamupsChannelPref()
      .then((pref) => {
        channelEnabled = pref.enabled;
        channelSignedIn = pref.signed_in;
        channelClientId = pref.client_id?.trim() ?? "";
        transcriptEnabled = pref.transcript_enabled === true;
        nodeEnabled = pref.node_enabled === true;
        nodeRelax = pref.node_relax === true;
        setDeskTranscriptEnabled(transcriptEnabled);
        paintChannel();
      })
      .catch(() => paintChannel());
  };
  channelSwitch()?.addEventListener("change", () => {
    const input = channelSwitch();
    if (!input) return;
    const on = input.checked;
    channelEnabled = on;
    paintChannel();
    void teamupsChannelSetEnabled(on).catch(() => {
      channelEnabled = !on;
      paintChannel();
    });
    if (!on) nodeEnabled = false;
    paintNode();
  });
  nodeSwitch()?.addEventListener("change", () => {
    const input = nodeSwitch();
    if (!input) return;
    const on = input.checked;
    nodeEnabled = on;
    paintNode();
    void teamupsChannelSetNodeEnabled(on)
      .then(() => loadChannelPref())
      .catch(() => {
        nodeEnabled = !on;
        paintNode();
      });
  });
  nodeRelaxSwitch()?.addEventListener("change", () => {
    const input = nodeRelaxSwitch();
    if (!input) return;
    const on = input.checked;
    nodeRelax = on;
    paintNode();
    void teamupsChannelSetNodeRelax(on).catch(() => {
      nodeRelax = !on;
      paintNode();
    });
  });
  transcriptSwitch()?.addEventListener("change", () => {
    const input = transcriptSwitch();
    if (!input) return;
    const on = input.checked;
    transcriptEnabled = on;
    setDeskTranscriptEnabled(on);
    paintTranscript();
    // 开与关都重发快照：开关状态随 chats 帧上报，手机上的提示要即时跟上。
    publishPhoneChats();
    void teamupsChannelSetTranscriptEnabled(on).catch(() => {
      transcriptEnabled = !on;
      setDeskTranscriptEnabled(transcriptEnabled);
      paintTranscript();
    });
  });
  const phoneFolder = (session: (typeof chatState.store.sessions)[number]): string => {
    const doc = chatState.workspaceDoc;
    const path = sessionWorkspacePath(session, doc);
    if (path) {
      const parts = path.split(/[/\\]/).filter(Boolean);
      return parts.slice(-2).join("/").slice(0, 80);
    }
    const name = sessionWorkspaceName(session, doc);
    return name ? projectDisplayLabel(name, doc).slice(0, 40) : "";
  };
  bindPhoneChats(() => {
    const sessions = chatState.store?.sessions ?? [];
    const doc = chatState.workspaceDoc;
    const chats: {
      chat: string;
      title: string;
      state: "running" | "waiting" | "done" | "failed";
      updatedAt: number;
      folder?: string;
      project?: string;
    }[] = [];
    for (const session of sessions) {
      const key = session.channelKey?.trim() ?? "";
      // 手机发起的会话用它的 phone: key；纯本地的会话冠以 desk: 上报，手机列表才看得到这台电脑上都聊了什么（内容是否上传由同步开关另管）。
      const chat = key.startsWith("phone:")
        ? key
        : key
          ? ""
          : deskChatKey(session.id);
      if (!chat) continue;
      const state = channelSessionWaiting(session.id)
        ? "waiting"
        : isChatRunning(session.id)
          ? "running"
          : session.interrupted
            ? "failed"
            : "done";
      const folder = phoneFolder(session);
      // 会话所属项目（workspace 名，与下面 projects 的 name 同口径）：手机据此把会话归到项目下，点名「这个项目里的这条会话」接着聊。
      const project = sessionWorkspaceName(session, doc)?.trim().slice(0, 80) || "";
      chats.push({
        chat,
        title: (session.title || "新会话").slice(0, 40),
        state,
        updatedAt: session.updatedAt || 0,
        ...(folder ? { folder } : {}),
        ...(project ? { project } : {}),
      });
    }
    const projects = doc
      ? orderedProjectNames(doc)
          .slice(0, 40)
          .map((name) => ({
            name: name.slice(0, 80),
            label: projectDisplayLabel(name, doc).slice(0, 40),
          }))
      : [];
    pushChannelSince();
    syncDeskTranscripts(sessions);
    void teamupsChannelChats(chats.slice(0, 30), projects).catch(() => {});
  });
  void listen<boolean>("teamups-channel-status", (event) => {
    channelOn = event.payload === true;
    setDeskTranscriptConnected(channelOn);
    paintChannel();
    if (channelOn) publishPhoneChats();
  });
  void listen("teamups-account-changed", () => {
    loadChannelPref();
  });
  void teamupsChannelConnected()
    .then((on) => {
      channelOn = on;
      setDeskTranscriptConnected(on);
      paintChannel();
      if (on) publishPhoneChats();
    })
    .catch(() => paintChannel());
  loadChannelPref();
  const channelLedger = createChannelLedger(
    (() => {
      try {
        return window.localStorage;
      } catch {
        return null;
      }
    })(),
  );

  let channelAppliedTimer: ReturnType<typeof setTimeout> | null = null;
  const channelAppliedIds = new Set<string>();
  function coalesceChannelApplied(session: ChatSession): void {
    channelAppliedIds.add(session.id);
    if (channelAppliedTimer) return;
    channelAppliedTimer = setTimeout(() => {
      channelAppliedTimer = null;
      const activeChanged = Boolean(chatState.store?.activeId && channelAppliedIds.has(chatState.store.activeId));
      channelAppliedIds.clear();
      saveStore();
      renderSessionList();
      publishPhoneChats();
      if (activeChanged) renderActiveMessages();
    }, 400);
  }

  function phoneChatKey(sessionId: string): string {
    return chatState.store?.sessions.find((item) => item.id === sessionId)?.channelKey?.trim() || "";
  }
  function finishChannel(
    id: string,
    text: string,
    ok: boolean,
    chat = "",
    trace?: Parameters<typeof teamupsChannelReply>[4],
    images?: ChannelReplyImage[],
  ): void {
    channelLedger.finish(id, text, ok);
    void teamupsChannelReply(id, text, ok, true, trace, chat, images).catch(() => {});
    publishPhoneChats();
  }
  const phoneStops = new Set<string>();
  /** Confirmed jobs that edit files: the project is copied before they start. */
  const backupJobs = new Set<string>();
  async function stopAsked(id: string): Promise<void> {
    const jobId = id.trim();
    // The phone repeats stop while the screen stays quiet. One request is enough.
    if (!jobId) return;
    let sessionId = channelSessionForJob(jobId);
    if (!sessionId) {
      const running = [...liveRuns()].map((run) => run.chatSessionId);
      if (running.length === 1) sessionId = running[0];
    }
    const activeId = chatState.store?.activeId ?? "";
    const decision = decidePhoneStop({
      asked: phoneStops.has(jobId),
      seen: channelLedger.seen(jobId),
      running: sessionId ? isChatRunning(sessionId) : false,
      active: sessionId !== null && sessionId === activeId,
    });
    if (decision.action === "ignore") return;
    phoneStops.add(jobId);
    dropChannelJob(jobId);
    if (decision.action === "cancel") {
      if (!sessionId) return;
      teamupsChannelNote(jobId, `stop in ${sessionId}`);
      try {
        if (activeId === sessionId) await cancelAsk();
        else await cancelPromptSession(sessionId);
      } catch {
        finishChannel(jobId, t("chat.cancelFailed"), false, phoneChatKey(sessionId));
      }
      return;
    }
    // Nothing runs for this sentence here. The site may still hold the job open because its finishing reply was lost — answer from the ledger if it has one.
    // Claiming a stop would bury the real result of a turn that turns out to be alive after all.
    const chat = sessionId ? phoneChatKey(sessionId) : "";
    if (decision.action === "replay") {
      teamupsChannelNote(jobId, "stop asked, answer from ledger");
      void teamupsChannelReply(
        jobId,
        decision.reply || t("chat.channelDone"),
        decision.ok,
        true,
        undefined,
        chat,
      ).catch(() => {});
      return;
    }
    teamupsChannelNote(jobId, "stop asked, nothing running here");
    void teamupsChannelReply(
      jobId,
      t("chat.channelStopMissed"),
      false,
      false,
      undefined,
      chat,
    ).catch(() => {});
  }
  void listen<{ id?: string }>("teamups-channel-stop", (event) => {
    const id = event.payload?.id?.trim() ?? "";
    if (id) void stopAsked(id);
  });
  // The phone changed how one chat confirms tool calls. A chat that already exists follows at once; a chat created by a later job picks it up from the job frame (runChannelJob).
  // `on` missing means "follow the computer's setting": the per-chat override goes back to the personal default.
  void listen<{ chat?: string; on?: boolean | null }>("teamups-channel-auto-allow", (event) => {
    const chat = event.payload?.chat?.trim() ?? "";
    const on = event.payload?.on;
    const store = chatState.store;
    if (!chat || !store) return;
    // `desk:<id>` names one of this computer's own chats; it has no channelKey.
    const session = findChannelSession(store.sessions, chat);
    if (!session) return;
    const next = on === true || on === false ? on : readAutoApproveDefault();
    if (session.autoApprove === next) return;
    session.autoApprove = next;
    saveStore();
    renderSessionList();
    if (activeSession()?.id === session.id) setActiveSessionAutoApprove(next);
  });
  // The phone opened its agent / model sheet: name what this computer can run.
  let inventoryBusy = false;
  async function publishPhoneInventory(): Promise<void> {
    if (inventoryBusy) return;
    inventoryBusy = true;
    const publish = async (): Promise<void> => {
      const [installed, doc, initialAccounts, officialAccount] = await Promise.all([
        listInstalledAskAgents().catch(() => []),
        listPersonalProviders().catch(() => null),
        nativeAccountStatus(false).catch(() => null),
        teamupsAccountStatus().catch(() => null),
      ]);
      let nativeRows = initialAccounts?.rows ?? [];
      const missingAccountModels = nativeRows.filter(
        (row) =>
          row.logged_in &&
          accountSupportsModelList(row.runtime_id) &&
          (row.models ?? []).length === 0,
      );
      if (missingAccountModels.length > 0) {
        await Promise.all(
          missingAccountModels.map((row) =>
            refreshSubscriptionModels(row.runtime_id).catch(() => []),
          ),
        );
        const refreshed = await nativeAccountStatus(false).catch(() => null);
        if (refreshed) nativeRows = refreshed.rows;
      }

      const agents = agentRows(installed);
      const installedIds = new Set(agents.map((item) => item.id));
      const quota = officialQuotaState(officialAccount);
      const officialRow = (doc?.providers ?? []).find((p) => p.id === OFFICIAL_PROVIDER_ID);
      const hasOfficialRow = Boolean(officialRow);
      const providers = phoneInventoryProviders({
        installedIds,
        personalProviders: doc?.providers ?? [],
        nativeRows,
        official: {
          signedIn: officialAccount ? quota.signedIn : hasOfficialRow,
          giftLeft: quota.free?.left ?? 0,
          paidOrTrialReady: officialAccount?.official
            ? officialLineUsable(officialAccount)
            : officialAccount
              ? quota.signedIn && hasOfficialRow
              : hasOfficialRow,
          model: officialRow?.model,
          officialLabel: t("chat.modelOfficialGroup"),
        },
        officialProviderId: OFFICIAL_PROVIDER_ID,
        officialGiftModel: OFFICIAL_GIFT_MODEL,
        modelsForUrl: (url, currentModel) => modelsForProviderUrl(url, currentModel),
        chipForUrl: (url, fallbackName) => providerChipForUrl(url, fallbackName),
        accountLabel: (runtimeId) => nativeAccountLabel(runtimeId),
      });
      const current = pickOf(activeSession());
      await teamupsChannelInventory({
        agents,
        models: modelRows(
          providers,
          (id) => (id === OFFICIAL_GIFT_MODEL ? t("chat.officialGiftOption") : modelOptionLabel(id)),
          "",
          60,
        ),
        current,
      });
    };
    try {
      // 一次检测挂起不能永远锁死清单发布：超时放行，迟到的清单照常送达。
      await Promise.race([
        publish(),
        new Promise((_, reject) =>
          window.setTimeout(() => reject(new Error("inventory publish timeout")), 20000),
        ),
      ]);
    } catch (error) {
      console.warn("channel: agent list not sent", error);
    } finally {
      inventoryBusy = false;
    }
  }
  void listen("teamups-channel-choices", () => {
    void publishPhoneInventory();
  });
  void listen("personal-provider-changed", () => {
    if (channelOn) void publishPhoneInventory();
  });
  void listen("teamups-account-changed", () => {
    if (channelOn) void publishPhoneInventory();
  });
  setChannelSessionIdle((sessionId) => {
    const next = takeNextChannelJob(sessionId);
    if (!next) return;
    void runChannelTurn(next);
  });
  bindChannelSync({
    store: () => chatState.store,
    createSession: () => createEmptySession(selectedRuntime()),
    ownClientId: () => channelClientId,
    // A live phone run fires replays continuously; without coalescing, each one paid a full save + session-list render + chat re-render per event
    // and buried the main thread (the freeze on the 16G M1). One pass per 400ms keeps the UI current at a fraction of the cost.
    applied: coalesceChannelApplied,
  });
  void listen<unknown>("teamups-channel-sync", (event) => {
    applyChannelSync(event.payload);
  });
  void listen<{
    id?: string;
    text?: string;
    chat?: string;
    project?: string;
    runtime?: string;
    model?: string;
    provider?: string;
    autoAllow?: boolean | null;
    files?: { name?: string; path?: string; kind?: string }[];
  }>("teamups-channel-job", (event) => {
    const id = event.payload?.id?.trim() ?? "";
    const files = (event.payload?.files ?? []).flatMap((file) => {
      const path = file.path?.trim() ?? "";
      const name = file.name?.trim() || path.split(/[/\\]/).pop() || "";
      if (!path || !name) return [];
      return [{ name, path, kind: file.kind === "image" ? ("image" as const) : ("file" as const) }];
    });
    const text = event.payload?.text?.trim() || (files.length ? "看看这个。" : "");
    const chat = event.payload?.chat?.trim() ?? "";
    const project = event.payload?.project?.trim() ?? "";
    const runtime = event.payload?.runtime?.trim() ?? "";
    const model = event.payload?.model?.trim() ?? "";
    const provider = event.payload?.provider?.trim() ?? "";
    const autoAllow = event.payload?.autoAllow;
    void runChannelJob(
      id,
      text,
      chat,
      files,
      project,
      runtime,
      model,
      provider,
      autoAllow === true || autoAllow === false ? autoAllow : undefined,
    );
  });
  function pinChannelWorkspace(sessionId: string, project: string): void {
    const name = project.trim();
    const doc = chatState.workspaceDoc;
    if (!name || !doc?.workspaces[name]) return;
    const session = chatState.store?.sessions.find((item) => item.id === sessionId);
    if (!session || session.workspaceName === name || isChatRunning(sessionId)) return;
    session.workspaceName = name;
    session.runtimeThreadId = null;
    session.updatedAt = Date.now();
    saveStore();
    renderSessionList();
    publishPhoneChats();
  }
  function sessionForChannel(chat: string, text: string, project = "", runtime = ""): string {
    const store = chatState.store;
    const doc = chatState.workspaceDoc;
    const binding = isScheduleChannel(chat) ? getScheduleBindingForChat(chat) : null;
    const effectiveProject = project.trim() || binding?.projectName || "";
    const effectiveRuntime = runtime.trim() || binding?.runtime || "";
    const pinned =
      effectiveProject && doc?.workspaces[effectiveProject]
        ? effectiveProject
        : isScheduleChannel(chat)
          ? taskWorkspaceName(doc)
          : defaultWorkspaceName(doc);
    const named = isAskRuntime(effectiveRuntime) ? effectiveRuntime : "";
    const placed = placeChannelChat(store.sessions, chat, () => {
      const session = createEmptySession(named || selectedRuntime(), pinned);
      session.title = channelSessionTitle(text);
      return session;
    });
    if (!placed.created && !isChatRunning(placed.session.id)) {
      let changed = false;
      if (named && placed.session.runtime !== named) {
        placed.session.runtime = named;
        placed.session.runtimeThreadId = null;
        changed = true;
      }
      // A chat the phone named by id keeps the project it already has.
      if (
        !placed.byId &&
        effectiveProject &&
        doc?.workspaces[effectiveProject] &&
        placed.session.workspaceName !== effectiveProject
      ) {
        placed.session.workspaceName = effectiveProject;
        placed.session.runtimeThreadId = null;
        changed = true;
      }
      if (changed) {
        placed.session.updatedAt = Date.now();
        saveStore();
      }
    }
    if (placed.created) {
      store.sessions = placed.sessions;
      saveStore();
      renderSessionList();
    }
    return placed.session.id;
  }
  function tellChannelQueued(job: ChannelQueued): void {
    if (job.noticed) return;
    job.noticed = true;
    teamupsChannelNote(job.id, `queued in ${job.sessionId}`);
    if (chatState.store.activeId === job.sessionId) {
      setStatus(t("chat.channelQueued"), "muted");
    }
    void teamupsChannelReply(job.id, t("chat.channelQueued"), true, false, undefined, job.chat).catch(() => {});
  }
  async function runChannelTurn(job: ChannelQueued): Promise<void> {
    const binding = isScheduleChannel(job.chat) ? getScheduleBindingForChat(job.chat) : null;
    const pinnedProject = job.project || binding?.projectName || "";
    if (pinnedProject) pinChannelWorkspace(job.sessionId, pinnedProject);
    if (phoneStops.has(job.id)) {
      finishChannel(job.id, t("chat.channelStopped"), true, job.chat);
      return;
    }
    const targetSession = chatState.store.sessions.find((item) => item.id === job.sessionId);
    const priorUpdatedAt = targetSession?.updatedAt;
    const targetWorkspace = targetSession ? resolveSendWorkspace(targetSession) : null;
    const projectPath = targetWorkspace?.cwd?.trim() || null;
    const projectName = targetSession?.workspaceName?.trim() || job.project?.trim() || null;
    const proactiveSpec = isScheduleChannel(job.chat)
      ? inferTaskSpecFromScheduleJob({ chat: job.chat, prompt: job.text, projectName, runtime: targetSession?.runtime ?? (job.runtime || null) })
      : null;

    let turnPrompt = job.text;
    let proactiveRecentHeadlines: string[] = [];
    if (proactiveSpec) {
      const prepared = await prepareProactiveTurn({ spec: proactiveSpec, projectPath });
      if (prepared.skip) {
        teamupsChannelNote(job.id, `proactive gate skipped (${prepared.reason})`);
        finishChannel(job.id, "", true, job.chat);
        return;
      }
      turnPrompt = prepared.prompt;
      proactiveRecentHeadlines = prepared.recentHeadlines;
    }

    teamupsChannelNote(job.id, `start in ${job.sessionId}`);
    void teamupsChannelReply(job.id, t("chat.channelStarted"), true, false, undefined, job.chat).catch(() => {});
    const started = Date.now();
    const replyText = () => {
      const session = chatState.store.sessions.find((item) => item.id === job.sessionId);
      return assistantForChannelTurn(session?.messages ?? [], started, turnPrompt);
    };
    let cursor = {
      text: "",
      thinking: "",
      tools: [] as ReturnType<typeof channelTurnTrace>["tools"],
      files: [] as ReturnType<typeof channelTurnTrace>["files"],
      steps: [] as ReturnType<typeof channelTurnSteps>,
    };
    let spoken = "";
    const pump = window.setInterval(() => {
      const session = chatState.store.sessions.find((item) => item.id === job.sessionId);
      const messages = session?.messages ?? [];
      const text = assistantForChannelTurn(messages, started, turnPrompt);
      const trace = channelTurnTrace(messages, started, turnPrompt);
      const steps = channelTurnSteps(messages, started, turnPrompt);
      const delta = channelDelta(cursor, {
        text,
        thinking: trace.thinking,
        tools: trace.tools,
        files: trace.files,
        steps,
      });
      if (!delta) return;
      cursor = advanceChannelCursor(cursor, delta);
      const cue = channelProgressCue(delta);
      const line = !cue
        ? ""
        : cue.kind === "tool"
          ? t("chat.channelWorking", { name: cue.name })
          : cue.kind === "reply"
            ? t("chat.channelWriting")
            : t("chat.channelThinking");
      const say = line && line !== spoken ? line : "";
      if (say) spoken = line;
      void teamupsChannelReply(job.id, say, true, false, delta, job.chat).catch(() => {});
    }, 400);
    let result: SendAskResult = "empty";
    channelLedger.start(job.id);
    try {
      result = await chatState.send.sendAsk({
        lane: "channel",
        draft: {
          id: crypto.randomUUID(),
          sessionId: job.sessionId,
          text: turnPrompt,
          attachments: (job.files ?? []).map((file) => ({
            id: crypto.randomUUID(),
            path: file.path,
            name: file.name,
            kind: file.kind,
          })),
          mentions: [],
          channelJobId: job.id,
          channelChat: job.chat,
          intentText: job.text,
          ...(proactiveSpec ? { proactivePermission: proactiveSpec.permission } : {}),
          ...(backupJobs.has(job.id) ? { backupFirst: true } : {}),
        },
      });
    } catch (error) {
      window.clearInterval(pump);
      teamupsChannelNote(job.id, `failed ${String(error)}`);
      finishChannel(job.id, t("chat.channelFailed"), false, job.chat);
      return;
    }
    window.clearInterval(pump);
    if (result === "blocked") {
      finishChannel(job.id, t("chat.handsBlockedChannel"), false, job.chat);
      return;
    }
    if (result === "no_backup") {
      backupJobs.delete(job.id);
      finishChannel(job.id, takeBackupFailure(job.sessionId).message, false, job.chat);
      return;
    }
    if (result === "queued") {
      channelLedger.unstart(job.id);
      tellChannelQueued(job);
      unshiftChannelJob(job);
      return;
    }
    if (result !== "started") {
      teamupsChannelNote(job.id, `not started ${result}`);
      finishChannel(job.id, t("chat.channelFailed"), false, job.chat);
      return;
    }
    backupJobs.delete(job.id);
    const answer = await settleChannelAnswer(replyText, { flush: flushPendingTextSync });
    const session = chatState.store.sessions.find((item) => item.id === job.sessionId);
    const halted =
      phoneStops.has(job.id) &&
      Boolean(session?.interrupted && session.interrupted.at >= started);
    const stopped = halted || Boolean(session?.interrupted && session.interrupted.at >= started);
    teamupsChannelNote(job.id, stopped ? "stopped" : `done chars=${answer.length}`);
    let final = halted
      ? answer
        ? `${t("chat.channelStopped")}\n\n${answer}`
        : t("chat.channelStopped")
      : answer || (stopped ? t("chat.channelFailed") : t("chat.channelDone"));
    if (proactiveSpec && !stopped && answer) {
      const finalized = await finalizeProactiveTurn({
        spec: proactiveSpec,
        jobId: job.id,
        channelKey: job.chat,
        computerName: "",
        projectPath,
        rawReply: answer,
        recentHeadlines: proactiveRecentHeadlines,
      });
      if (finalized.decision.action === "suppress") {
        teamupsChannelNote(job.id, `proactive delivery suppressed (${finalized.decision.reason})`);
        if (pruneSilentProactiveTurn(session, { startedAt: started, prompt: turnPrompt, priorUpdatedAt, reason: finalized.decision.reason })) {
          saveStore();
          if (chatState.store.activeId === job.sessionId) renderActiveMessages();
          renderSessionList();
        }
        finishChannel(job.id, "", true, job.chat);
        refreshProactiveSurfacesLazy();
        return;
      }
      if (finalized.decision.action === "queue_quiet") {
        teamupsChannelNote(job.id, "proactive delivery queued for morning");
        finishChannel(job.id, "", true, job.chat);
        refreshProactiveSurfacesLazy();
        return;
      }
      if (finalized.channelText) final = finalized.channelText;
      refreshProactiveSurfacesLazy();
    }
    const trace = channelTurnTrace(session?.messages ?? [], started, turnPrompt);
    const shown = trace.files.filter((file) => file.addedLines.length + file.deletedLines.length > 0);
    teamupsChannelNote(
      job.id,
      shown.length
        ? `files ${shown.map((file) => `${file.name} +${file.addedLines.length}/-${file.deletedLines.length}`).join(", ")}`
        : "files 0",
    );
    // 上下文占用随终稿走：手机端用量条的数据源，与桌面端用量表的同一套估算。
    const usage = session
      ? {
          used: estimateTokens(sessionContextText(session)),
          limit: contextLimitForModel(session.model),
        }
      : undefined;
    const steps = channelTurnSteps(session?.messages ?? [], started, turnPrompt);
    const sessionCwd = session ? resolveSendWorkspace(session).cwd : "";
    const images = halted
      ? []
      : await collectChannelReplyImages({
          text: final,
          steps,
          files: trace.files,
          cwd: sessionCwd,
          readImage: teamupsChannelImage,
        });
    if (images.length > 0) {
      teamupsChannelNote(job.id, `images ${images.map((img) => img.name).join(", ")}`);
    }
    finishChannel(
      job.id,
      final,
      halted ? true : Boolean(answer) || !stopped,
      job.chat,
      {
        thinking: trace.thinking,
        tools: trace.tools,
        files: trace.files,
        steps,
        ...(usage ? { usage } : {}),
      },
      images,
    );
  }
  async function runChannelJob(
    id: string,
    text: string,
    chat: string,
    files: { name: string; path: string; kind: "image" | "file" }[] = [],
    project = "",
    runtime = "",
    model = "",
    provider = "",
    autoAllow?: boolean,
  ): Promise<void> {
    teamupsChannelNote(id, "reached chat window");
    if (!id || (!text && files.length === 0) || !chatState.send || !chatState.store) {
      teamupsChannelNote(id, "chat window not ready");
      void teamupsChannelReply(id, t("chat.channelNotReady"), false, true, undefined, chat).catch(() => {});
      return;
    }
    const seen = channelLedger.seen(id);
    if (seen.kind === "here") {
      teamupsChannelNote(id, "sent again, already here");
      return;
    }
    if (seen.kind === "done") {
      teamupsChannelNote(id, "sent again, reply again");
      void teamupsChannelReply(id, seen.reply || t("chat.channelDone"), seen.ok, true, undefined, chat).catch(() => {});
      return;
    }
    if (seen.kind === "cut") {
      teamupsChannelNote(id, "sent again, was cut off");
      finishChannel(id, t("chat.channelCut"), false, chat);
      return;
    }
    if (runtime && !isAskRuntime(runtime)) {
      finishChannel(id, t("chat.channelCliOnly"), false, chat);
      return;
    }
    channelLedger.take(id);
    if (phoneStops.has(id)) {
      finishChannel(id, t("chat.channelStopped"), true, chat);
      return;
    }
    try {
      // A chat the phone named by id (desk:<id>) keeps its own project. A project the phone picked belongs to its own conversations, not this one.
      const jobProject = deskChatIdOf(chat) ? "" : project;
      const sessionId = sessionForChannel(chat, text, jobProject, runtime);
      pinChannelWorkspace(sessionId, jobProject);
      // The phone may also have named a model. Apply it before the turn so the answer comes from what the owner picked, not the last desktop choice.
      if (model) {
        const pickedSession = chatState.store?.sessions.find((item) => item.id === sessionId);
        if (
          pickedSession &&
          applyPick(pickedSession, { agent: pickedSession.runtime, model, provider }, {
            running: isChatRunning(sessionId),
          })
        ) {
          saveStore();
          renderSessionList();
          publishActiveRuntime();
          updateContextMeter();
        }
      }
      // The phone may also have said how this chat confirms. Applied before the turn, so the first ask already follows the phone's choice.
      if (autoAllow !== undefined) {
        const allowedSession = chatState.store?.sessions.find((item) => item.id === sessionId);
        if (allowedSession && allowedSession.autoApprove !== autoAllow) {
          allowedSession.autoApprove = autoAllow;
          saveStore();
          renderSessionList();
          if (activeSession()?.id === sessionId) setActiveSessionAutoApprove(autoAllow);
        }
      }
      const job: ChannelQueued = {
        id,
        sessionId,
        text,
        noticed: false,
        chat,
        files,
        ...(jobProject ? { project: jobProject } : {}),
        ...(runtime ? { runtime } : {}),
      };
      const busy = isChatRunning(sessionId) || channelQueueLength(sessionId) > 0;
      const action = channelConfirmAction({
        confirmToken: choiceVerdict(text) !== null,
        pendingChoices: pendingChoiceCount(sessionId),
        busy,
      });
      if (action === "confirm") {
        const taken = await takePendingChoices(sessionId, text);
        if (taken === 0) {
          finishChannel(id, t("chat.channelAlreadyConfirmed"), true, chat);
          return;
        }
        const allow = choiceVerdict(text) === true;
        const reply =
          taken > 1
            ? t(allow ? "chat.channelAllowedAll" : "chat.channelDeniedAll")
            : t(allow ? "chat.channelAllowed" : "chat.channelDenied");
        finishChannel(id, reply, true, chat);
        return;
      }
      if (action === "repeat") {
        finishChannel(id, t("chat.channelAlreadyConfirmed"), true, chat);
        return;
      }
      if (!busy && text.trim()) {
        const planSession = chatState.store?.sessions.find((item) => item.id === sessionId);
        const planProjectPath = planSession ? resolveSendWorkspace(planSession).cwd?.trim() || null : null;
        const intercepted = await tryInterceptFeishuPlanReply({
          channelKey: chat,
          text,
          projectPath: planProjectPath,
        });
        if (intercepted) {
          if (intercepted.approvedTasks.length === 0) {
            finishChannel(id, intercepted.ackText, true, chat);
            return;
          }
          // Promote approved proposals into one clear execution turn for this job.
          const combined = intercepted.approvedTasks
            .map((task, idx) => `${idx + 1}. ${task.title}：${task.prompt}`)
            .join("\n");
          if (intercepted.approvedTasks.some((task) => task.permission === "write_with_backup")) {
            backupJobs.add(id);
          }
          job.text = `用户已确认执行今日计划里的以下任务，请按顺序完成并给出简要结果：\n${combined}`;
          void teamupsChannelReply(id, intercepted.ackText, true, false, undefined, chat).catch(() => {});
        }
      }
      if (action === "queue") {
        tellChannelQueued(job);
        enqueueChannelJob(job);
        return;
      }
      await runChannelTurn(job);
    } catch (error) {
      teamupsChannelNote(id, `failed ${String(error)}`);
      finishChannel(id, t("chat.channelFailed"), false, chat);
    }
  }
  void listen<{ requestId?: string; text?: string }>("teamups-channel-answer", (event) => {
    const requestId = event.payload?.requestId?.trim() ?? "";
    const text = event.payload?.text?.trim() ?? "";
    if (!requestId || !text) return;
    void applyChannelAnswer(requestId, text).catch(() => {});
  });
  return { paintChannel };
}
