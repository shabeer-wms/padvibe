//! The app menu builds with every item (runs on the main thread: `harness = false`).

use std::collections::BTreeSet;

use padvibe_lib::menu;
use tauri::test::{mock_builder, mock_context, noop_assets};

fn main() {
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let m = menu::build(app.handle()).unwrap();
    let subs: Vec<_> = m.items().unwrap().into_iter().filter_map(|i| i.as_submenu().cloned()).collect();
    let titles: Vec<String> = subs.iter().map(|s| s.text().unwrap()).collect();
    assert_eq!(titles[titles.len() - 5..], ["File", "Edit", "View", "Window", "Help"]);
    assert_eq!(titles.len(), if cfg!(target_os = "macos") { 6 } else { 5 });
    let ids: BTreeSet<String> = subs.iter().flat_map(|s| s.items().unwrap()).map(|i| i.id().0.clone()).collect();
    for id in menu::UI_IDS.iter().chain(&[menu::TIMER, menu::BROADCAST, menu::DECKS, menu::FULLSCREEN, menu::NEXT_BANK, menu::PREV_BANK, menu::HELP]) {
        assert!(ids.contains(*id), "missing {id}");
    }
    println!("menu: ok");
}
