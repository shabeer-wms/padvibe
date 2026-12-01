pub mod logging;
pub mod model;
pub mod paths;
pub mod storage;
pub mod trigger_id;
pub mod audio;

pub fn run() {
    let _log = logging::init(&paths::logs_dir(), 30);
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running PadVibe");
}
