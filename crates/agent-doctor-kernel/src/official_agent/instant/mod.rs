//! Instant local computer-use commands (zero LLM round-trip).
//!
//! Short, unambiguous navigation utterances such as scrolling, switching tabs,
//! zooming, opening a named app, pressing a safe shortcut, or repeating the
//! previous scroll ("再多滚一点") execute straight against `call_computer_tool`
//! without waiting on a model or consuming tokens.
//!
//! Anything ambiguous, multi-step, file/URL-like, or destructive returns `None`
//! so the normal built-in agent loop (and its confirmation gate) handles it.
//!
//! Idea reference: `walidboulanouar/freefall` (`src/freefall/instant.py`, MIT).

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long "再来" / "再多滚一点" / "a bit more" remembers the last scroll.
const REPEAT_WINDOW: Duration = Duration::from_secs(15);

/// Maximum character length considered for an instant command.
const MAX_INPUT_CHARS: usize = 48;

/// Default and preset scroll steps (clamped to `1..=12` to match the hand).
const SCROLL_LITTLE: i64 = 2;
const SCROLL_DEFAULT: i64 = 4;
const SCROLL_HALF_PAGE: i64 = 5;
const SCROLL_MORE: i64 = 8;
const SCROLL_PAGE: i64 = 10;

const FILE_EXTENSIONS: &[&str] = &[
    ".md", ".txt", ".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".json", ".toml", ".yaml",
    ".yml", ".py", ".go", ".java", ".kt", ".swift", ".c", ".cc", ".cpp", ".h", ".hpp", ".html",
    ".htm", ".css", ".scss", ".less", ".xml", ".svg", ".pdf", ".doc", ".docx", ".xls", ".xlsx",
    ".ppt", ".pptx", ".csv", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".mp3",
    ".wav", ".m4a", ".mp4", ".mov", ".mkv", ".zip", ".tar", ".gz", ".tgz", ".7z", ".rar", ".dmg",
    ".pkg", ".iso", ".log", ".env", ".sh", ".zsh", ".bash", ".sql", ".db", ".sqlite", ".lock",
    ".ini", ".cfg", ".conf",
];

const ZH_TASKY_TOKENS: &[&str] = &[
    "文件夹",
    "文件",
    "目录",
    "项目",
    "工程",
    "代码",
    "网页",
    "网址",
    "链接",
    "页面",
    "标签页",
    "标签",
    "窗口",
    "控制台",
    "这个",
    "那个",
    "刚才",
    "上面",
    "下面",
    "然后",
    "并且",
    "以及",
    "顺便",
    "里的",
    "中的",
    "里面",
    "它",
    "并",
    "再",
    "把",
    "给",
    "去",
    "看",
    "查",
    "找",
    "搜",
    "发",
    "写",
    "改",
    "删",
    "关",
    "帮",
    "里",
    "的",
];

const EN_TASKY_WORDS: &[&str] = &[
    "file",
    "folder",
    "directory",
    "dir",
    "project",
    "repo",
    "page",
    "webpage",
    "website",
    "site",
    "url",
    "link",
    "tab",
    "window",
    "it",
    "this",
    "that",
    "them",
    "and",
    "then",
    "in",
    "into",
    "on",
    "to",
    "with",
    "for",
    "from",
    "of",
    "the",
    "my",
    "a",
    "an",
    "new",
    "all",
    "up",
    "down",
    "back",
    "here",
    "there",
    "search",
    "find",
    "check",
    "read",
    "edit",
    "send",
    "write",
    "delete",
    "close",
    "settings",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
}

impl ScrollDirection {
    fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastScroll {
    pub direction: ScrollDirection,
    pub amount: i64,
    pub at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstantAction {
    Scroll {
        direction: ScrollDirection,
        amount: i64,
    },
    Press {
        key: String,
        zh_done: String,
        en_done: String,
    },
    Open {
        app: String,
    },
    ClickCursor,
    Type {
        text: String,
    },
}

static LAST_SCROLL: Mutex<Option<LastScroll>> = Mutex::new(None);

fn load_last_scroll() -> Option<LastScroll> {
    LAST_SCROLL.lock().ok().and_then(|guard| *guard)
}

fn store_last_scroll(direction: ScrollDirection, amount: i64) {
    if let Ok(mut guard) = LAST_SCROLL.lock() {
        *guard = Some(LastScroll {
            direction,
            amount,
            at: Instant::now(),
        });
    }
}

mod execute;
mod keys;
mod parse;
mod scroll;

#[cfg(test)]
mod tests;

pub use execute::try_run_instant_command;
pub use parse::parse_instant;
