use super::*;

fn screen(x: f64) -> WorkArea {
    WorkArea {
        x,
        y: 0.0,
        w: 1440.0,
        h: 900.0,
    }
}

#[test]
fn default_size_adapts_to_the_monitor_work_area() {
    for (work_w, work_h, expected) in [
        (1280.0, 760.0, (1200.0, 728.0)),
        (1470.0, 880.0, (1200.0, 800.0)),
        (1700.0, 1000.0, (1275.0, 840.0)),
        (2560.0, 1400.0, (1400.0, 920.0)),
        (3840.0, 2160.0, (1400.0, 920.0)),
        (1024.0, 700.0, (992.0, 668.0)),
        (700.0, 450.0, (720.0, 480.0)),
    ] {
        assert_eq!(
            half_screen_size(work_w, work_h),
            expected,
            "work area {work_w}x{work_h}"
        );
    }
}

fn restored(raw: &str, monitors: &[WorkArea]) -> SavedAskPlace {
    resolve_saved_place(serde_json::from_str(raw).unwrap(), monitors)
}

#[test]
fn legacy_default_size_upgrades_on_its_original_monitor() {
    let monitors = [
        screen(0.0),
        WorkArea {
            x: 1440.0,
            y: 25.0,
            w: 2560.0,
            h: 1400.0,
        },
    ];
    for (w, h) in [(980.0, 640.0), (972.0, 648.0), (988.0, 632.0)] {
        let raw = serde_json::json!({"x": 3000.0, "y": 90.0, "w": w, "h": h}).to_string();
        let result = restored(&raw, &monitors);
        assert_eq!(result.adaptive, Some(true));
        assert_eq!((result.place.w, result.place.h), (1400.0, 920.0));
        assert_eq!(result.place.x, 4000.0 - 16.0 - 1400.0);
        assert_eq!(result.place.y, 90.0);
    }
}

#[test]
fn custom_saved_sizes_are_preserved() {
    let large = WorkArea {
        x: 0.0,
        y: 0.0,
        w: 2560.0,
        h: 1400.0,
    };
    for raw in [
        r#"{"x":100.0,"y":90.0,"w":1000.0,"h":700.0}"#,
        r#"{"x":100.0,"y":90.0,"w":989.0,"h":640.0}"#,
        r#"{"x":100.0,"y":90.0,"w":980.0,"h":649.0}"#,
        r#"{"x":100.0,"y":90.0,"w":980.0,"h":640.0,"adaptive":false}"#,
    ] {
        let result = restored(raw, &[large]);
        let saved: SavedAskPlace = serde_json::from_str(raw).unwrap();
        assert_eq!(result.place, saved.place);
        assert_eq!(result.adaptive, Some(false));
    }
}

#[test]
fn adaptive_saved_size_follows_the_screen_after_restart() {
    let place = AskPlace {
        x: 100.0,
        y: 40.0,
        w: 1400.0,
        h: 920.0,
    };
    let raw = serde_json::to_string(&SavedAskPlace {
        place,
        adaptive: Some(true),
    })
    .unwrap();
    let small = WorkArea {
        x: 0.0,
        y: 0.0,
        w: 1280.0,
        h: 760.0,
    };
    let result = restored(&raw, &[small]);
    assert_eq!((result.place.w, result.place.h), (1200.0, 728.0));
    assert_eq!((result.place.x, result.place.y), (64.0, 16.0));
    let again = resolve_saved_place(result, &[screen(0.0)]);
    assert_eq!((again.place.w, again.place.h), (1200.0, 800.0));
}

#[test]
fn default_placement_stays_inside_an_offset_work_area() {
    let work = WorkArea {
        x: -1280.0,
        y: 25.0,
        w: 1280.0,
        h: 760.0,
    };
    let (w, h) = default_ask_size(work.w, work.h);
    assert_eq!(half_screen_origin(work, w, h), (-1216.0, 41.0));
}

#[test]
fn a_place_on_a_missing_screen_comes_back_to_the_remaining_one() {
    let saved = AskPlace {
        x: 1600.0,
        y: 40.0,
        w: 800.0,
        h: 600.0,
    };
    let place = clamp_ask_place(saved, &[screen(0.0)]);
    assert!(place.x >= 0.0);
    assert!(place.x + place.w <= 1440.0);
    assert!(place.y >= 0.0);
}

#[test]
fn a_place_still_on_the_second_screen_stays_there() {
    let saved = AskPlace {
        x: 1500.0,
        y: 40.0,
        w: 800.0,
        h: 600.0,
    };
    let place = clamp_ask_place(saved, &[screen(0.0), screen(1440.0)]);
    assert!((place.x - 1500.0).abs() < 1.0);
    assert!((place.w - 800.0).abs() < 1.0);
}

#[test]
fn saved_adaptive_window_refits_beside_both_dock_sides_after_restart() {
    use crate::dock_anchor::ask::ask_bounds_beside_dock_for_test;
    use crate::dock_anchor::Rect;

    for (width, height, expected) in [
        (1280.0, 760.0, (1178.0, 728.0)),
        (1470.0, 880.0, (1200.0, 800.0)),
        (2560.0, 1400.0, (1400.0, 920.0)),
    ] {
        let work = WorkArea {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
        };
        let saved = restored(
            r#"{"x":16.0,"y":16.0,"w":1200.0,"h":800.0,"adaptive":true}"#,
            &[work],
        );
        assert_eq!(saved.adaptive, Some(true));

        for dock_x in [10.0, width - 82.0] {
            let dock = Rect {
                x: dock_x,
                y: 100.0,
                w: 72.0,
                h: 320.0,
            };
            let (left, right, x, size) = ask_bounds_beside_dock_for_test(
                dock,
                Rect {
                    x: work.x,
                    y: work.y,
                    w: work.w,
                    h: work.h,
                },
            );
            assert_eq!(size, expected);
            assert!(x >= left && x + size.0 <= right);
            if dock_x == 10.0 {
                assert!(x >= dock.x + dock.w - 8.0 + 12.0);
            } else {
                assert!(x + size.0 <= dock.x + 8.0 - 12.0);
            }

            // The narrowed window remains adaptive across another restart.
            let narrowed = serde_json::to_string(&SavedAskPlace {
                place: AskPlace {
                    x,
                    y: 16.0,
                    w: size.0,
                    h: size.1,
                },
                adaptive: saved.adaptive,
            })
            .unwrap();
            let again = restored(&narrowed, &[work]);
            assert_eq!(again.adaptive, Some(true));
            assert_eq!(
                (again.place.w, again.place.h),
                default_ask_size(width, height)
            );
        }
    }
}
