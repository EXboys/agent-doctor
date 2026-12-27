import { installsDesktopAndCli, isExperimentalRuntime } from "./agent-catalog-groups";
import { t, type MessageKey } from "./i18n";

export function errorDetail(error: unknown): string {
  return String(error ?? "").trim();
}

/**
 * Beginner-safe error line: plain sentence first, raw detail only as a second line.
 * Paths / English dumps must never be the only explanation.
 */
export function withErrorDetail(message: string, error: unknown): string {
  const detail = errorDetail(error);
  if (!detail || detail === "unknown" || message.includes(detail)) {
    return message;
  }
  return t("error.withDetail", { message, detail });
}

/** One sentence after a runtime install. Update keeps the existing wording. */
export function installDoneSentence(runtime: string, update: boolean): string {
  if (update) return t("runtime.updateOk");
  if (installsDesktopAndCli(runtime)) return t("runtime.installOkDual");
  if (runtime === "hermes") return t("runtime.installOkHermes");
  if (runtime === "claude-code") return t("runtime.installOkClaude");
  if (runtime === "codex") return t("runtime.installOkCodex");
  return t("runtime.installOk");
}

/** Match timeout as a whole word, so a field name stays out of the failure. */
function looksLikeTimeoutFailure(lower: string): boolean {
  return /\b(?:etimedout|timed?\s*out|timeout)\b/.test(lower);
}

function installLooksLikeNetwork(detail: string): boolean {
  const lower = detail.toLowerCase();
  return (
    looksLikeTimeoutFailure(lower) ||
    /claude\.ai|chatgpt\.com|enotfound|econnrefused|could not resolve|could not connect|internet connection|failed to download|connection refused|firewall|curl: \([0-9]+\)|network|dns|连不上|网络|下载不下来/.test(
      lower,
    )
  );
}

/** Install failures stay one sentence. The log button still holds the raw output. */
export function installFailureSentence(detail: string): string {
  const desktopCliMissing =
    detail.includes("桌面软件已在本机") && detail.includes("命令行还没装");
  if (desktopCliMissing && installLooksLikeNetwork(detail)) {
    return t("runtime.installFailMissingCliNetwork");
  }
  if (detail.includes("桌面软件还没装")) {
    return t("runtime.installFailMissingApp");
  }
  if (desktopCliMissing) {
    return t("runtime.installFailMissingCli");
  }
  if (installLooksLikeNetwork(detail)) {
    return t("runtime.installFailNetwork");
  }
  if (installLooksLikeNodeRuntime(detail)) {
    return t("runtime.installFailNode");
  }
  return t("runtime.installFailed");
}

/** Official installers refuse the Node already on the computer. */
function installLooksLikeNodeRuntime(detail: string): boolean {
  const lower = detail.toLowerCase();
  return (
    /installation stopped without changing node/.test(lower) ||
    /active node\.js must be/.test(lower) ||
    /does not meet openclaw's node/.test(lower) ||
    /node\.js requirement/.test(lower) ||
    /node\.js .+ (must be|too old|older than)/.test(lower)
  );
}

/** Experimental agents fail often. Mainland products are not a network problem. */
export function experimentalInstallFailure(runtime: string): string {
  if (runtime === "hermes") return t("runtime.installFailedHermes");
  return t("runtime.installFailedExperimental");
}

/** Experimental agents fail often. Say that, and do not dump the installer log. */
export function installFailureSentenceFor(runtime: string, detail: string): string {
  const specific = installFailureSentence(detail);
  if (specific !== t("runtime.installFailed")) return specific;
  if (isExperimentalRuntime(runtime)) return experimentalInstallFailure(runtime);
  return specific;
}

/** TeamUps browser-login failures: one plain sentence, no HTML or English dumps. */
export function teamupsLoginFailure(error: unknown): string {
  const lower = errorDetail(error).toLowerCase();
  if (/\(404|\(405|\(501|html page/.test(lower)) {
    return t("resources.mallLoginUnavailable");
  }
  if (/\(5\d\d/.test(lower)) {
    return t("resources.mallLoginServerDown");
  }
  if (
    /error sending request|dns|timed?\s*out|timeout|connection|unreachable|certificate|tls/.test(
      lower,
    )
  ) {
    return t("resources.mallLoginNetwork");
  }
  return t("resources.mallLoginFailed");
}

/** TeamUps mall install — hide English pack-id errors from beginners. */
export function teamupsMallInstallFailure(error: unknown): string {
  const lower = errorDetail(error).toLowerCase();
  if (/pack id|pack slug required|needs a pack/.test(lower)) {
    return t("resources.mallInstallNeedsUpdate");
  }
  if (/401|403|license|rejected/.test(lower)) {
    return t("resources.mallInstallNeedLogin");
  }
  if (/produced no skills|nothing was downloaded|sha256 mismatch|invalid skill zip/.test(lower)) {
    return t("resources.mallInstallBrokenPackage");
  }
  if (/manifest failed \(404|\"detail\":\"not found\"|teamups install failed/i.test(lower)) {
    return t("resources.mallInstallWrongServer");
  }
  if (
    /error sending request|dns|timed?\s*out|timeout|connection|unreachable|certificate|tls/.test(
      lower,
    )
  ) {
    return t("resources.mallInstallNetwork");
  }
  return t("resources.mallInstallFailed");
}

export type ProviderFailureKind =
  | "key"
  | "url"
  | "model"
  | "missing"
  | "balance"
  | "glm_plan"
  | "rate_limit"
  | "unknown";

export type LlmAccountBlock = "balance" | "rate_limit";

/** Provider said the key works but the account cannot answer: no credit, or a temporary limit. */
export function explainLlmAccountBlock(error: unknown): LlmAccountBlock | null {
  const raw = errorDetail(error);
  if (!raw) return null;
  const lower = raw.toLowerCase();
  const balance =
    /"code"\s*:\s*"?1113\b/.test(lower) ||
    /余额不足|无可用资源包|请充值|欠费/.test(raw) ||
    /insufficient[_\s-]*(quota|balance|credit)|exceeded your current quota|billing[_\s-]*hard[_\s-]*limit|account.?balance|no available resource/.test(
      lower,
    );
  if (balance) return "balance";
  if (
    /\b429\b|too many requests|rate[_\s-]*limit|请求过于频繁|请求频率|限流/.test(lower)
  ) {
    return "rate_limit";
  }
  return null;
}

export function accountBlockMessage(kind: LlmAccountBlock): string {
  return kind === "balance"
    ? t("diagnose.flow.accountBalance")
    : t("diagnose.flow.accountRateLimit");
}

export type ProviderFailureExplain = {
  kind: ProviderFailureKind;
  /** One plain sentence naming the problem. */
  message: string;
  /** What to tap / fill next. */
  next: string;
};

function stripProviderNoise(raw: string): string {
  return raw
    .replace(/^provider connectivity check failed:\s*/i, "")
    .replace(/^Anthropic endpoint (rejected key|error):\s*/i, "")
    .replace(/^Anthropic request failed:\s*/i, "")
    .trim();
}

/**
 * Classify personal-provider verify/apply failures into beginner copy.
 * Prefer statusCode when present; otherwise match common English dumps.
 */
export function explainProviderFailure(
  error: unknown,
  opts?: { statusCode?: number | null; regionsProbed?: boolean },
): ProviderFailureExplain {
  const status = opts?.statusCode ?? null;
  const raw = stripProviderNoise(errorDetail(error));
  const lower = raw.toLowerCase();
  const account = explainLlmAccountBlock(raw);

  if (isGlmCodingPlanOnPayg(raw, lower)) {
    return {
      kind: "glm_plan",
      message: t("provider.fail.glmPlan"),
      next: t("provider.fail.glmPlanNext"),
    };
  }

  if (account === "balance") {
    return {
      kind: "balance",
      message: t("provider.fail.balance"),
      next: t("provider.fail.balanceNext"),
    };
  }

  // That sentence is true only after verify walked MiniMax's other hosts.
  // A chat log can name a MiniMax address next to some other rejected key.
  if (
    opts?.regionsProbed === true &&
    /minimaxi?\.(cn|com|io)/.test(lower) &&
    (status === 401 || /http 401|\b1004\b|\b2049\b|invalid api key/.test(lower))
  ) {
    return {
      kind: "key",
      message: t("provider.fail.minimaxKey"),
      next: t("provider.fail.minimaxKeyNext"),
    };
  }

  if (isModelNameProblem(raw, lower)) {
    return {
      kind: "model",
      message: t("provider.fail.model"),
      next: t("provider.fail.modelNext"),
    };
  }

  if (account === "rate_limit" || status === 429) {
    return {
      kind: "rate_limit",
      message: t("provider.fail.rateLimit"),
      next: t("provider.fail.rateLimitNext"),
    };
  }

  if (
    status === 401 ||
    status === 403 ||
    /unauthorized|forbidden|invalid.?api.?key|incorrect.?api.?key|authentication|auth.?fail|rejected key|401|403/.test(
      lower,
    )
  ) {
    return {
      kind: "key",
      message: t("provider.fail.key"),
      next: t("provider.fail.keyNext"),
    };
  }

  if (
    /api key must not be empty|key must not be empty|missing.*key|not logged in|please run \/login|noninteractiveauthrequirederror/.test(
      lower,
    )
  ) {
    return {
      kind: "missing",
      message: t("provider.fail.missingKey"),
      next: t("provider.fail.missingKeyNext"),
    };
  }

  if (/model must not be empty|missing.*model/.test(lower)) {
    return {
      kind: "missing",
      message: t("provider.fail.missingModel"),
      next: t("provider.fail.missingModelNext"),
    };
  }

  if (
    status === 404 ||
    looksLikeTimeoutFailure(lower) ||
    /enotfound|getaddrinfo|name.?resolution|econnrefused|connection.?refused|network|unreachable|ssl|certificate|tls|dns|no models endpoint|request failed|failed to fetch|http 404|\b404\b/.test(
      lower,
    )
  ) {
    return {
      kind: "url",
      message: t("provider.fail.url"),
      next: t("provider.fail.urlNext"),
    };
  }

  return {
    kind: "unknown",
    message: t("provider.fail.unknown"),
    next: t("provider.fail.unknownNext"),
  };
}

/** One calm card line: problem + what to do. Never dumps URL/JSON by default. */
export function formatProviderFailure(
  error: unknown,
  opts?: { statusCode?: number | null; regionsProbed?: boolean },
): string {
  const explained = explainProviderFailure(error, opts);
  return t("provider.fail.combined", {
    message: explained.message,
    next: explained.next,
  }).replace(/\s+/g, " ").trim();
}

/** Generic beginner failure: fixed message + classified next step; no raw dumps. */
export function withProviderFailure(messageKey: MessageKey, error: unknown): string {
  const explained = explainProviderFailure(error);
  const message = t(messageKey);
  // Prefer the classified one-card line; fall back to messageKey + next if kind is unknown
  // and the key already names a different action (e.g. save failed).
  if (messageKey === "personal.verifyFailed" || messageKey === "diagnose.flow.verifyFailed") {
    return formatProviderFailure(error);
  }
  return `${message} ${explained.next}`.replace(/\s+/g, " ").trim();
}

export type ChatFailureKind =
  | "glm_codex_url"
  | "glm_coding_plan"
  | "geo_blocked"
  | "agy_region"
  | "macos_denied"
  | "local_storage"
  | "account_balance"
  | "rate_limit"
  | "session_expired"
  | "account_model"
  | "model_no_vision"
  | "stream_interrupted"
  | "provider_key"
  | "provider_url"
  | "provider_model"
  | "network"
  | "unknown";

export type ChatFailureAction =
  | "provider"
  | "repair"
  | "native"
  | "privacy"
  | "askAgain"
  | "relogin"
  | "officialLogin"
  | "officialBuy"
  | "modelMenu"
  | "report";

export type ChatFailureExplain = {
  kind: ChatFailureKind;
  message: string;
  next: string;
  actions: ChatFailureAction[];
  /** Ask runtime of the failed turn, when the caller knows it. */
  runtime?: string;
  /** Terminal status of the failed turn, when the caller knows it. */
  turnStatus?: string;
};

/** A coding-plan key on the pay-as-you-go address. GLM says "no balance"; Qwen and Kimi say the key is invalid. */
function isGlmCodingPlanOnPayg(raw: string, lower: string): boolean {
  const glmPayg =
    /open\.bigmodel\.cn|api\.z\.ai/.test(lower) &&
    /\/api\/paas\/v4/.test(lower) &&
    !/\/api\/coding\//.test(lower);
  if (glmPayg) {
    return (
      /"code"\s*:\s*"?1113\b/.test(lower) ||
      /"code"\s*:\s*"?1315\b/.test(lower) ||
      /编程套餐|coding plan/.test(raw)
    );
  }
  const qwenPayg = /dashscope/.test(lower) && !/coding[-.]dashscope/.test(lower);
  const kimiPayg = /api\.moonshot\.(cn|ai)/.test(lower);
  if (!qwenPayg && !kimiPayg) return false;
  return /\b401\b|\b403\b|invalid api-key|invalid access token|unauthorized|authentication/.test(
    lower,
  );
}

function isGlmCodexResponses404(lower: string): boolean {
  return (
    /paas\/v4\/responses/.test(lower) ||
    (/open\.bigmodel\.cn|api\.z\.ai/.test(lower) &&
      (/unexpected status 404|404 not found|status 404/.test(lower) ||
        /\/responses/.test(lower))) ||
    /codex needs zhipu responses|responses_base_url|chat-completions host.*codex/i.test(lower)
  );
}

function isMacosFileDenied(lower: string): boolean {
  // Only Codex failing while it loads its own config. Claude's
  // `EPERM: operation not permitted, open '.mcp.json'` is a different miss
  // and those four Files and Folders switches cannot clear it.
  return (
    /operation not permitted/.test(lower) &&
    (/config error/.test(lower) || /loading default config/.test(lower))
  );
}

/** The signed-in account cannot refresh. A pasted key is a different failure. */
function isExpiredSignIn(lower: string): boolean {
  return (
    /token[_\s-]*expired/.test(lower) ||
    /authentication token is expired/.test(lower) ||
    /could not be refreshed/.test(lower) ||
    /failed to refresh token/.test(lower)
  );
}

/**
 * The model id is wrong or retired. A signed-in account refusing one of its
 * own models is a different case and stays out of this shape.
 */
function isModelNameProblem(raw: string, lower: string): boolean {
  if (/chatgpt account|claude account/.test(lower) && /model is not supported/.test(lower)) {
    return false;
  }
  if (/模型不存在|模型已下线|模型已下架|无此模型|没有这个模型/.test(raw)) return true;
  if (
    /model[_\s-]?not[_\s-]?found|model[_\s-]?deprecated|invalid[_\s-]?model|unknown[_\s-]?model|no such model|model is not supported|deprecated model/.test(
      lower,
    )
  ) {
    return true;
  }
  return /model[^.\n]{0,80}(does not exist|doesn't exist|not found|is deprecated|has been deprecated|was deprecated|is not supported)/.test(
    lower,
  );
}

/** The signed-in account refused the model. The id itself is not the rule. */
function isAccountModelRejected(lower: string): boolean {
  if (!/model is not supported/.test(lower)) return false;
  return /chatgpt account/.test(lower) || /claude account/.test(lower);
}

/** Google refused this account: the region has no Antigravity login. */
function isAgyRegionRefusal(raw: string): boolean {
  const text = raw.replace(/^[\s⚠⚠️]+/u, "").trim();
  if (!text || text.length > 800) return false;
  const lower = text.toLowerCase();
  return (
    lower.includes("#3501") ||
    lower.includes("valid license of this product") ||
    lower.includes("not currently available in your location") ||
    (lower.includes("not eligible") && lower.includes("antigravity"))
  );
}

/** The sentence on screen. A region refusal follows the interface language. */
export function personFacingAssistantText(raw: string): string {
  const explained = explainChatFailure(raw);
  if (explained?.kind !== "agy_region") return raw;
  return formatChatFailureLine(explained);
}

/** HTTP 402, or a quota-exhausted refusal, on the official line. */
function isOfficialQuotaOut(raw: string, lower: string): boolean {
  const quota =
    /额度用完|额度已用完|官方额度|official quota|quota (?:is )?(?:exhausted|exceeded|used up)|insufficient[_\s-]*quota/.test(
      lower,
    ) || /额度用完|额度已用完/.test(raw);
  if (!quota) return false;
  return /\b402\b/.test(lower) || /api error/.test(lower) || /官方|official/.test(lower);
}

function isGeoBlockedService(lower: string): boolean {
  return (
    (/api\.anthropic\.com|auth\.openai\.com/.test(lower) &&
      (/403|forbidden|not available in your country|supported countries/.test(lower) ||
        /unable to connect to anthropic|failed to connect to api\.anthropic/.test(lower))) ||
    /not logged in.*codex|codex.*not logged in/.test(lower)
  );
}

export type ProviderField = "name" | "url" | "key" | "model";

/** One sentence that names only the fields that are still empty. */
export function missingProviderFieldsMessage(missing: ProviderField[]): string {
  const labels = missing.map((field) => {
    switch (field) {
      case "name":
        return t("personal.fieldName");
      case "url":
        return t("personal.fieldUrl");
      case "key":
        return t("personal.fieldKey");
      case "model":
        return t("personal.fieldModel");
    }
  });
  if (labels.length === 0) return "";
  if (labels.length === 1) return t("personal.missingOne", { field: labels[0] });
  return t("personal.missingList", { fields: labels.join("、") });
}

/** Classify Codex / Ask stderr and API dumps for in-chat beginner copy. */
export function explainChatFailure(raw: string): ChatFailureExplain | null {
  const text = raw.trim();
  if (!text) return null;
  const lower = text.toLowerCase();

  // Built-in doctor agent: the monthly gift ran out (server 402).
  if (lower.includes("insufficient_quota") && lower.includes("免费次数已用完")) {
    const served = /"message"\s*:\s*"([^"]+)"/.exec(raw)?.[1] ?? "";
    return {
      kind: "provider_key",
      message: served || t("chat.fail.agentQuotaOut.message"),
      next: t("chat.fail.agentQuotaOut.next"),
      actions: ["officialBuy"],
    };
  }

  // Official line refused the turn because the bought quota is gone.
  // Match the status and the quota shape, not one gateway sentence.
  if (isOfficialQuotaOut(text, lower)) {
    return {
      kind: "provider_key",
      message: t("chat.fail.officialQuotaOut.message"),
      next: t("chat.fail.officialQuotaOut.next"),
      actions: ["modelMenu", "officialBuy"],
    };
  }

  // Built-in doctor agent: not signed in to the official account.
  if (lower.includes("doctor_needs_login")) {
    return {
      kind: "provider_key",
      message: t("chat.fail.doctorNeedsLogin.message"),
      next: t("chat.fail.doctorNeedsLogin.next"),
      actions: ["officialLogin"],
    };
  }

  // Built-in doctor agent: no model service wired yet.
  if (lower.includes("doctor_no_provider")) {
    return {
      kind: "provider_key",
      message: t("chat.fail.doctorNoProvider.message"),
      next: t("chat.fail.doctorNoProvider.next"),
      actions: ["provider"],
    };
  }

  // Computer use / a picture file on a text-only model: the harness refuses
  // to turn the file into an image block. Switching models is the only fix.
  if (/does not declare image input|cannot read .* as an image/.test(lower)) {
    return {
      kind: "model_no_vision",
      message: t("chat.fail.modelNoVision.message"),
      next: t("chat.fail.modelNoVision.next"),
      actions: ["modelMenu", "askAgain"],
    };
  }

  const account = explainLlmAccountBlock(text);

  // Dual-client Ask needs the CLI. Desktop IDE alone is not enough.
  if (text.includes("命令行还没装") || /command line.*(missing|not installed)|cli.*(missing|not installed)/i.test(lower)) {
    return {
      kind: "provider_key",
      message: t("chat.fail.cliMissing.message"),
      next: t("chat.fail.cliMissing.next"),
      actions: ["repair", "askAgain"],
    };
  }

  // Cursor CLI only accepts a Cursor account / CURSOR_API_KEY, not 服务商 keys.
  if (text.includes("Cursor 要用它自己的账号") || text.includes("服务商里的密钥用不了")) {
    return {
      kind: "session_expired",
      message: t("chat.fail.cursorNeedsLogin.message"),
      next: t("chat.fail.cursorNeedsLogin.next"),
      actions: ["native", "askAgain"],
    };
  }

  if (isExpiredSignIn(lower)) {
    return {
      kind: "session_expired",
      message: t("chat.fail.sessionExpired.message"),
      next: t("chat.fail.sessionExpired.next"),
      actions: ["relogin"],
    };
  }

  // ACP CLI (WorkBuddy / Qoder / Cursor) is not signed in yet and rejected `session/new`
  // with bare `"Authentication required"` (no HTTP status or API URL). That is an account
  // sign-in prompt, not a pasted API key error on the Provider page.
  if (
    /^authentication required\b/i.test(text) ||
    (lower.includes("authentication required") &&
      !/\b401\b|\b403\b|http|api[-_\s]?key|bearer/.test(lower))
  ) {
    return {
      kind: "session_expired",
      message: t("chat.fail.cliAuthRequired.message"),
      next: t("chat.fail.cliAuthRequired.next"),
      actions: ["native", "askAgain"],
    };
  }

  if (isGlmCodingPlanOnPayg(text, lower)) {
    return {
      kind: "glm_coding_plan",
      message: t("chat.fail.glmPlan.message"),
      next: t("chat.fail.glmPlan.next"),
      actions: ["provider"],
    };
  }

  if (isModelNameProblem(text, lower)) {
    return {
      kind: "provider_model",
      message: t("provider.fail.model"),
      next: t("provider.fail.modelNext"),
      actions: ["provider", "native"],
    };
  }

  if (account === "balance") {
    return {
      kind: "account_balance",
      message: t("chat.fail.balance.message"),
      next: t("chat.fail.balance.next"),
      actions: ["provider"],
    };
  }

  if (account === "rate_limit") {
    return {
      kind: "rate_limit",
      message: t("chat.fail.rateLimit.message"),
      next: t("chat.fail.rateLimit.next"),
      actions: ["askAgain"],
    };
  }

  if (isGlmCodexResponses404(lower)) {
    return {
      kind: "glm_codex_url",
      message: t("chat.fail.glmCodex.message"),
      next: t("chat.fail.glmCodex.next"),
      actions: ["repair", "provider", "native"],
    };
  }

  if (isAgyRegionRefusal(text)) {
    return {
      kind: "agy_region",
      message: t("chat.fail.agyRegion.message"),
      next: t("chat.fail.agyRegion.next"),
      actions: ["provider"],
    };
  }

  if (isGeoBlockedService(lower)) {
    return {
      kind: "geo_blocked",
      message: t("chat.fail.geo.message"),
      next: t("chat.fail.geo.next"),
      actions: ["provider", "native"],
    };
  }

  if (isMacosFileDenied(lower)) {
    return {
      kind: "macos_denied",
      message: t("chat.fail.macosDenied.message"),
      next: t("chat.fail.macosDenied.next"),
      actions: ["privacy"],
    };
  }

  if (
    /no space left on device|\benospc\b|os error 28|database or disk is full|disk is probably full|drive is out of room|couldn't save this conversation|session storage was busy/.test(
      lower,
    )
  ) {
    return {
      kind: "local_storage",
      message: t("chat.fail.localStorage.message"),
      next: t("chat.fail.localStorage.next"),
      actions: ["askAgain"],
    };
  }

  if (isAccountModelRejected(lower)) {
    return {
      kind: "account_model",
      message: t("chat.fail.accountModel.message"),
      next: t("chat.fail.accountModel.next"),
      actions: ["askAgain"],
    };
  }

  // DeepSeek Harness talks to DeepSeek with a key of its own: a saved
  // api.deepseek.com provider, the signed-in official account's purchased
  // quota, or its own sign-in. None was wired, so the turn died before any
  // model call ("no API key for provider route ...").
  if (lower.includes("no api key for provider route")) {
    return {
      kind: "provider_key",
      message: t("chat.fail.dshNeedsKey.message"),
      next: t("chat.fail.dshNeedsKey.next"),
      actions: ["provider"],
    };
  }

  // Hermes's resident gateway refused this session's profile ("profile parked
  // (only one profile exists)"): the gateway booted before the profile
  // existed. The ask already restarted the gateway and retried once; this
  // copy covers a retry that still failed.
  if (/gateway inaccessible|profile parked|only one profile exists/.test(lower)) {
    return {
      kind: "provider_key",
      message: t("chat.fail.hermesGateway.message"),
      next: t("chat.fail.hermesGateway.next"),
      actions: ["askAgain"],
    };
  }

  // The harness's turn died mid-stream: the model service closed the reply
  // before the [DONE] sentinel. Part of the turn (thinking, tool steps) may
  // already be on screen, so the copy says the turn stopped, not that
  // nothing ran.
  if (/sse stream ended without/.test(lower)) {
    return {
      kind: "stream_interrupted",
      message: t("chat.fail.streamDrop.message"),
      next: t("chat.fail.streamDrop.next"),
      actions: ["askAgain"],
    };
  }

  // Transport-shaped failure: timed out, channel closed, or reconnect exhausted.
  // That is not a bad gateway address the user typed — "Check the address" cannot
  // clear it. Match the shape (retry counter, closed channel, bare timeout without
  // an HTTP status), never one host or one product name.
  if (isTransportNetworkFailure(lower)) {
    return {
      kind: "network",
      message: t("chat.fail.network.message"),
      next: t("chat.fail.network.next"),
      actions: ["askAgain", "native"],
    };
  }

  const provider = explainProviderFailure(text);
  // Address and unknown failures cannot be rewritten here. Do not offer a settings apply.
  const actions: ChatFailureAction[] = ["provider", "native"];

  let kind: ChatFailureKind = "unknown";
  if (provider.kind === "glm_plan") kind = "glm_coding_plan";
  else if (provider.kind === "key" || provider.kind === "missing") kind = "provider_key";
  else if (provider.kind === "url") kind = "provider_url";
  else if (provider.kind === "model") kind = "provider_model";
  else if (
    looksLikeTimeoutFailure(lower) ||
    /reconnecting|network|connection|unreachable|dns|certificate|tls/.test(lower)
  ) {
    kind = "network";
  } else if (
    /unexpected status|\b401\b|\b403\b|\b404\b|\b500\b|\b502\b|\b503\b|not found|forbidden/.test(lower)
  ) {
    kind = "unknown";
  } else {
    return null;
  }

  if (kind === "network") {
    return {
      kind,
      message: t("chat.fail.network.message"),
      next: t("chat.fail.network.next"),
      actions: ["askAgain", "native"],
    };
  }

  return {
    kind,
    message: provider.message,
    next: chatProviderNext(kind, provider.next),
    actions: [...new Set(actions)],
  };
}

/** Chat points at the action that is on the card. */
function chatProviderNext(kind: ChatFailureKind, fallback: string): string {
  if (kind === "provider_url") return t("chat.fail.url.next");
  if (kind === "provider_key") return t("chat.fail.key.next");
  if (kind === "provider_model") return t("chat.fail.model.next");
  if (kind === "unknown") return t("chat.fail.unknown.next");
  return fallback;
}

/**
 * A turn never got an HTTP status from the model host: the socket timed out,
 * the transport closed, or reconnect ran out. Distinguish from a typed gateway
 * address that was refused (ECONNREFUSED / 404 / getaddrinfo).
 */
function isTransportNetworkFailure(lower: string): boolean {
  if (
    /reconnecting\.\.\.\s*\d+\s*\/\s*\d+|transport channel closed|workspace routing discovery failed|failed to refresh available models/.test(
      lower,
    )
  ) {
    return true;
  }
  if (
    /\b404\b|\b401\b|\b403\b|\b429\b|econnrefused|connection refused|getaddrinfo|enotfound|no models endpoint|unexpected status/.test(
      lower,
    )
  ) {
    return false;
  }
  return /request timed out|error sending request|connection reset by peer|worker quit with fatal|timed?\s*out after/.test(
    lower,
  );
}

export function formatChatFailureLine(explain: ChatFailureExplain): string {
  return t("provider.fail.combined", {
    message: explain.message,
    next: explain.next,
  })
    .replace(/\s+/g, " ")
    .trim();
}

/** Desktop app is signed in, and the command-line side still is not. */
export function desktopNeedsAnotherLogin(row: {
  logged_in: boolean;
  desktop_logged_in?: boolean;
  desktop_needs_sync?: boolean;
}): boolean {
  return Boolean(row.desktop_logged_in && (row.desktop_needs_sync || !row.logged_in));
}

/** Command line can answer with this account. */
export function cliReadyToUse(row: { logged_in: boolean; desktop_needs_sync?: boolean }): boolean {
  return Boolean(row.logged_in && !row.desktop_needs_sync);
}

/**
 * The bare "Authentication required" sentence, only when this account's row
 * already says the desktop app is signed in. Other sign-in failures stay as they are.
 */
export function phraseDesktopLoginFailure<T extends ChatFailureExplain>(
  explain: T,
  row: { logged_in: boolean; desktop_logged_in?: boolean; desktop_needs_sync?: boolean } | null | undefined,
): T {
  if (!row || !desktopNeedsAnotherLogin(row)) return explain;
  if (explain.kind !== "session_expired" || !explain.actions.includes("native")) return explain;
  if (explain.message !== t("chat.fail.cliAuthRequired.message")) return explain;
  return { ...explain, message: t("account.desktopAgain"), next: "" };
}
