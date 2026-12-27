/**
 * Run from desktop/: node_modules/.bin/tsx tests/chat-failure.test.ts
 */

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => {
      storage.set(key, value);
    },
    removeItem: (key: string) => {
      storage.delete(key);
    },
  },
});
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

async function main() {
  const {
    explainChatFailure,
    personFacingAssistantText,
    missingProviderFieldsMessage,
    desktopNeedsAnotherLogin,
    cliReadyToUse,
    phraseDesktopLoginFailure,
    formatChatFailureLine,
  } = await import("../src/friendly-error");

  const glm404 =
    "unexpected status 404 Not Found: Unknown error, url: https://open.bigmodel.cn/api/paas/v4/responses";
  const glm = explainChatFailure(glm404);
  assert(glm?.kind === "glm_codex_url", "glm 404 should map to glm_codex_url");
  assert(glm!.actions.includes("repair"), "glm should offer repair");

  const anthropic =
    "Unable to connect to Anthropic services Failed to connect to api.anthropic.com: Status 403";
  const license =
    "You do not have a valid license of this product. Please contact your administrator to request a license. If you are not an enterprise user and believe you are receiving this message as an error, please try using the latest version and logging in again. (#3501)";
  const agyRegion = explainChatFailure(license);
  assert(agyRegion?.kind === "agy_region", "antigravity region refusal is its own failure");
  const shown = personFacingAssistantText(license);
  assert(shown.includes("地区"), `region refusal follows the Chinese interface, got ${shown}`);
  assert(!shown.includes("valid license"), "the English license sentence is not the line on screen");
  assert(
    personFacingAssistantText("你好，这是一段正常回答。").includes("正常回答"),
    "a normal reply stays as written",
  );

  const geo = explainChatFailure(anthropic);
  assert(geo?.kind === "geo_blocked", "anthropic 403 should map to geo_blocked");

  const denied =
    "Error: error loading default config after config error: Operation not permitted (os error 1)";
  const mac = explainChatFailure(denied);
  assert(mac?.kind === "macos_denied", "codex eperm should map to macos_denied");
  assert(mac!.actions.includes("privacy"), "macos denied offers system settings");

  const claudeMcp =
    "Error: Invalid MCP configuration:\nFailed to read file: Error: EPERM: operation not permitted, open '/Users/me/Desktop/.mcp.json'";
  const mcpFail = explainChatFailure(claudeMcp);
  assert(mcpFail?.kind !== "macos_denied", "claude mcp eperm is not a files-and-folders switch");

  const noise = explainChatFailure("session_id: abc");
  assert(noise === null, "benign stderr should not classify");

  const planRaw =
    'LLM HTTP 429 Too Many Requests url: https://open.bigmodel.cn/api/paas/v4/chat/completions {"error":{"code":"1113","message":"余额不足或无可用资源包,请充值。"}}';
  const plan = explainChatFailure(planRaw);
  assert(plan?.kind === "glm_coding_plan", "coding-plan key on payg url should not look like a real empty balance");
  assert(plan!.next.includes("编程套餐"), "coding-plan failure tells the user which key source to pick");

  const qwenPlan = explainChatFailure(
    "HTTP 401 invalid api-key url: https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions",
  );
  assert(qwenPlan?.kind === "glm_coding_plan", "qwen coding key on payg should offer the plan switch");

  const balanceRaw =
    'LLM HTTP 429 Too Many Requests: {"error":{"code":"1113","message":"余额不足或无可用资源包,请充值。"}}';
  const balance = explainChatFailure(balanceRaw);
  assert(balance?.kind === "account_balance", "zhipu 1113 should be a balance block");
  assert(balance!.actions.length === 1 && balance!.actions[0] === "provider", "balance offers provider only");
  assert(!balance!.message.includes("429"), "balance copy hides the raw status");
  assert(balance!.message.includes("不是本软件"), "balance copy says the app is fine");

  const retired = explainChatFailure("The model `gpt-x` does not exist");
  assert(retired?.kind === "provider_model", "a retired or missing model name stays a model problem");
  assert(retired!.message.includes("没有这个模型"), "a bad model name says so in one sentence");
  assert(retired!.next.includes("换一个模型"), "a bad model name tells the user to pick another");

  const deprecated = explainChatFailure("HTTP 429 model is deprecated");
  assert(deprecated?.kind === "provider_model", "a deprecated model is not a rate limit");

  const limited = explainChatFailure("LLM HTTP 429 Too Many Requests");
  assert(limited?.kind === "rate_limit", "bare 429 should be rate limit");
  assert(limited!.actions.includes("askAgain"), "rate limit offers ask again");
  assert(limited!.next.includes("等一会儿"), "rate limit tells the user to wait");
  assert(!limited!.message.includes("429") && !limited!.message.includes("再发一次"), "rate limit does not say to send again now");

  const codexLimit = explainChatFailure(
    [
      "Reconnecting... 5/5",
      "2026-10-19T20:18:35.499978Z ERROR codex_api::endpoint::responses_websocket: failed to connect to websocket: IO error: Connection reset by peer (os error 54), url: wss://chatgpt.com/backend-api/codex/responses",
      "exceeded retry limit, last status: 429 Too Many Requests, request id: 95339256-bbd9-424f-a213-108f167d3c2c",
    ].join("\n"),
  );
  assert(codexLimit?.kind === "rate_limit", "a websocket reset that ends in 429 is a rate limit");
  assert(!codexLimit!.message.includes("websocket") && !codexLimit!.message.includes("Codex"), "the 429 sentence hides the log");
  assert(missingProviderFieldsMessage(["url"]) === "还缺地址。", "only a missing address is named");
  assert(
    !missingProviderFieldsMessage(["url"]).includes("密钥"),
    "address-only hint does not mention the key",
  );

  const unreachable = explainChatFailure("connect ECONNREFUSED 127.0.0.1:18789");
  assert(
    unreachable?.kind === "provider_url" || unreachable?.kind === "network",
    "connection refused is an address problem",
  );
  assert(!unreachable!.actions.includes("repair"), "unreachable address does not offer a settings apply");
  assert(unreachable!.actions.includes("provider"), "unreachable address offers the provider button");
  assert(!unreachable!.next.includes("验证"), "chat address copy points at the card action");

  const fetchField = explainChatFailure(
    "[provider-transport-fetch] [model-fetch] start provider=personal timeoutMs=undefined",
  );
  assert(fetchField === null, "a fetch field named timeoutMs is not an address failure");
  const timedOut = explainChatFailure("request timed out");
  assert(timedOut?.kind === "network" || timedOut?.kind === "provider_url", "a real timeout is still a failure");

  const expired = explainChatFailure(
    'HTTP 401: {"error":{"code":"token_expired","message":"Provided authentication token is expired. Please try signing in again."}}',
  );
  assert(expired?.kind === "session_expired", "an expired sign-in is not a pasted key");
  assert(expired!.actions.length === 1 && expired!.actions[0] === "relogin", "expired sign-in offers signing in again");
  assert(!expired!.message.includes("密钥") && !expired!.message.includes("401"), "expired sign-in stays one plain sentence");

  const refresh = explainChatFailure(
    "2026-10-16T13:21:46.927396Z ERROR auth::manager: Failed to refresh token: Your access token could not be refreshed.",
  );
  assert(refresh?.kind === "session_expired", "a failed token refresh is the same expired sign-in");

  const cliUnauthed = explainChatFailure("Authentication required");
  assert(
    cliUnauthed?.kind === "session_expired",
    "ACP CLI Authentication required should ask to sign in, not say bad API key",
  );
  assert(
    cliUnauthed!.actions.includes("native") && !cliUnauthed!.message.includes("密钥"),
    "ACP CLI unauthed offers Open Native and never mentions a pasted key",
  );
  assert(
    !desktopNeedsAnotherLogin({ logged_in: true, desktop_logged_in: true, desktop_needs_sync: false }),
    "a ready command line does not ask for another sign-in",
  );
  assert(
    desktopNeedsAnotherLogin({ logged_in: false, desktop_logged_in: true, desktop_needs_sync: true }),
    "desktop signed in and the command line not ready needs another sign-in",
  );
  assert(cliReadyToUse({ logged_in: true }), "a signed-in command line is ready");
  assert(!cliReadyToUse({ logged_in: true, desktop_needs_sync: true }), "a pending desktop sync is not ready");
  const desktopOnly = { logged_in: false, desktop_logged_in: true, desktop_needs_sync: true };
  const desktopSentence = phraseDesktopLoginFailure(cliUnauthed!, desktopOnly);
  assert(desktopSentence.message === "桌面登了，还要在这里再登一次。", "desktop sign-in uses the one sentence");
  assert(desktopSentence.next === "", "the desktop sentence has no second instruction");
  assert(
    formatChatFailureLine(desktopSentence) === "桌面登了，还要在这里再登一次。",
    "the failure line is that sentence alone",
  );
  assert(
    cliUnauthed!.message !== desktopSentence.message,
    "someone who never signed in on the desktop still gets the generic sign-in sentence",
  );
  const readyAccount = { logged_in: true, desktop_logged_in: true, desktop_needs_sync: false };
  assert(
    phraseDesktopLoginFailure(cliUnauthed!, readyAccount).message === cliUnauthed!.message,
    "a ready account keeps the generic sign-in sentence",
  );
  const cursorOwnAccount = explainChatFailure("Cursor 要用它自己的账号");
  assert(
    phraseDesktopLoginFailure(cursorOwnAccount!, desktopOnly).message === cursorOwnAccount!.message,
    "other native sign-in copy stays",
  );

  const accountModel = explainChatFailure(
    [
      "2026-10-18T03:40:45.466165Z ERROR codex_api::endpoint::responses_websocket: failed to connect to websocket: IO error: Connection reset by peer (os error 54), url: wss://chatgpt.com/backend-api/codex/responses",
      "Reconnecting... 5/5",
      '{"detail":"The \'glm-5.3\' model is not supported when using Codex with a ChatGPT account."}',
    ].join("\n"),
  );
  assert(accountModel?.kind === "account_model", "an account that rejects the model is not a dead connection");
  assert(accountModel!.actions.length === 1 && accountModel!.actions[0] === "askAgain", "account model offers asking again");
  assert(
    !accountModel!.message.includes("glm") && !accountModel!.message.includes("websocket") && !accountModel!.next.includes("密钥"),
    "account model copy hides the log and does not send the user to a key",
  );
  const resets = explainChatFailure(
    "2026-10-18T03:40:45.466165Z ERROR codex_api::endpoint::responses_websocket: failed to connect to websocket: Connection reset by peer",
  );
  assert(resets?.kind === "network", "a connection reset without a model refusal stays a network failure");
  assert(resets!.message.includes("连不上"), "network copy names reachability");
  assert(resets!.actions.includes("askAgain") && !resets!.actions.includes("provider"), "network offers ask again, not check-address");
  assert(!resets!.next.includes("核对地址") && !resets!.next.includes("验证"), "network does not send the user to verify an address");

  const chatgptTimeout = explainChatFailure(
    [
      "2026-11-24T11:27:47.583335Z ERROR codex_models_manager::manager: failed to refresh available models: request timed out",
      'ERROR rmcp::transport::worker: worker quit with fatal: Transport channel closed, when Client(HttpRequest(HttpRequest("http/request failed: error sending request for url (https://chatgpt.com/backend-api/ps/mcp)")))',
      "Reconnecting... 5/5",
      "workspace routing discovery failed",
    ].join("\n"),
  );
  assert(chatgptTimeout?.kind === "network", "chatgpt subscription transport failure is network, not a typed address");
  assert(
    !chatgptTimeout!.message.includes("地址") && !chatgptTimeout!.actions.includes("provider"),
    "chatgpt transport failure never says check the address",
  );

  const dshNoKey = explainChatFailure(
    'Internal error: turn failed: llm-deepseek: no API key for provider route "deepseek-official"; store DEEPSEEK_API_KEY through the credentials service',
  );
  assert(dshNoKey?.kind === "provider_key", "dsh without its key is a provider setup failure");
  assert(dshNoKey!.actions.length === 1 && dshNoKey!.actions[0] === "provider", "dsh no-key offers the provider page");
  assert(dshNoKey!.message.includes("购买额度"), "dsh no-key says the official purchased quota can cover it");
  assert(!dshNoKey!.message.includes("deepseek-official"), "dsh no-key copy hides the raw route id");

  const parked = explainChatFailure(
    "Gateway inaccessible: profile parked (only one profile exists (nothing to multiplex))",
  );
  assert(parked?.kind === "provider_key", "a parked profile is a provider-shaped failure");
  assert(parked!.actions.length === 1 && parked!.actions[0] === "askAgain", "parked profile offers asking again");
  assert(parked!.message.includes("网关"), "parked copy names the gateway");
  assert(
    !parked!.message.includes("multiplex") && !parked!.message.includes("profile parked"),
    "parked copy hides the raw hermes wording",
  );

  const noVision = explainChatFailure(
    'Error: cannot read "/tmp/agent-doctor-screen-1793345468251.png" as an image: model "deepseek-v4-flash" does not declare image input; switch to an image-capable model to read images',
  );
  assert(
    noVision?.kind === "model_no_vision",
    "a text-only model reading a screenshot is a no-vision failure",
  );
  assert(
    noVision!.actions.includes("modelMenu"),
    "no-vision offers the model menu switch",
  );
  assert(
    noVision!.actions.includes("askAgain"),
    "no-vision keeps ask-again for tasks that need no pictures",
  );
  assert(
    !noVision!.message.includes("deepseek") && !noVision!.message.includes("/tmp"),
    "no-vision copy hides the raw model id and screenshot path",
  );

  const sseDropped = explainChatFailure(
    "Internal error: turn failed: SSE stream ended without [DONE]",
  );
  assert(
    sseDropped?.kind === "stream_interrupted",
    "a mid-stream [DONE] miss is a stream interruption",
  );
  assert(
    sseDropped!.actions.includes("askAgain"),
    "a stream drop offers asking again",
  );
  assert(
    !sseDropped!.message.includes("SSE") && !sseDropped!.message.includes("DONE"),
    "stream drop copy hides the wire detail",
  );

  const diskFull = explainChatFailure(
    "No reply: Hermes couldn't save this conversation, so it stopped rather than lose your messages. Possible causes: the drive is out of room, or another Hermes process is holding the database. Close other Hermes windows, run hermes -p desktop doctor to check storage, then send your message again.",
  );
  assert(
    diskFull?.kind === "local_storage",
    "session persistence failure maps to local_storage",
  );
  assert(
    diskFull!.actions.length === 1 && diskFull!.actions[0] === "askAgain",
    "local storage failure offers asking again after freeing space",
  );
  assert(
    !diskFull!.message.includes("doctor") &&
      !diskFull!.next.includes("doctor") &&
      !diskFull!.message.includes("Hermes"),
    "local storage copy hides CLI commands and raw English",
  );

  const unknown = explainChatFailure("unexpected status 500 Internal Server Error");
  assert(unknown?.kind === "unknown", "bare 500 stays unknown");
  assert(!unknown!.actions.includes("repair"), "unknown failure does not offer a settings apply");

  const { autoFixNoticeKey, failurePrimary, failsNeedAddress, settingsApplyKind } = await import(
    "../src/diagnose-flow"
  );
  assert(
    failurePrimary({ can_apply_repair: true, summary: { fail: 2 } }, false) === "apply-settings",
    "auto-fixable failures offer a settings apply",
  );
  assert(
    failurePrimary({ can_apply_repair: false, summary: { fail: 1 } }, false) === "check-address",
    "gateway-only failures send the user to check the address",
  );
  assert(
    failurePrimary({ can_apply_repair: true, summary: { fail: 0 } }, false) === "apply-settings",
    "a saved key with an auto-fixable warning still offers the settings button",
  );
  assert(
    failurePrimary({ can_apply_repair: true, summary: { fail: 0 } }, true) === null,
    "after the settings button was already used, it is not offered again",
  );
  assert(
    failurePrimary(
      {
        can_apply_repair: false,
        summary: { fail: 1 },
        checks: [{ id: "binary.version", status: "fail", message: "--version timed out after 1.5s" }],
      },
      false,
    ) === null,
    "a slow version check does not send the user to fill the key",
  );
  assert(
    !failsNeedAddress({
      summary: { fail: 1 },
      checks: [{ id: "binary.version", status: "fail", message: "timed out" }],
    }),
    "version timeout is not an address problem",
  );
  assert(
    autoFixNoticeKey({
      suggested_repairs: [{ id: "fix-hermes-browser-mcp", auto_fixable: true }],
    }) === "diagnose.flow.scoreNeedsBrowser",
    "only a browser-tool write names the browser tool",
  );

  const { plainRepairCheckCopy, relatedIssueLabel } = await import("../src/repair-plain");
  const slow = plainRepairCheckCopy({
    id: "binary.version",
    title: "Version command",
    status: "warn",
    message: "--version timed out after 1.5s",
  });
  assert(slow.title === "这一下没读到版本", `slow version title: ${slow.title}`);
  assert(slow.message.includes("已经装好了"), `slow version message: ${slow.message}`);
  assert(!slow.message.includes("强制重装"), "a slow version check does not ask for a reinstall");
  const unread = plainRepairCheckCopy({
    id: "binary.version",
    title: "Version command",
    status: "n/a",
    message: "version command ran but returned no output",
  });
  assert(unread.title === "这一下没读到版本", `unread version title: ${unread.title}`);
  const browserTag = relatedIssueLabel("mcp", "browser");
  assert(browserTag === "浏览器工具还没接上", `browser tag: ${browserTag}`);
  assert(!browserTag.includes("MCP"), "the browser tag does not say MCP");
  assert(
    settingsApplyKind({ summary: { fail: 1 }, last_execute: { executed: ["backup-runtime-configs"] } }) ===
      "nothing",
    "backup alone is not a settings change",
  );
  assert(
    settingsApplyKind({ summary: { fail: 1 }, last_execute: { executed: ["fix-codex-url"] } }) === "still-fail",
    "a write that leaves failures does not count as fixed",
  );
  assert(
    settingsApplyKind({ summary: { fail: 0 }, last_execute: { executed: ["fix-codex-url"] } }) === "changed",
    "a write that clears failures is a settings change",
  );

  const deepseek =
    'LLM HTTP 401 Unauthorized: {"error":{"code":"invalid_request_error","message":"Authentication Fails, Your api key: ****e2e8 is invalid","param":null,"type":"authentication_error"}}';
  const rejectedKey = explainChatFailure(deepseek);
  assert(rejectedKey?.kind === "provider_key", "a rejected key stays a key problem");
  assert(rejectedKey!.message.includes("密钥不对"), "a rejected key is one sentence");
  assert(!rejectedKey!.message.includes("Authentication"), "the sentence hides the provider body");

  const besideMinimax = explainChatFailure(`${deepseek}\nhttps://api.minimax.io/v1`);
  assert(
    besideMinimax?.kind === "provider_key" && !besideMinimax.message.includes("MiniMax"),
    "a MiniMax address beside another 401 is not a MiniMax key",
  );
  const minimaxChat = explainChatFailure(
    "https://api.minimax.io/v1/models → HTTP 401: invalid api key",
  );
  assert(
    minimaxChat?.kind === "provider_key" && !minimaxChat.message.includes("MiniMax"),
    "a chat turn does not claim both MiniMax sites were tried",
  );

  const { explainProviderFailure, accountBlockMessage } = await import("../src/friendly-error");
  const provider = explainProviderFailure(balanceRaw, { statusCode: 429 });
  assert(provider.kind === "balance", "provider verify should say balance, not a bad key");
  const probed = explainProviderFailure(
    "https://api.minimax.io/v1/models → HTTP 401: invalid api key",
    { regionsProbed: true },
  );
  assert(probed.message.includes("MiniMax"), "verify that walked both MiniMax hosts says so");
  const banner = accountBlockMessage("balance");
  assert(banner.includes("去服务商"), "diagnose banner names the next button");
  assert(!banner.includes("LLM HTTP"), "diagnose banner hides the raw dump");

  const notLoggedIn = explainChatFailure(
    "NonInteractiveAuthRequiredError: Not logged in · Please run /login",
  );
  assert(notLoggedIn?.kind === "provider_key", `not logged in kind: ${notLoggedIn?.kind}`);
  assert(
    notLoggedIn?.actions.includes("provider") && notLoggedIn?.actions.includes("native"),
    "not logged in offers both provider and native sign-in",
  );

  const cliMissing = explainChatFailure("Cursor 桌面软件已在本机，命令行还没装。");
  assert(cliMissing?.kind === "provider_key", `cli missing kind: ${cliMissing?.kind}`);
  assert(
    cliMissing?.actions.includes("repair") && cliMissing?.message.includes("命令行"),
    "cli missing points at Auto-fix",
  );

  const officialQuota = explainChatFailure("API Error: 402 额度用完了，官方对话先停一下。再买一档就能继续。");
  assert(officialQuota?.kind === "provider_key", `official quota kind: ${officialQuota?.kind}`);
  assert(officialQuota!.actions.includes("officialBuy"), "official quota offers the buy button");
  assert(officialQuota!.actions.includes("modelMenu"), "official quota also offers switching models");
  assert(officialQuota!.message.includes("官方额度用完了"), `official quota sentence: ${officialQuota!.message}`);
  assert(officialQuota!.next.includes("换模型"), `official quota next step: ${officialQuota!.next}`);
  assert(!officialQuota!.message.includes("402") && !officialQuota!.message.includes("API Error"), "official quota hides the raw status");

  const cursorLogin = explainChatFailure(
    "Cursor 要用它自己的账号，服务商里的密钥用不了。请点「打开原生」登录，或换用 Codex / Claude Code / Qoder。",
  );
  assert(cursorLogin?.kind === "session_expired", `cursor login kind: ${cursorLogin?.kind}`);
  assert(
    cursorLogin?.actions.includes("native") && cursorLogin?.message.includes("Cursor"),
    "cursor login points at Open Native",
  );

  console.log("chat-failure.test.ts OK");
}

void main();
