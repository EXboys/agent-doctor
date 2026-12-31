//! Cluster Board and Llama Board windows.

use std::time::Duration;

use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use super::layout::{
    layout_main_and_cluster_board_side_by_side, layout_main_and_llama_board_side_by_side,
    restore_standalone_home, show_secondary_window,
};
#[cfg(target_os = "macos")]
use super::main::apply_content_window_chrome;
use super::main::{dismiss_secondary_window, run_on_main_thread, with_content_chrome};
use super::{
    ASK_WINDOW_HEIGHT, ASK_WINDOW_MIN_HEIGHT, ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_WIDTH,
    CLUSTER_BOARD_WINDOW_LABEL, LLAMA_BOARD_WINDOW_LABEL,
};

/// Build the in-app board origin URL (no hash).
///
/// WKWebView on newer macOS can treat `http://host:52415/#/suitable` as a path
/// request for `/suitable`, and exo's FastAPI StaticFiles then returns
/// `{"detail":"Not Found"}`. Load the origin here; [`cluster_board_chrome_script`]
/// sets `#/suitable` (or `#/downloads`) after the page is up.
pub(super) fn cluster_board_external_url(dashboard_url: &str) -> Result<Url, String> {
    let trimmed = dashboard_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("算力看板还没准备好，请先开启多机算力。".to_string());
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("算力看板地址无效。".to_string());
    }
    let base = trimmed
        .split_once('#')
        .map(|(head, _)| head)
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if base.is_empty() {
        return Err("算力看板地址无效。".to_string());
    }
    base.parse::<Url>()
        .map_err(|err| format!("算力看板地址无效：{err}"))
}

fn attach_cluster_board_window_close_behavior(window: &tauri::WebviewWindow) {
    let win = window.clone();
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            dismiss_secondary_window(&win, false);
            restore_standalone_home(&app, CLUSTER_BOARD_WINDOW_LABEL);
        }
    });
}

/// Frameless caption buttons for the external dashboard (Windows).
/// macOS uses the same overlay traffic lights as the home window.
///
/// Also lands on `#/suitable` via **hash-only** assignment (never
/// `location.replace('/#/…')` — WKWebView may request `/suitable` as a path
/// and FastAPI returns `{"detail":"Not Found"}`). Intercepts SPA `<a href="/#/…">`
/// the same way. Falls back to `#/downloads` when Suitable is missing.
fn cluster_board_chrome_script() -> String {
    // r## so JS "#/suitable" does not terminate the raw string at "#.
    r##"(function(){
      var ua = navigator.userAgent || "";
      var os = /Windows/.test(ua) ? "windows" : (/Mac/.test(ua) ? "macos" : "other");
      document.documentElement.dataset.os = os;
      var HASH_KEY = "ad-board-pending-hash";
      function invoke(cmd) {
        var internals = window.__TAURI_INTERNALS__;
        if (!internals || typeof internals.invoke !== "function") return;
        internals.invoke(cmd, { label: "cluster-board" });
      }
      /** Hash-only. Never build a path+"#/…" URL — that 404s on WKWebView. */
      function setHash(hash) {
        var route = (hash || "/").replace(/^#/, "");
        if (!route) route = "/";
        if ((location.hash || "") === "#" + route || (location.hash || "") === route) return;
        location.hash = route;
      }
      function pageLooksLikeMissingRoute() {
        var text = (document.body && (document.body.innerText || document.body.textContent) || "").trim();
        if (!text) return false;
        if (text.indexOf('"detail"') >= 0 && /not found/i.test(text)) return true;
        return /(Not Found|页面不存在|未找到)/.test(text) && text.length < 80;
      }
      function stuckOnPath404() {
        var path = location.pathname || "/";
        if (path === "/" || path === "/index.html") return false;
        return pageLooksLikeMissingRoute();
      }
      function landOnBoardRoute() {
        try {
          var pending = sessionStorage.getItem(HASH_KEY);
          if (pending) {
            sessionStorage.removeItem(HASH_KEY);
            setHash(pending);
            return;
          }
        } catch (e) {}
        if (stuckOnPath404()) {
          try { sessionStorage.setItem(HASH_KEY, "/downloads"); } catch (e) {}
          location.href = location.origin + "/";
          return;
        }
        // Stay on topology home. Suitable/Downloads are reached via tabs;
        // auto-hash was still tripping WKWebView path 404s for some users.
        if (!location.hash || location.hash === "#" || location.hash === "#/") {
          setHash("/");
        }
      }
      // Hash mode ignores a raw `location.hash = "/downloads"` write: the
      // tab highlights and the page stays put. A same-document link click is
      // what the dashboard router actually follows, without asking WKWebView
      // to load "/downloads" as a path.
      function clientNavigate(path) {
        var route = path || "/";
        if (route.charAt(0) !== "/") route = "/" + route;
        var a = document.createElement("a");
        a.href = "#" + route;
        a.setAttribute("data-ad-nav", "1");
        (document.body || document.documentElement).appendChild(a);
        a.dispatchEvent(new MouseEvent("click", {
          bubbles: true,
          cancelable: true,
          view: window,
          button: 0
        }));
        a.remove();
      }
      function routeFromTab(button) {
        var title = button.getAttribute("title") || "";
        var label = (button.textContent || "").replace(/\s+/g, "");
        if (title === "View downloads overview" || label.indexOf("下载") !== -1 || label === "Downloads") return "/downloads";
        if (title.indexOf("能跑的模型") !== -1 || title === "Models this setup can run" || label.indexOf("适合本机") !== -1 || label === "Suitable") return "/suitable";
        return "";
      }
      function interceptHashLinks() {
        if (window.__adBoardHashGuard) return;
        window.__adBoardHashGuard = true;
        document.addEventListener("click", function (e) {
          var origin = e.target && e.target.closest ? e.target : (e.target && e.target.parentElement);
          if (!origin || !origin.closest) return;
          if (origin.closest("[data-ad-nav]")) return;
          var button = origin.closest("button");
          if (button && button.closest(".ad-board-header")) {
            var path = routeFromTab(button);
            if (path) {
              e.preventDefault();
              e.stopPropagation();
              clientNavigate(path);
              return;
            }
          }
          var a = origin.closest("a[href]");
          if (!a) return;
          var href = a.getAttribute("href") || "";
          var m = href.match(/#(\/[\w./-]*)/);
          if (!m) return;
          if (href.indexOf("://") >= 0 && href.indexOf(location.origin) !== 0) return;
          e.preventDefault();
          e.stopPropagation();
          clientNavigate(m[1]);
        }, true);
      }
      function mount() {
        interceptHashLinks();
        landOnBoardRoute();
        if (!document.getElementById("ad-board-chrome-style")) {
          var style = document.createElement("style");
          style.id = "ad-board-chrome-style";
          style.textContent = "html body > .ad-drag-strip{position:fixed;top:0;left:0;right:auto;width:72px;height:48px;z-index:80;}";
          (document.head || document.documentElement).appendChild(style);
        }
        var header = document.querySelector(".ad-board-header");
        if (header) header.setAttribute("data-tauri-drag-region", "deep");
        var title = document.querySelector(".ad-board-brand-title");
        if (title) title.setAttribute("data-tauri-drag-region", "");
        if (!document.querySelector(".ad-drag-strip")) {
          var strip = document.createElement("div");
          strip.className = "ad-drag-strip";
          strip.setAttribute("data-tauri-drag-region", "deep");
          (document.body || document.documentElement).appendChild(strip);
        }
        if (os !== "windows" || document.querySelector(".ad-window-controls")) return;
        var bar = document.createElement("div");
        bar.className = "ad-window-controls";
        bar.setAttribute("role", "group");
        [["minimize","—","plugin:window|minimize"],["maximize","□","plugin:window|toggle_maximize"],["close","×","plugin:window|close"]].forEach(function(item){
          var button = document.createElement("button");
          button.type = "button";
          button.className = "ad-window-control ad-window-control-" + item[0];
          button.textContent = item[1];
          button.addEventListener("click", function(){ invoke(item[2]); });
          bar.appendChild(button);
        });
        (document.body || document.documentElement).appendChild(bar);
      }
      if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", mount);
      } else {
        mount();
      }
    })();"##
    .to_string()
}

fn create_cluster_board_window(
    app: &AppHandle,
    url: Url,
    visible: bool,
) -> Result<tauri::WebviewWindow, String> {
    let chrome = cluster_board_chrome_script();
    let window = with_content_chrome(
        WebviewWindowBuilder::new(app, CLUSTER_BOARD_WINDOW_LABEL, WebviewUrl::External(url))
            .title("EXO算力管理")
            .inner_size(ASK_WINDOW_WIDTH, ASK_WINDOW_HEIGHT)
            .min_inner_size(ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_MIN_HEIGHT)
            .resizable(true)
            .closable(true)
            .minimizable(true)
            .maximizable(true)
            .visible(visible)
            .skip_taskbar(!visible)
            .initialization_script(&chrome)
            .background_color(tauri::window::Color(238, 242, 248, 255)),
    )
    .build()
    .map_err(|err| format!("failed to open compute board: {err}"))?;
    #[cfg(target_os = "macos")]
    apply_content_window_chrome(&window);
    attach_cluster_board_window_close_behavior(&window);
    Ok(window)
}

fn create_llama_board_window(
    app: &AppHandle,
    visible: bool,
) -> Result<tauri::WebviewWindow, String> {
    let window = with_content_chrome(
        WebviewWindowBuilder::new(
            app,
            LLAMA_BOARD_WINDOW_LABEL,
            WebviewUrl::App("llama-board.html".into()),
        )
        .title("本机算力")
        .inner_size(ASK_WINDOW_WIDTH, ASK_WINDOW_HEIGHT)
        .min_inner_size(ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_MIN_HEIGHT)
        .resizable(true)
        .closable(true)
        .minimizable(true)
        .maximizable(true)
        .visible(visible)
        .skip_taskbar(!visible)
        .background_color(tauri::window::Color(238, 242, 248, 255)),
    )
    .build()
    .map_err(|err| format!("failed to open model page: {err}"))?;
    #[cfg(target_os = "macos")]
    apply_content_window_chrome(&window);
    attach_llama_board_window_close_behavior(&window);
    Ok(window)
}

fn attach_llama_board_window_close_behavior(window: &tauri::WebviewWindow) {
    let win = window.clone();
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            dismiss_secondary_window(&win, false);
            restore_standalone_home(&app, LLAMA_BOARD_WINDOW_LABEL);
        }
    });
}

pub(crate) fn open_or_focus_llama_board_window(app: &AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(LLAMA_BOARD_WINDOW_LABEL) {
        show_secondary_window(
            app,
            LLAMA_BOARD_WINDOW_LABEL,
            &existing,
            layout_main_and_llama_board_side_by_side,
        );
        return Ok(());
    }
    let window = create_llama_board_window(app, false)?;
    show_secondary_window(
        app,
        LLAMA_BOARD_WINDOW_LABEL,
        &window,
        layout_main_and_llama_board_side_by_side,
    );
    Ok(())
}

#[tauri::command]
pub async fn open_llama_board_window_command(app: AppHandle) -> Result<(), String> {
    crate::commands::ensure_local_compute_allowed()?;
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || open_or_focus_llama_board_window(&app_for_ui)).await
}

fn apply_cluster_board_landing_hash(window: &tauri::WebviewWindow) {
    // navigate() does not re-run initialization_script. Re-install hash-only
    // landing + link guard after the origin page loads.
    let win = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        let _ = win.eval(cluster_board_chrome_script());
    });
}

pub(crate) fn open_or_focus_cluster_board_window(
    app: &AppHandle,
    dashboard_url: &str,
) -> Result<(), String> {
    let url = cluster_board_external_url(dashboard_url)?;
    if let Some(existing) = app.get_webview_window(CLUSTER_BOARD_WINDOW_LABEL) {
        let _ = existing.navigate(url);
        apply_cluster_board_landing_hash(&existing);
        show_secondary_window(
            app,
            CLUSTER_BOARD_WINDOW_LABEL,
            &existing,
            layout_main_and_cluster_board_side_by_side,
        );
        return Ok(());
    }
    let window = create_cluster_board_window(app, url, false)?;
    show_secondary_window(
        app,
        CLUSTER_BOARD_WINDOW_LABEL,
        &window,
        layout_main_and_cluster_board_side_by_side,
    );
    Ok(())
}

#[tauri::command]
pub async fn open_cluster_board_window_command(app: AppHandle, url: String) -> Result<(), String> {
    crate::commands::ensure_local_compute_allowed()?;
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        open_or_focus_cluster_board_window(&app_for_ui, &url)
    })
    .await
}
