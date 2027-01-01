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
        // Restored rectangles are clamped to the work area itself, not inset by 16px.
        assert_eq!(result.place.x, 4000.0 - 1400.0);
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
        physical: None,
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
    assert_eq!((result.place.x, result.place.y), (80.0, 32.0));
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
                physical: None,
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

#[test]
fn edge_snapped_restore_is_not_pushed_inward() {
    let monitors = [screen(0.0)];
    // Flush with the left/top edges.
    let place = clamp_ask_place(
        AskPlace {
            x: 0.0,
            y: 0.0,
            w: 900.0,
            h: 600.0,
        },
        &monitors,
    );
    assert_eq!(
        place,
        AskPlace {
            x: 0.0,
            y: 0.0,
            w: 900.0,
            h: 600.0
        }
    );
    // Flush with the right/bottom edges.
    let place = clamp_ask_place(
        AskPlace {
            x: 540.0,
            y: 300.0,
            w: 900.0,
            h: 600.0,
        },
        &monitors,
    );
    assert_eq!(
        place,
        AskPlace {
            x: 540.0,
            y: 300.0,
            w: 900.0,
            h: 600.0
        }
    );
    // A window as tall as the work area keeps its full height.
    let place = clamp_ask_place(
        AskPlace {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 900.0,
        },
        &monitors,
    );
    assert_eq!(
        place,
        AskPlace {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 900.0
        }
    );
}

#[test]
fn out_of_bounds_restore_is_clamped_to_the_work_area_edge() {
    let monitors = [WorkArea {
        x: 0.0,
        y: 25.0,
        w: 1440.0,
        h: 875.0,
    }];
    // Hanging off the bottom-right, but still overlapping the screen.
    let place = clamp_ask_place(
        AskPlace {
            x: 1000.0,
            y: 700.0,
            w: 900.0,
            h: 600.0,
        },
        &monitors,
    );
    assert_eq!(
        place,
        AskPlace {
            x: 540.0,
            y: 300.0,
            w: 900.0,
            h: 600.0
        }
    );
    // Above the work area (under the menu bar / off the top).
    let place = clamp_ask_place(
        AskPlace {
            x: -300.0,
            y: -200.0,
            w: 900.0,
            h: 600.0,
        },
        &monitors,
    );
    assert_eq!(place.y, 25.0);
    assert!(place.x >= 0.0);
    // Larger than the work area: shrunk to the work area, flush with it.
    let place = clamp_ask_place(
        AskPlace {
            x: 10.0,
            y: 30.0,
            w: 2000.0,
            h: 1500.0,
        },
        &monitors,
    );
    assert_eq!(
        place,
        AskPlace {
            x: 0.0,
            y: 25.0,
            w: 1440.0,
            h: 875.0
        }
    );
}

#[test]
fn first_time_default_placement_keeps_its_margin() {
    let work = screen(0.0);
    let (w, h) = half_screen_size(work.w, work.h);
    let (x, y) = half_screen_origin(work, w, h);
    assert_eq!(x, work.w - ASK_MARGIN - w);
    assert_eq!(y, ASK_MARGIN);
}

fn monitor(scale: f64) -> MonitorInfo {
    MonitorInfo {
        name: Some("DISPLAY1".into()),
        scale,
        phys_x: 0,
        phys_y: 0,
        work_phys: (0, 0, (1440.0 * scale) as u32, (860.0 * scale) as u32),
        work: WorkArea {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 860.0,
        },
    }
}

fn saved_with_physical() -> SavedAskPlace {
    serde_json::from_str(
        r#"{"x":100.0,"y":40.0,"w":1000.0,"h":700.0,"adaptive":false,
            "physical":{"x":125,"y":50,"w":1250,"h":875,"scale":1.25,
            "monitor":"DISPLAY1","monitor_x":0,"monitor_y":0}}"#,
    )
    .unwrap()
}

#[test]
fn old_json_without_physical_geometry_still_loads() {
    for raw in [
        r#"{"x":100.0,"y":90.0,"w":1000.0,"h":700.0}"#,
        r#"{"x":100.0,"y":90.0,"w":1000.0,"h":700.0,"adaptive":false}"#,
    ] {
        let saved: SavedAskPlace = serde_json::from_str(raw).unwrap();
        assert_eq!(saved.physical, None);
        let monitors = [monitor(1.25)];
        let areas: Vec<WorkArea> = monitors.iter().map(|m| m.work).collect();
        let restored = resolve_saved_place(saved.clone(), &areas);
        assert_eq!(restored.place, saved.place);
        assert_eq!(physical_restore(&saved, &restored, &monitors), None);
    }
}

#[test]
fn physical_geometry_round_trips_and_restores_on_same_monitor_and_scale() {
    let saved = saved_with_physical();
    let raw = serde_json::to_string(&saved).unwrap();
    let again: SavedAskPlace = serde_json::from_str(&raw).unwrap();
    assert_eq!(again, saved);
    let physical = saved.physical.clone().unwrap();
    assert_eq!(
        (physical.x, physical.y, physical.w, physical.h),
        (125, 50, 1250, 875)
    );

    let monitors = [monitor(1.25)];
    let areas: Vec<WorkArea> = monitors.iter().map(|m| m.work).collect();
    let restored = resolve_saved_place(saved.clone(), &areas);
    assert_eq!(
        physical_restore(&saved, &restored, &monitors),
        Some(physical)
    );
}

#[test]
fn scale_change_falls_back_to_logical_pixels() {
    let saved = saved_with_physical();
    let monitors = [monitor(1.5)];
    let areas: Vec<WorkArea> = monitors.iter().map(|m| m.work).collect();
    let restored = resolve_saved_place(saved.clone(), &areas);
    assert_eq!(physical_restore(&saved, &restored, &monitors), None);
    assert_eq!(restored.place, saved.place);
}

#[test]
fn other_monitor_or_clamped_restore_falls_back_to_logical_pixels() {
    let saved = saved_with_physical();
    let mut moved = monitor(1.25);
    moved.phys_x = 1920;
    moved.name = Some("DISPLAY2".into());
    let restored = resolve_saved_place(saved.clone(), &[moved.work]);
    assert_eq!(physical_restore(&saved, &restored, &[moved]), None);

    // The logical restore moved the window (screen shrank): physical is stale.
    let mut restored = resolve_saved_place(saved.clone(), &[screen(0.0)]);
    restored.place.x += 30.0;
    assert_eq!(physical_restore(&saved, &restored, &[monitor(1.25)]), None);
}

#[test]
fn physical_clamp_keeps_edge_positions_and_pulls_back_overflow() {
    let work = (0, 0, 1920, 1040);
    let base = PhysicalAskPlace {
        x: 0,
        y: 0,
        w: 1000,
        h: 700,
        scale: 1.5,
        monitor: None,
        monitor_x: 0,
        monitor_y: 0,
    };
    assert_eq!(clamp_physical(base.clone(), work), base);
    let overflow = PhysicalAskPlace {
        x: 1500,
        y: 900,
        ..base.clone()
    };
    let clamped = clamp_physical(overflow, work);
    assert_eq!((clamped.x, clamped.y), (920, 340));
}
