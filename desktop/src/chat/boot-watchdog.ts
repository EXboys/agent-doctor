// Boot watchdog for the Ask window. Kept as its own module so the page can
// ship a strict `script-src 'self'`: it must survive chat.ts failing to boot,
// so it never imports from the chat graph.
const isZh = (navigator.language || "").toLowerCase().startsWith("zh");

function showBootNotice(zhText: string, enText: string): void {
  const log = document.getElementById("chat-log");
  if (!log || document.getElementById("chat-boot-error")) return;
  const box = document.createElement("div");
  box.id = "chat-boot-error";
  box.className = "chat-bubble meta";
  box.style.margin = "12px";
  box.textContent = isZh ? zhText : enText;
  log.appendChild(box);
}

window.addEventListener("error", function () {
  const log = document.getElementById("chat-log");
  if (!log || log.querySelector(".chat-session, .chat-bubble.assistant, .chat-bubble.user")) return;
  showBootNotice(
    "对话页面加载出错。请关闭当前窗口重新打开，或完全退出 Agent Doctor 后再试。",
    "The chat page hit a startup error. Close this window and reopen it, or restart Agent Doctor.",
  );
});

// Stuck Ask webviews keep the shell but never boot chat.ts — force a reload once.
window.setTimeout(function () {
  const win = window as Window & { __AD_ASK_BOOTED__?: boolean };
  if (win.__AD_ASK_BOOTED__) return;
  const sessions = document.getElementById("chat-sessions");
  const emptyList = sessions && sessions.childElementCount === 0;
  const placeholder = document.getElementById("chat-boot-placeholder");
  if (!emptyList && !placeholder) return;
  if (sessionStorage.getItem("ad-ask-reload") === "1") {
    showBootNotice(
      "对话列表没能加载出来。请完全退出 Agent Doctor 再重新打开；如果还是不行，可以点顶部诊断检查一下。",
      "Could not load your chats. Please quit and reopen Agent Doctor; if it keeps happening, run Diagnose.",
    );
    return;
  }
  sessionStorage.setItem("ad-ask-reload", "1");
  location.reload();
}, 2500);
