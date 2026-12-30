use super::parse::strip_any_prefix;
use super::{
    InstantAction, LastScroll, ScrollDirection, SCROLL_DEFAULT, SCROLL_HALF_PAGE, SCROLL_LITTLE,
    SCROLL_MORE, SCROLL_PAGE,
};

pub(super) fn parse_repeat_scroll(
    lower: &str,
    recent: Option<LastScroll>,
) -> Option<InstantAction> {
    // Explicit "another page" works with recent direction or defaults to down.
    if matches!(
        lower,
        "再翻一页" | "再来一页" | "another page" | "one more page"
    ) {
        let direction = recent.map_or(ScrollDirection::Down, |ls| ls.direction);
        return Some(InstantAction::Scroll {
            direction,
            amount: SCROLL_PAGE,
        });
    }

    // Half-step repeat: requires a recent scroll within the 15s window.
    if matches!(
        lower,
        "再多滚一点"
            | "再多滚点"
            | "再多滑一点"
            | "再多滑点"
            | "再多一点"
            | "再多点"
            | "再滚一点"
            | "再滚点"
            | "再滑一点"
            | "再滑点"
            | "再一点"
            | "再稍微滚一点"
            | "再稍微滑一点"
            | "a little more"
            | "a bit more"
            | "scroll a little more"
            | "scroll a bit more"
    ) {
        let last = recent?;
        return Some(InstantAction::Scroll {
            direction: last.direction,
            amount: (last.amount / 2).max(1),
        });
    }

    // Same-step repeat: requires a recent scroll within the 15s window.
    if matches!(
        lower,
        "继续滚"
            | "继续滑"
            | "再滚"
            | "再滑"
            | "再来"
            | "再来一次"
            | "再滚一次"
            | "再滑一次"
            | "again"
            | "once more"
            | "one more time"
            | "keep scrolling"
            | "keep going"
            | "scroll more"
            | "more"
    ) {
        let last = recent?;
        return Some(InstantAction::Scroll {
            direction: last.direction,
            amount: last.amount,
        });
    }

    None
}

pub(super) fn parse_scroll(lower: &str) -> Option<InstantAction> {
    // Strip optional leading "再" / "稍微" modifier for explicit-direction scroll.
    let (body, default_override) = if let Some(rest) = lower.strip_prefix("稍微") {
        (rest.trim_start(), Some(SCROLL_LITTLE))
    } else if let Some(rest) = lower.strip_prefix("再稍微") {
        (rest.trim_start(), Some(SCROLL_LITTLE))
    } else if let Some(rest) = lower.strip_prefix('再') {
        (rest.trim_start(), None)
    } else {
        (lower, None)
    };

    // Exact page shorthands.
    match body {
        "下一页" | "下翻一页" | "往下翻一页" | "向下翻一页" | "翻下一页" | "下翻" | "page down"
        | "pagedown" => {
            return Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: SCROLL_PAGE,
            });
        }
        "上一页" | "上翻一页" | "往上翻一页" | "向上翻一页" | "翻上一页" | "上翻" | "page up"
        | "pageup" => {
            return Some(InstantAction::Scroll {
                direction: ScrollDirection::Up,
                amount: SCROLL_PAGE,
            });
        }
        _ => {}
    }

    let down_prefixes = [
        "往下滚动",
        "向下滚动",
        "往下滑动",
        "向下滑动",
        "往下滚",
        "向下滚",
        "往下滑",
        "向下滑",
        "往下翻",
        "向下翻",
        "滚下去",
        "滑下去",
        "下滚",
        "下滑",
        "scroll down",
    ];
    let up_prefixes = [
        "往上滚动",
        "向上滚动",
        "往上滑动",
        "向上滑动",
        "往上滚",
        "向上滚",
        "往上滑",
        "向上滑",
        "往上翻",
        "向上翻",
        "滚上去",
        "滑上去",
        "上滚",
        "上滑",
        "scroll up",
    ];

    let (direction, rest) = if let Some(rest) = strip_any_prefix(body, &down_prefixes) {
        (ScrollDirection::Down, rest)
    } else {
        let rest = strip_any_prefix(body, &up_prefixes)?;
        (ScrollDirection::Up, rest)
    };

    let rest = rest.trim();
    let amount = if rest.is_empty() {
        default_override.unwrap_or(SCROLL_DEFAULT)
    } else {
        parse_scroll_amount(rest)?
    };

    Some(InstantAction::Scroll { direction, amount })
}

fn parse_scroll_amount(rest: &str) -> Option<i64> {
    match rest {
        "一点" | "一点点" | "一点儿" | "点" | "少一点" | "a little" | "a bit" | "slightly" => {
            Some(SCROLL_LITTLE)
        }
        "半页" | "half page" | "half a page" => Some(SCROLL_HALF_PAGE),
        "多一点" | "多点" | "多一些" | "大幅" | "很多" | "一些" | "a lot" | "more" | "far" => {
            Some(SCROLL_MORE)
        }
        "一页" | "一整页" | "1页" | "a page" | "one page" | "page" => Some(SCROLL_PAGE),
        other => {
            let trimmed = other
                .trim_start_matches("by ")
                .trim_end_matches(" lines")
                .trim_end_matches(" line")
                .trim_end_matches(" ticks")
                .trim_end_matches(" tick")
                .trim_end_matches(" clicks")
                .trim_end_matches(" click")
                .trim_end_matches('行')
                .trim_end_matches('格')
                .trim_end_matches('下')
                .trim_end_matches('次')
                .trim();
            if let Ok(n) = trimmed.parse::<i64>() {
                if n > 0 {
                    return Some(n.clamp(1, 12));
                }
            }
            let zh_n = match trimmed {
                "一" => Some(1),
                "二" | "两" => Some(2),
                "三" => Some(3),
                "四" => Some(4),
                "五" => Some(5),
                "六" => Some(6),
                "七" => Some(7),
                "八" => Some(8),
                "九" => Some(9),
                "十" => Some(10),
                _ => None,
            }?;
            Some(zh_n)
        }
    }
}
