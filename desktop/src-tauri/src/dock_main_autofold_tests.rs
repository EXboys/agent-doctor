use super::*;

fn external() -> Context {
    Context {
        visible: true,
        ..Context::default()
    }
}

fn opened() -> (AutoFold, Instant, Instant) {
    let now = Instant::now();
    let mut s = AutoFold::default();
    s.open(true, Some((8.0, 40.0)), now);
    (s, now, now + GRACE)
}

fn blur(s: &mut AutoFold, now: Instant, c: Context) -> bool {
    match s.blurred(now) {
        Some(ticket) => s.decide(ticket, now + DEBOUNCE, c),
        None => false,
    }
}

#[test]
fn only_capsule_opens_enable_auto_fold() {
    let (mut s, now, later) = opened();
    assert!(blur(&mut AutoFold::default(), later, external()) == false);
    assert!(blur(&mut s, later, external()));
    s.open(false, Some((8.0, 40.0)), now);
    assert!(!blur(&mut s, later, external()));
}

#[test]
fn closing_or_other_open_cancels_pending_fold() {
    let (mut s, _, later) = opened();
    let ticket = s.blurred(later).unwrap();
    s.disarm();
    assert!(!s.decide(ticket, later, external()));
    s.open(true, None, later);
    let end = later + GRACE;
    let old = s.blurred(end).unwrap();
    s.open(true, None, end);
    assert!(!s.decide(old, end + GRACE, external()));
    let current = s.blurred(end + GRACE).unwrap();
    s.open(false, None, end + GRACE);
    assert!(!s.decide(current, end + GRACE, external()));
}

#[test]
fn grace_ignores_initial_blur_and_accepts_layout_adjustments() {
    let (mut s, now, later) = opened();
    let early = now + Duration::from_millis(100);
    assert_eq!(s.blurred(early), None);
    s.moved((100.0, 40.0), early, true);
    assert!(s.armed);
    s.moved((100.0, 40.0), later, true);
    assert!(s.armed);
    assert!(blur(&mut s, later, external()));
}

#[test]
fn dragging_disarms_but_jitter_does_not() {
    let (mut s, _, later) = opened();
    s.moved((24.0, 24.0), later, true);
    assert!(s.armed && !s.dragged_away);
    s.moved((200.0, 200.0), later, false);
    assert!(s.armed);
    s.moved((24.1, 40.0), later, true);
    assert!(!s.armed && s.dragged_away);
    assert!(!blur(&mut s, later, external()));

    s.open(true, Some((8.0, 40.0)), later);
    let end = later + GRACE;
    s.moved((8.0, 57.0), end, true);
    assert!(!s.armed && s.dragged_away);
}

#[test]
fn programmatic_layout_keeps_auto_fold() {
    let (mut s, _, later) = opened();
    s.relocated((60.0, 50.0), later);
    s.moved((60.0, 50.0), later + GRACE, true);
    assert!(s.armed);
    s.moved((100.0, 50.0), later + GRACE, true);
    assert!(s.dragged_away);
    s.relocated((60.0, 50.0), later + GRACE);
    assert!(!s.armed);
}

#[test]
fn other_windows_and_native_modals_keep_toolbox_open() {
    let (mut s, _, later) = opened();
    assert!(!blur(
        &mut s,
        later,
        Context {
            sibling_focused: true,
            ..external()
        }
    ));
    assert!(s.internal_transfer);
    assert!(!blur(
        &mut s,
        later,
        Context {
            app_active: true,
            ..external()
        }
    ));
    assert!(s.armed);
    assert!(blur(&mut s, later, external()));
}

#[test]
fn form_hold_keeps_toolbox_open_until_released() {
    let (mut s, _, later) = opened();
    s.held = true;
    assert!(!blur(&mut s, later, external()));
    assert!(s.armed);
    s.held = false;
    assert!(blur(&mut s, later, external()));
}

#[test]
fn refocus_cancels_debounce_and_old_tickets() {
    let (mut s, _, later) = opened();
    let first = s.blurred(later).unwrap();
    s.focused();
    assert!(!s.decide(first, later, external()));
    let second = s.blurred(later).unwrap();
    let third = s.blurred(later).unwrap();
    assert!(!s.decide(second, later, external()));
    assert!(s.decide(third, later, external()));
}

#[test]
fn hidden_focused_or_folding_window_does_not_fold() {
    let (mut s, _, later) = opened();
    assert!(!blur(
        &mut s,
        later,
        Context {
            visible: false,
            ..external()
        }
    ));
    assert!(!blur(
        &mut s,
        later,
        Context {
            focused: true,
            ..external()
        }
    ));
    assert!(!blur(
        &mut s,
        later,
        Context {
            folding: true,
            ..external()
        }
    ));
}
