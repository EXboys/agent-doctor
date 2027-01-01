use super::execute::{instant_allowed_in_mode, instant_hits_safety_gate};
use super::*;
use agent_doctor_core::computer_prefs::ComputerMode;

fn now() -> Instant {
    Instant::now()
}

#[test]
fn matches_scroll_variants_cn_and_en() {
    let t = now();
    assert_eq!(
        parse_instant("往下滚", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: SCROLL_DEFAULT,
        })
    );
    assert_eq!(
        parse_instant("请帮我向下滑一点。", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: SCROLL_LITTLE,
        })
    );
    assert_eq!(
        parse_instant("往上滚半页", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Up,
            amount: SCROLL_HALF_PAGE,
        })
    );
    assert_eq!(
        parse_instant("下一页", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: SCROLL_PAGE,
        })
    );
    assert_eq!(
        parse_instant("scroll up 6 lines", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Up,
            amount: 6,
        })
    );
    assert_eq!(
        parse_instant("scroll down 99", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: 12,
        })
    );
    assert_eq!(
        parse_instant("稍微往上滚一下", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Up,
            amount: SCROLL_LITTLE,
        })
    );
}

#[test]
fn repeat_scroll_respects_window_and_half_step() {
    let t = now();
    let recent = Some(LastScroll {
        direction: ScrollDirection::Down,
        amount: 8,
        at: t - Duration::from_secs(3),
    });
    assert_eq!(
        parse_instant("再多滚一点", recent, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: 4,
        })
    );
    assert_eq!(
        parse_instant("继续滚", recent, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: 8,
        })
    );
    assert_eq!(
        parse_instant("a bit more", recent, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: 4,
        })
    );

    let expired = Some(LastScroll {
        direction: ScrollDirection::Down,
        amount: 8,
        at: t - Duration::from_secs(20),
    });
    assert_eq!(parse_instant("再多滚一点", expired, t), None);
    assert_eq!(parse_instant("again", None, t), None);
    assert_eq!(
        parse_instant("再翻一页", None, t),
        Some(InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: SCROLL_PAGE,
        })
    );
}

#[test]
fn matches_tabs_zoom_and_shortcuts() {
    let t = now();
    assert!(matches!(
        parse_instant("下一个标签页", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "control+tab"
    ));
    assert!(matches!(
        parse_instant("prev tab", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "control+shift+tab"
    ));
    assert!(matches!(
        parse_instant("放大一点", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "command+="
    ));
    assert!(matches!(
        parse_instant("zoom out", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "command+-"
    ));
    assert!(matches!(
        parse_instant("重置缩放", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "command+0"
    ));
    assert!(matches!(
        parse_instant("撤销", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "command+z"
    ));
    assert!(matches!(
        parse_instant("按 cmd+f", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "command+f"
    ));
    assert!(matches!(
        parse_instant("按回车", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "enter"
    ));
    assert!(matches!(
        parse_instant("打开新标签页", None, t),
        Some(InstantAction::Press { ref key, .. }) if key == "command+t"
    ));
}

#[test]
fn matches_open_app_and_rejects_files_or_tasks() {
    let t = now();
    assert_eq!(
        parse_instant("打开微信", None, t),
        Some(InstantAction::Open {
            app: "微信".to_string()
        })
    );
    assert_eq!(
        parse_instant("请帮我切到 VS Code", None, t),
        Some(InstantAction::Open {
            app: "VS Code".to_string()
        })
    );
    assert_eq!(
        parse_instant("open Google Chrome", None, t),
        Some(InstantAction::Open {
            app: "Google Chrome".to_string()
        })
    );
    assert_eq!(
        parse_instant("打开飞书软件", None, t),
        Some(InstantAction::Open {
            app: "飞书".to_string()
        })
    );

    for rejected in [
        "打开 README.md",
        "打开 Cargo.toml",
        "打开这个文件",
        "打开文件夹",
        "打开设置里的网络",
        "打开微信发个消息",
        "打开微信并找张三",
        "打开 https://example.com",
        "open Chrome and search cats",
        "open ~/Documents",
        "打开微信，然后点设置",
        "怎么放大页面？",
        "往下滚\n然后点确认",
    ] {
        assert_eq!(
            parse_instant(rejected, None, t),
            None,
            "should fall through to LLM: {rejected}"
        );
    }
}

#[test]
fn matches_click_cursor_and_type_with_guards() {
    let t = now();
    assert_eq!(
        parse_instant("点一下", None, t),
        Some(InstantAction::ClickCursor)
    );
    assert_eq!(
        parse_instant("click", None, t),
        Some(InstantAction::ClickCursor)
    );
    assert_eq!(
        parse_instant("输入 你好世界", None, t),
        Some(InstantAction::Type {
            text: "你好世界".into()
        })
    );
    assert_eq!(
        parse_instant("type \"hello, world\"", None, t),
        Some(InstantAction::Type {
            text: "hello, world".into()
        })
    );
    assert_eq!(parse_instant("输入密码", None, t), None);
    assert_eq!(parse_instant("输入 rm -rf /tmp/x", None, t), None);
    assert_eq!(parse_instant("输入 hi 然后按回车", None, t), None);
}

#[test]
fn blocks_destructive_chords() {
    let t = now();
    for dangerous in [
        "按 cmd+q",
        "press command+q",
        "按 cmd+w",
        "press ctrl+w",
        "按 cmd+backspace",
        "press command+delete",
        "按 command+enter",
        "press ctrl+enter",
    ] {
        assert_eq!(
            parse_instant(dangerous, None, t),
            None,
            "should block destructive chord: {dangerous}"
        );
    }
}

#[test]
fn instant_safety_gate_defers_risky_context_to_confirmation() {
    let enter = InstantAction::Press {
        key: "return".into(),
        zh_done: "已按回车。".into(),
        en_done: "Pressed Return.".into(),
    };
    assert!(instant_hits_safety_gate(&enter, Some("微信")));
    assert!(!instant_hits_safety_gate(&enter, Some("Notes")));

    let scroll = InstantAction::Scroll {
        direction: ScrollDirection::Down,
        amount: 4,
    };
    assert!(!instant_hits_safety_gate(&scroll, Some("微信")));
}

#[test]
fn background_mode_allows_only_open_app_instant_action() {
    let open = InstantAction::Open {
        app: "计算器".into(),
    };
    let scroll = InstantAction::Scroll {
        direction: ScrollDirection::Down,
        amount: 4,
    };
    let click = InstantAction::ClickCursor;
    let press = InstantAction::Press {
        key: "return".into(),
        zh_done: "已按回车。".into(),
        en_done: "Pressed Return.".into(),
    };
    let typed = InstantAction::Type {
        text: "hello".into(),
    };

    assert!(instant_allowed_in_mode(ComputerMode::Background, &open));
    assert!(!instant_allowed_in_mode(ComputerMode::Background, &scroll));
    assert!(!instant_allowed_in_mode(ComputerMode::Background, &click));
    assert!(!instant_allowed_in_mode(ComputerMode::Background, &press));
    assert!(!instant_allowed_in_mode(ComputerMode::Background, &typed));

    assert!(!instant_allowed_in_mode(ComputerMode::Guide, &open));
    assert!(instant_allowed_in_mode(ComputerMode::Drive, &scroll));
    assert!(instant_allowed_in_mode(ComputerMode::DryRun, &open));
}
