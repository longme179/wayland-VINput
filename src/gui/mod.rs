pub mod app;
pub mod diagnostics;
pub mod ipc_bridge;
pub mod niri_conflict;
pub mod pages;
pub mod prefs;
pub mod recorder;
pub mod theme;
pub mod validation;
pub mod widgets;

use std::path::Path;

pub fn run(socket: Option<&Path>) -> Result<(), String> {
    app::run_app(socket)
}
