use super::*;

fn work() -> Rect {
    Rect {
        x: 0.0,
        y: 25.0,
        w: 1440.0,
        h: 875.0,
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

#[test]
fn left_dock_opens_toolbox_on_its_right() {
    let dock = rect(10.0, 280.0, 72.0, 320.0);
    let (x, y, left) = anchor_toolbox_beside_dock(dock, 420.0, 800.0, work());
    assert!(left);
    assert_eq!(x, 10.0 + 72.0 + ANCHOR_GAP);
    // Vertically centered within the screen work area.
    assert_eq!(y, 25.0 + (875.0 - 800.0) * 0.5);
}

#[test]
fn right_dock_opens_toolbox_on_its_left() {
    let dock = rect(1440.0 - 72.0 - 10.0, 300.0, 72.0, 300.0);
    let (x, _, left) = anchor_toolbox_beside_dock(dock, 420.0, 640.0, work());
    assert!(!left);
    assert_eq!(x, dock.x - ANCHOR_GAP - 420.0);
}

#[test]
fn short_toolbox_centers_vertically_in_work_area() {
    let expected_y = 25.0 + (875.0 - 520.0) * 0.5;
    for dock_y in [40.0, 360.0, 680.0] {
        let (_, y, _) =
            anchor_toolbox_beside_dock(rect(10.0, dock_y, 72.0, 200.0), 420.0, 520.0, work());
        assert_eq!(y, expected_y);
    }
}

#[test]
fn narrow_work_area_clamps_horizontally() {
    let work = rect(100.0, 0.0, 500.0, 700.0);
    let dock = rect(100.0 + 500.0 - 82.0, 100.0, 72.0, 240.0);
    let (x, _, left) = anchor_toolbox_beside_dock(dock, 460.0, 600.0, work);
    assert!(!left);
    assert_eq!(x, 100.0 + ANCHOR_GAP);
}

#[test]
fn adaptive_ask_fits_beside_dock_on_both_sides() {
    for (width, height) in [
        (1280.0, 760.0),
        (1470.0, 880.0),
        (1700.0, 1000.0),
        (2560.0, 1400.0),
    ] {
        for origin in [0.0, -width] {
            let work = rect(origin, 25.0, width, height);
            for (index, dock_x) in [origin + 10.0, origin + width - 82.0]
                .into_iter()
                .enumerate()
            {
                let dock = rect(dock_x, 280.0, 72.0, 320.0);
                let (left, right, on_left) = ask_bounds_beside_dock(dock, work);
                assert_eq!(on_left, index == 0);
                let (w, h) =
                    crate::ask_place::default_ask_size_beside_dock(width, height, right - left);
                let x = anchor_ask_beside_dock(dock, w, work);
                let (_, y, _) = anchor_toolbox_beside_dock(dock, w, h, work);

                if on_left {
                    let visible_right = dock.x + dock.w - CAPSULE_INSET;
                    assert!(x >= visible_right + ANCHOR_GAP);
                    assert_eq!(x - visible_right, 12.0);
                    assert!(x + w <= work.x + work.w - 16.0);
                } else {
                    let visible_left = dock.x + CAPSULE_INSET;
                    assert!(x + w <= visible_left - ANCHOR_GAP);
                    assert_eq!(visible_left - (x + w), 12.0);
                    assert!(x >= work.x + 16.0);
                }
                if width == 1280.0 {
                    assert_eq!((w, h), (1178.0, 728.0));
                    if on_left {
                        assert_eq!(x + w, origin + 1264.0);
                    } else {
                        assert_eq!(x, origin + 16.0);
                    }
                } else {
                    assert!(w >= 1200.0 && h >= 800.0);
                    assert_eq!((w, h), crate::ask_place::default_ask_size(width, height));
                }
                assert!(y >= work.y && y + h <= work.y + work.h);
            }
        }
    }
}

#[test]
fn first_open_toolbox_uses_docked_height_inside_work_area() {
    for work_h in [600.0, 720.0, 760.0, 912.0, 1080.0, 1400.0] {
        for origin_y in [0.0, 25.0, -900.0] {
            let work = rect(0.0, origin_y, 1440.0, work_h);
            let height = crate::windows::docked_outer_height(work.h);
            #[cfg(not(target_os = "windows"))]
            assert_eq!(height, (work_h - 32.0).max(480.0));

            for dock_x in [10.0, 1440.0 - 82.0] {
                let dock = rect(dock_x, origin_y + 100.0, 72.0, 200.0);
                let (_, y, _) = anchor_toolbox_beside_dock(dock, 420.0, height, work);
                assert!(y >= work.y, "toolbox starts above the work area");
                assert!(
                    y + height <= work.y + work.h,
                    "toolbox extends below the work area: height {work_h}"
                );
                let top_gap = y - work.y;
                let bottom_gap = work.y + work.h - (y + height);
                assert!((top_gap - bottom_gap).abs() < f64::EPSILON * 1000.0);
                #[cfg(not(target_os = "windows"))]
                if work_h >= 512.0 {
                    assert_eq!(top_gap, 16.0);
                }
            }
        }
    }
}

#[test]
fn full_height_toolbox_fits_inside_work_area() {
    let work = rect(0.0, 25.0, 1440.0, 600.0);
    let dock = rect(10.0, 125.0, 72.0, 200.0);
    let (_, y, _) = anchor_toolbox_beside_dock(dock, 420.0, work.h, work);
    assert_eq!(y, work.y);
    assert_eq!(y + work.h, work.y + work.h);
}
