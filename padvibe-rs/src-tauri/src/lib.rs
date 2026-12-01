pub mod logging;
pub mod paths;
pub mod trigger_id;

pub fn run() {
    let _log = logging::init(&paths::logs_dir(), 30);
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running PadVibe");
}
