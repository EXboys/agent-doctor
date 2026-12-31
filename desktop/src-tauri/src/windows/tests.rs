use super::boards::cluster_board_external_url;
use super::layout::{docked_inner_height, fit_main_inner_height};
use super::MAIN_WINDOW_MIN_HEIGHT;

#[test]
fn cluster_board_url_strips_hash_for_webview() {
    // Hash routes must not be in the load URL — WKWebView may 404 them as paths.
    let url = cluster_board_external_url("http://127.0.0.1:52415").unwrap();
    assert!(url.fragment().is_none());
    assert!(url.as_str().starts_with("http://127.0.0.1:52415"));
    let already = cluster_board_external_url("http://192.168.1.8:52415/#/downloads").unwrap();
    assert!(already.fragment().is_none());
    assert_eq!(already.host_str(), Some("192.168.1.8"));
    assert!(cluster_board_external_url("").is_err());
    assert!(cluster_board_external_url("ftp://127.0.0.1:52415").is_err());
}

#[test]
fn a_short_screen_still_gets_the_whole_work_area_alone() {
    // 150% on 1080p: the standalone home used to shrink to its content
    // here, then grow the moment Ask opened. Both paths share one height.
    let work_h = 688.0;
    let alone = docked_inner_height(work_h, 32.0, 480.0);
    let beside_ask = docked_inner_height(work_h, 28.0, 480.0);
    assert!(alone > MAIN_WINDOW_MIN_HEIGHT);
    assert_eq!(alone + 32.0, beside_ask + 28.0);
}

#[test]
fn design_height_cap_stops_at_800_unless_the_screen_is_shorter() {
    assert_eq!(fit_main_inner_height(1040.0, true), 800.0);
    assert_eq!(fit_main_inner_height(832.0, true), 800.0);
    // 150% on 1080p: logical work area is under the design height.
    assert_eq!(fit_main_inner_height(688.0, true), 656.0);
}

#[test]
fn docked_windows_share_one_outer_height() {
    let work_h = 1040.0;
    let main = docked_inner_height(work_h, 32.0, 480.0);
    let ask = docked_inner_height(work_h, 32.0, 480.0);
    assert_eq!(main, ask);
    // Windows is flush with the work area. Mac keeps the 16px inset.
    #[cfg(target_os = "windows")]
    assert_eq!(main + 32.0, work_h);
    #[cfg(not(target_os = "windows"))]
    assert_eq!(main + 32.0, work_h - 32.0);

    let main_title = docked_inner_height(work_h, 40.0, 480.0);
    let ask_title = docked_inner_height(work_h, 28.0, 480.0);
    assert_eq!(main_title + 40.0, ask_title + 28.0);
    assert_eq!(main_title + 40.0, main + 32.0);
}
