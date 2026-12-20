//! The account and password from the last login that reached the server list.
//! The next launch logs in with them by itself. Cancel on the character screen
//! or a refused login forgets them.
//!
//! Native builds keep them in `login.ini`, readable only by the user: beside
//! `config.toml` on desktop, in the app's private client folder on phones. The
//! browser keeps them in its own `localStorage` key (`killer.login`).

#[derive(Clone, PartialEq, Eq)]
pub struct SavedLogin {
    pub account: String,
    pub password: String,
}

impl std::fmt::Debug for SavedLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedLogin").field("account", &self.account).field("password", &"<hidden>").finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginStore {
    Save(SavedLogin),
    Forget,
}

impl SavedLogin {
    pub fn parse(text: &str) -> Option<SavedLogin> {
        let mut account = None;
        let mut password = None;
        for line in text.lines() {
            match line.split_once('=') {
                Some(("account", value)) => account = Some(value.to_string()),
                Some(("password", value)) => password = Some(value.to_string()),
                _ => {}
            }
        }
        let (account, password) = (account?, password?);
        (!account.is_empty() && !password.is_empty()).then_some(SavedLogin { account, password })
    }

    pub fn text(&self) -> String {
        format!("account={}\npassword={}\n", self.account, self.password)
    }

    /// Login fields hold no line breaks; refuse anything that would not read back.
    fn storable(&self) -> bool {
        let clean = |value: &str| !value.is_empty() && !value.contains(['\n', '\r']);
        clean(&self.account) && clean(&self.password)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn path(client_root: &std::path::Path) -> Option<std::path::PathBuf> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        Some(client_root.join("login.ini"))
    } else {
        crate::lobby::config::ServerConfig::path().map(|path| path.with_file_name("login.ini"))
    }
}

static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The saved login, only for the first lobby of this launch. A lobby rebuilt
/// after a disconnect or a language change must not log in again by itself.
fn first_load() -> bool {
    !LOADED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_at_launch(client_root: &std::path::Path) -> Option<SavedLogin> {
    first_load().then(|| SavedLogin::parse(&std::fs::read_to_string(path(client_root)?).ok()?)).flatten()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn store(client_root: &std::path::Path, change: &LoginStore) -> std::io::Result<()> {
    write(&path(client_root).ok_or_else(|| std::io::Error::other("configuration folder unavailable"))?, change)
}

#[cfg(not(target_arch = "wasm32"))]
fn write(path: &std::path::Path, change: &LoginStore) -> std::io::Result<()> {
    match change {
        LoginStore::Forget => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
        LoginStore::Save(login) if login.storable() => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let temporary = path.with_extension("ini.tmp");
            let _ = std::fs::remove_file(&temporary);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            std::io::Write::write_all(&mut options.open(&temporary)?, login.text().as_bytes())?;
            std::fs::rename(temporary, path)
        }
        LoginStore::Save(_) => Ok(()),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn load_at_launch() -> Option<SavedLogin> {
    first_load().then(|| SavedLogin::parse(&killer_platform::saved_login())).flatten()
}

#[cfg(target_arch = "wasm32")]
pub fn store(change: &LoginStore) {
    let text = match change {
        LoginStore::Save(login) if login.storable() => login.text(),
        LoginStore::Save(_) => return,
        LoginStore::Forget => String::new(),
    };
    killer_platform::set_saved_login(text);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_text_reads_back_and_incomplete_text_is_no_login() {
        let login = SavedLogin { account: "karolis".into(), password: "p=ss word".into() };
        assert_eq!(SavedLogin::parse(&login.text()), Some(login.clone()));
        assert_eq!(SavedLogin::parse("account=a\n"), None);
        assert_eq!(SavedLogin::parse("account=\npassword=x\n"), None);
        assert!(!format!("{login:?}").contains("p=ss"));
    }

    #[test]
    fn saving_writes_an_owner_only_file_and_forgetting_removes_it() {
        let root = std::env::temp_dir().join(format!("killer-login-{}", std::process::id()));
        let path = root.join("nested").join("login.ini");
        let login = SavedLogin { account: "a".into(), password: "b".into() };
        write(&path, &LoginStore::Save(login.clone())).unwrap();
        write(&path, &LoginStore::Save(login.clone())).unwrap();
        assert_eq!(SavedLogin::parse(&std::fs::read_to_string(&path).unwrap()), Some(login));
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        write(&path, &LoginStore::Save(SavedLogin { account: "a\nb".into(), password: "c".into() })).unwrap();
        assert_eq!(SavedLogin::parse(&std::fs::read_to_string(&path).unwrap()).unwrap().account, "a");
        write(&path, &LoginStore::Forget).unwrap();
        write(&path, &LoginStore::Forget).unwrap();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
