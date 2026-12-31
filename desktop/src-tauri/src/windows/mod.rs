//! Desktop main, Ask, and companion windows.

mod ask;
mod boards;
mod layout;
mod main;
mod secondary;

#[cfg(test)]
mod tests;

pub use ask::*;
pub use boards::*;
pub use layout::*;
pub use main::*;
pub use secondary::*;

const ASK_WINDOW_LABEL: &str = "ask";
/// Soft defaults for first create only; live size follows the monitor work area.
pub(crate) const ASK_WINDOW_WIDTH: f64 = 1200.0;
pub(crate) const ASK_WINDOW_HEIGHT: f64 = 800.0;
const ASK_WINDOW_MARGIN: f64 = 16.0;
const ASK_WINDOW_MIN_WIDTH: f64 = 720.0;
const ASK_WINDOW_MIN_HEIGHT: f64 = 480.0;
const RESOURCES_WINDOW_LABEL: &str = "resources";
const DIAGNOSE_WINDOW_LABEL: &str = "diagnose";
/// In-app exo board (downloads / devices). External URL, not the app bundle.
const CLUSTER_BOARD_WINDOW_LABEL: &str = "cluster-board";
/// In-app llama.cpp board: recommended models, downloads, and other computers.
const LLAMA_BOARD_WINDOW_LABEL: &str = "llama-board";
const MAIN_WINDOW_MARGIN: f64 = 16.0;
const MAIN_WINDOW_MIN_WIDTH: f64 = 360.0;
const MAIN_WINDOW_MIN_HEIGHT: f64 = 480.0;
/// Designed height of the agent home. Taller screens stay here; shorter
/// logical work areas (150% on 1080p) use the work area itself.
const MAIN_WINDOW_HEIGHT: f64 = 800.0;
