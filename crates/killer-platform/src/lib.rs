pub mod blocks;
pub mod preferences;
pub mod calendar;
pub mod slices;
pub mod lost_reads;

pub use web_time as time;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static HUD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[cfg(target_arch = "wasm32")]
pub fn hud_preferences() -> String { HUD.with(|text| text.borrow().clone()) }

#[cfg(target_arch = "wasm32")]
pub fn set_hud_preferences(text: String) { HUD.with(|value| *value.borrow_mut() = text); }

// Kept apart from the settings files, which feed the prepared-scene cache keys.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static LOGIN: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[cfg(target_arch = "wasm32")]
pub fn saved_login() -> String { LOGIN.with(|text| text.borrow().clone()) }

#[cfg(target_arch = "wasm32")]
pub fn set_saved_login(text: String) { LOGIN.with(|value| *value.borrow_mut() = text); }

// Kept apart for the same reason.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static FRAME_LIMIT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The most frames per second to draw, or 0 for all the screen shows.
#[cfg(target_arch = "wasm32")]
pub fn frame_limit() -> u32 { FRAME_LIMIT.get() }

#[cfg(target_arch = "wasm32")]
pub fn set_frame_limit(limit: u32) { FRAME_LIMIT.set(limit); }

#[cfg(not(target_arch = "wasm32"))]
pub use std::fs;

#[cfg(target_arch = "wasm32")]
pub mod fs;
#[cfg(any(target_arch = "wasm32", test))]
mod chunks;
#[cfg(any(target_arch = "wasm32", test))]
mod line;

pub fn is_dir(path: &std::path::Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    { path.is_dir() }
    #[cfg(target_arch = "wasm32")]
    { fs::is_dir(path) }
}

/// Where a file of the client is. The original runs on Windows and names its files in any mixture of upper and lower case.
/// What isn't there keeps the name it was asked for by, so that it can be created.
pub fn client_path(root: &std::path::Path, relative: &str) -> std::path::PathBuf {
    let mut path = root.to_path_buf();
    for part in relative.split(['/', '\\']).filter(|part| !part.is_empty()) {
        let exact = path.join(part);
        // The files of a browser are found by any case anyway.
        #[cfg(not(target_arch = "wasm32"))]
        if !exact.exists()
            && let Some(other) = fs::read_dir(&path).ok().and_then(|entries| entries.flatten().map(|entry| entry.path()).find(|entry| entry.file_name().is_some_and(|name| name.eq_ignore_ascii_case(part))))
        {
            path = other;
            continue;
        }
        path = exact;
    }
    path
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static SETTINGS: std::cell::RefCell<preferences::Preferences> = std::cell::RefCell::new(preferences::Preferences::default());
}

#[cfg(target_arch = "wasm32")]
pub fn setting(name: &str) -> Option<String> {SETTINGS.with(|settings|settings.borrow().get(name).map(str::to_owned))}

#[cfg(target_arch = "wasm32")]
pub fn set_setting(name: &str,text: String) -> Result<(),&'static str> {SETTINGS.with(|settings|settings.borrow_mut().set(name,text))}

#[cfg(target_arch = "wasm32")]
pub fn settings() -> std::collections::BTreeMap<String,String> {SETTINGS.with(|settings|settings.borrow().snapshot())}

#[cfg(target_arch = "wasm32")]
pub fn restore_settings(files: std::collections::BTreeMap<String,String>) -> Result<(),&'static str> {SETTINGS.with(|settings|settings.borrow_mut().restore(files))}

#[cfg(target_arch = "wasm32")]
pub fn settings_revision() -> u32 {SETTINGS.with(|settings|settings.borrow().revision())}

#[cfg(not(target_arch = "wasm32"))]
static ORDER_ROOT: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

#[cfg(not(target_arch = "wasm32"))]
pub fn set_item_order_root(root: std::path::PathBuf) {
    if let Ok(mut guard) = ORDER_ROOT.lock() {
        *guard = Some(root);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_item_order(file: &str) -> Option<Vec<u8>> {
    let root = ORDER_ROOT.lock().ok()?.clone()?;
    std::fs::read(root.join("iwo").join(file)).ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_item_order(file: &str, bytes: &[u8]) -> Result<(), String> {
    let root = ORDER_ROOT.lock().map_err(|e| e.to_string())?.clone().ok_or("no client folder")?;
    let dir = root.join("iwo");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(file), bytes).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
pub fn read_item_order(file: &str) -> Option<Vec<u8>> {
    let text = setting(&format!("iwo/{file}"))?;
    (0..text.len() / 2).map(|i| u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

#[cfg(target_arch = "wasm32")]
pub fn write_item_order(file: &str, bytes: &[u8]) -> Result<(), String> {
    let text: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    set_setting(&format!("iwo/{file}"), text).map_err(str::to_owned)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod order_tests {
    #[test]
    fn the_item_order_file_goes_to_the_iwo_folder_of_the_client_and_comes_back_byte_for_byte() {
        let root = std::env::temp_dir().join(format!("killer-iwo-{}", std::process::id()));
        super::set_item_order_root(root.clone());
        assert_eq!(super::read_item_order("a_1.dat"), None);
        super::write_item_order("a_1.dat", &[1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]).unwrap();
        assert_eq!(super::read_item_order("a_1.dat"), Some(vec![1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]));
        assert!(root.join("iwo").join("a_1.dat").is_file());
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod path_tests {
    use super::client_path;

    #[test]
    fn files_of_the_client_are_found_by_any_case_and_an_exact_name_goes_first() {
        let root = std::env::temp_dir().join(format!("killer-client-path-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sounds")).unwrap();
        for name in ["chrsound.uax", "Both.uax"] { std::fs::write(root.join("sounds").join(name), name).unwrap(); }
        assert_eq!(std::fs::read(client_path(&root, "Sounds/ChrSound.uax")).unwrap(), b"chrsound.uax");
        assert_eq!(std::fs::read(client_path(&root, "Sounds\\ChrSound.uax")).unwrap(), b"chrsound.uax");
        assert_eq!(client_path(&root, "sounds/Both.uax"), root.join("sounds/Both.uax"));
        assert_eq!(client_path(&root, "sounds/New.uax"), root.join("sounds/New.uax"), "to be created under the name asked for");
        assert_eq!(client_path(&root, "system/Option.ini"), root.join("system/Option.ini"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

pub mod deferred_io {
    /// Runs `load` without waiting for the network or the disk of a browser. If `load` lacked a part of a file, what it
    /// returned doesn't count, and the ticket tells when to try again.
    pub fn attempt<T>(load: impl FnOnce() -> T) -> Result<T, Ticket> {
        take_blocked();
        take_ticket();
        set(true);
        let loaded = load();
        set(false);
        if take_blocked() { Err(take_ticket()) } else { Ok(loaded) }
    }

    fn set(on: bool) {
        #[cfg(target_arch = "wasm32")]
        crate::fs::set_deferred(on);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = on;
    }

    pub fn blocked() -> bool {
        #[cfg(target_arch = "wasm32")]
        { crate::fs::blocked() }
        #[cfg(not(target_arch = "wasm32"))]
        { false }
    }

    fn take_blocked() -> bool {
        #[cfg(target_arch = "wasm32")]
        { crate::fs::take_blocked() }
        #[cfg(not(target_arch = "wasm32"))]
        { false }
    }

    pub fn dispatch() {
        #[cfg(target_arch = "wasm32")]
        crate::fs::dispatch();
    }
    #[cfg(target_arch = "wasm32")]
    pub use crate::fs::Ticket;

    #[cfg(not(target_arch = "wasm32"))]
    #[derive(Default)]
    pub struct Ticket(());

    pub fn want_edges(file: &crate::fs::File) {
        #[cfg(target_arch = "wasm32")]
        crate::fs::want_edges(file);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = file;
    }

    fn take_ticket() -> Ticket {
        #[cfg(target_arch = "wasm32")]
        { crate::fs::take_ticket() }
        #[cfg(not(target_arch = "wasm32"))]
        { Ticket(()) }
    }

    pub fn ready(ticket: &Ticket) -> bool {
        #[cfg(target_arch = "wasm32")]
        { crate::fs::ready(ticket) }
        #[cfg(not(target_arch = "wasm32"))]
        { let _ = ticket; true }
    }
}
