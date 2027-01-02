use super::{
    chrome_if_enabled, clamp_chip_to_work, format_chip_place, parse_chip_place, peek_height,
    pending_opens_card, windows_chip_origin, windows_status_chrome, windows_status_frame, Chrome,
    IslandHost, IslandPending, WorkRect,
};

#[test]
fn a_poisoned_lock_still_returns_the_bar_state() {
    let host = std::sync::Arc::new(IslandHost::default());
    let worker = std::sync::Arc::clone(&host);
    let panicked = std::thread::spawn(move || {
        let mut guard = worker.lock();
        guard.enabled = false;
        panic!("poison the island lock");
    })
    .join();
    assert!(panicked.is_err());
    assert!(!host.lock().enabled);
}
#[cfg(not(windows))]
use super::{island_chrome, island_frame, TopAnchor};

#[test]
fn an_allow_request_stays_on_the_chip() {
    let allow = IslandPending {
        kind: "choice".into(),
        request_id: "1".into(),
        session_id: "s".into(),
        title: "要你确认".into(),
        detail: "改文件".into(),
        input_json: String::new(),
        tool: "Edit".into(),
    };
    assert!(!pending_opens_card(Some(&allow)));
    let question = IslandPending {
        kind: "line".into(),
        ..allow
    };
    assert!(pending_opens_card(Some(&question)));
    assert!(!pending_opens_card(None));
}

#[test]
fn one_conversation_does_not_leave_a_tall_gap() {
    let one = peek_height(1, false);
    let many = peek_height(6, false);
    assert!(one < 220.0);
    assert!(many > one);
    assert!(many <= 460.0);
}

#[cfg(not(windows))]
#[test]
fn a_screen_without_a_notch_sticks_to_the_top() {
    let anchor = TopAnchor {
        notch_x: 0.0,
        notch_w: 0.0,
        menu_h: 24.0,
        has_notch: false,
    };
    let (width, height, x, y, inset) =
        island_frame(Chrome::Pill, 0.0, 0.0, 1440.0, 200.0, Some(&anchor));
    assert_eq!(width, 156.0);
    assert_eq!(height, 24.0 - 8.0 + 28.0);
    assert_eq!(y, 0.0);
    assert_eq!(inset, 0.0);
    assert!((x - (1440.0 - 156.0) / 2.0).abs() < 0.1);

    let (_, card_h, _, card_y, card_inset) =
        island_frame(Chrome::Peek, 0.0, 0.0, 1440.0, 200.0, Some(&anchor));
    assert_eq!(card_y, 0.0);
    assert_eq!(card_h, 224.0);
    assert_eq!(card_inset, 24.0);
}

#[cfg(not(windows))]
#[test]
fn a_notch_still_fills_the_camera_housing() {
    let anchor = TopAnchor {
        notch_x: 656.0,
        notch_w: 200.0,
        menu_h: 37.0,
        has_notch: true,
    };
    let (width, height, x, y, inset) =
        island_frame(Chrome::Pill, 0.0, 0.0, 1512.0, 200.0, Some(&anchor));
    assert_eq!(width, 200.0);
    assert_eq!(x, 656.0);
    assert_eq!(y, 0.0);
    assert_eq!(inset, 0.0);
    assert!(height > 37.0);
}

#[cfg(not(windows))]
#[test]
fn an_idle_bar_hides_until_a_turn_is_running() {
    assert_eq!(
        island_chrome(false, false, false, false, false, true, false),
        Chrome::Hidden
    );
    assert_eq!(
        island_chrome(false, false, false, false, false, true, true),
        Chrome::Pill
    );
    assert_eq!(
        island_chrome(false, true, false, false, false, true, true),
        Chrome::Peek
    );
    assert_eq!(
        island_chrome(false, false, false, false, true, true, false),
        Chrome::Peek
    );
}

#[test]
fn turning_the_bar_off_hides_it() {
    assert_eq!(chrome_if_enabled(false, Chrome::Pill), Chrome::Hidden);
    assert_eq!(chrome_if_enabled(false, Chrome::Peek), Chrome::Hidden);
    assert_eq!(chrome_if_enabled(true, Chrome::Pill), Chrome::Pill);
}

#[cfg(not(windows))]
#[test]
fn the_island_stays_up_while_idle_when_hiding_is_off() {
    assert_eq!(
        island_chrome(false, false, false, false, false, false, false),
        Chrome::Pill
    );
    assert_eq!(
        island_chrome(true, false, false, false, false, false, false),
        Chrome::Peek
    );
}

#[cfg(not(windows))]
#[test]
fn a_question_opens_the_island_unless_typing() {
    assert_eq!(
        island_chrome(false, true, false, false, false, false, false),
        Chrome::Peek
    );
    assert_eq!(
        island_chrome(false, true, true, false, false, false, false),
        Chrome::Pill
    );
    assert_eq!(
        island_chrome(true, true, true, true, false, false, false),
        Chrome::Peek
    );
}

#[cfg(not(windows))]
#[test]
fn a_click_outside_folds_the_card() {
    assert_eq!(
        island_chrome(false, true, false, true, false, false, false),
        Chrome::Pill
    );
    assert_eq!(
        island_chrome(true, true, false, true, false, false, false),
        Chrome::Peek
    );
}

#[cfg(not(windows))]
#[test]
fn a_click_on_the_bar_opens_it_again() {
    assert_eq!(
        island_chrome(false, true, false, true, true, false, false),
        Chrome::Peek
    );
    assert_eq!(
        island_chrome(false, false, false, true, true, false, false),
        Chrome::Peek
    );
}

#[test]
fn windows_keeps_the_chip_while_the_conversation_is_in_front() {
    assert_eq!(
        windows_status_chrome(true, false, false, false, false, false, false, true),
        Chrome::Pill
    );
}

#[test]
fn windows_hides_the_chip_while_nothing_is_running() {
    assert_eq!(
        windows_status_chrome(false, false, false, false, false, false, true, false),
        Chrome::Hidden
    );
}

#[test]
fn windows_keeps_an_idle_chip_until_hiding_is_on() {
    assert_eq!(
        windows_status_chrome(false, false, false, false, false, false, false, false),
        Chrome::Pill
    );
}

#[test]
fn windows_shows_a_chip_when_the_conversation_is_covered() {
    assert_eq!(
        windows_status_chrome(false, false, false, false, false, false, false, true),
        Chrome::Pill
    );
}

#[test]
fn windows_opens_a_card_on_a_sticky_click() {
    assert_eq!(
        windows_status_chrome(false, false, false, false, false, true, false, true),
        Chrome::Peek
    );
    assert_eq!(
        windows_status_chrome(true, false, false, false, false, true, false, true),
        Chrome::Peek
    );
    // Nothing running: the click still opens the card.
    assert_eq!(
        windows_status_chrome(false, false, false, false, false, true, false, false),
        Chrome::Peek
    );
    assert_eq!(
        windows_status_chrome(true, false, false, false, false, true, true, false),
        Chrome::Peek
    );
}

#[test]
fn windows_opens_a_card_for_a_typed_question() {
    assert_eq!(
        windows_status_chrome(false, false, true, false, false, false, false, true),
        Chrome::Peek
    );
    // Allow/Deny stays on the conversation window; attention is false there.
    assert_eq!(
        windows_status_chrome(false, false, false, false, false, false, false, true),
        Chrome::Pill
    );
}

#[test]
fn windows_chip_sits_below_the_top_edge() {
    let (width, height, x, y, inset) =
        windows_status_frame(Chrome::Pill, 10.0, 40.0, 1280.0, 200.0);
    assert_eq!(width, 156.0);
    assert_eq!(height, 28.0);
    assert_eq!(y, 48.0);
    assert_eq!(inset, 0.0);
    assert!((x - (10.0 + (1280.0 - 156.0) / 2.0)).abs() < 0.1);

    let (_, card_h, _, card_y, card_inset) =
        windows_status_frame(Chrome::Peek, 10.0, 40.0, 1280.0, 200.0);
    assert_eq!(card_y, 48.0);
    assert_eq!(card_h, 200.0);
    assert_eq!(card_inset, 0.0);
}

fn sample_work() -> WorkRect {
    WorkRect {
        x: 10.0,
        y: 40.0,
        w: 1280.0,
        h: 800.0,
    }
}

#[test]
fn a_dragged_chip_keeps_its_spot() {
    let (x, y, drop_saved) = windows_chip_origin(
        None,
        Some((80.0, 700.0)),
        562.0,
        48.0,
        156.0,
        28.0,
        sample_work(),
    );
    assert_eq!((x, y), (80.0, 700.0));
    assert!(!drop_saved);
}

#[test]
fn a_chip_pulled_past_the_edge_slides_back_inside() {
    let (x, y) = clamp_chip_to_work(5000.0, -20.0, 156.0, 28.0, sample_work());
    assert_eq!(x, 10.0 + 1280.0 - 156.0);
    assert_eq!(y, 40.0);
}

#[test]
fn a_saved_spot_that_no_longer_fits_returns_to_the_top() {
    let (x, y, drop_saved) = windows_chip_origin(
        None,
        Some((4000.0, 4000.0)),
        562.0,
        48.0,
        156.0,
        28.0,
        sample_work(),
    );
    assert_eq!((x, y), (562.0, 48.0));
    assert!(drop_saved);
}

#[test]
fn an_open_card_near_the_edge_slides_inside_and_keeps_the_saved_spot() {
    let work = sample_work();
    let saved = Some((work.x + work.w - 156.0, work.y + work.h - 28.0));
    let card = windows_chip_origin(None, saved, 562.0, 48.0, 640.0, 400.0, work);
    assert_eq!(
        card,
        (work.x + work.w - 640.0, work.y + work.h - 400.0, false)
    );
    let chip = windows_chip_origin(None, saved, 562.0, 48.0, 156.0, 28.0, work);
    assert_eq!((Some((chip.0, chip.1)), chip.2), (saved, false));
}

#[test]
fn a_drag_in_progress_stays_inside_without_forgetting_the_saved_spot() {
    let (x, y, drop_saved) = windows_chip_origin(
        Some((9000.0, 100.0)),
        Some((80.0, 700.0)),
        562.0,
        48.0,
        156.0,
        28.0,
        sample_work(),
    );
    assert_eq!(x, 10.0 + 1280.0 - 156.0);
    assert_eq!(y, 100.0);
    assert!(!drop_saved);
}

#[test]
fn chip_spots_round_trip_through_the_saved_file() {
    let mut map = std::collections::HashMap::new();
    map.insert((0, 0), (120.5, 40.0));
    map.insert((1920, 0), (2000.0, 80.0));
    let parsed = parse_chip_place(&format_chip_place(&map));
    assert_eq!(parsed, map);
    let broken = parse_chip_place("nope\n1 2 3\n4 5 nan 6\n");
    assert!(broken.is_empty());
}

#[test]
fn rapid_refreshes_queue_only_one_ui_pass() {
    let mut inner = super::Inner::default();
    assert!(inner.request_apply());
    assert!(!inner.request_apply());
    assert!(!inner.request_focus());
    assert!(!inner.defer_ui(Box::new(|_| {})));

    // The UI pass starts. A refresh during `SetBounds` marks `dirty`
    // instead of posting another message on top of it.
    inner.ui_scheduled = false;
    inner.dirty = false;
    inner.pending_focus = false;
    inner.deferred_ui.clear();
    inner.applying = true;
    assert!(!inner.request_apply());
    assert!(!inner.request_focus());
    assert!(inner.dirty);
    assert!(inner.pending_focus);

    // Once the pass finishes, the next refresh posts again.
    inner.applying = false;
    inner.dirty = false;
    inner.pending_focus = false;
    assert!(inner.request_apply());
}

#[test]
fn chip_drags_coalesce_and_wait_out_an_active_resize() {
    let mut inner = super::Inner::default();
    assert!(inner.queue_place("island".into(), 100.0, 40.0, false));
    assert!(!inner.queue_place("island".into(), 140.0, 52.0, true));
    assert!(!inner.queue_place("island".into(), 160.0, 60.0, false));
    assert!(!inner.dirty);
    assert_eq!(
        inner.pending_place.get("island").copied(),
        Some((160.0, 60.0, true))
    );

    // While `flush_ui` is resizing, a drag never posts its own `SetWindowPos`.
    inner.pending_place.clear();
    inner.ui_scheduled = false;
    inner.applying = true;
    assert!(!inner.queue_place("island".into(), 200.0, 70.0, false));
    assert_eq!(
        inner.pending_place.get("island").copied(),
        Some((200.0, 70.0, false))
    );
}

#[test]
fn restore_requests_keep_both_pin_and_target_session() {
    let mut inner = super::Inner::default();
    assert!(inner.queue_restore(true, None));
    assert!(!inner.queue_restore(false, Some("s-42".into())));
    assert!(inner.dirty);
    assert_eq!(inner.pending_restore, Some((true, Some("s-42".into()))));
}
