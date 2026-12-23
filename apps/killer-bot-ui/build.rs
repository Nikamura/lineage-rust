use std::path::Path;

const PLACEHOLDER: &str = "<!doctype html><title>L2UnkBot</title><p>The interface is not built. Run <code>pnpm install</code> and <code>pnpm build</code> in <code>apps/killer-bot-ui/ui</code>, then build the bot again.</p>\n";

fn main() {
    // Tauri embeds ui/dist and does not compile without it. A stand-in page lets a fresh checkout
    // build and test the workspace. It stays on disk, so `tauri build` only takes a page built by Vite.
    let dist = Path::new("ui/dist");
    let index = dist.join("index.html");
    if !tauri_build::is_dev() {
        let page = std::fs::read_to_string(&index).unwrap_or_default();
        assert!(has_built_script(dist, &page), "ui/dist has no built interface: run `pnpm build` in apps/killer-bot-ui/ui before packaging");
    } else if !dist.exists() {
        std::fs::create_dir_all(dist).expect("create ui/dist");
        std::fs::write(&index, PLACEHOLDER).expect("write ui/dist/index.html");
        println!("cargo:warning=ui/dist is missing, so the bot gets a stand-in page: run `pnpm build` in apps/killer-bot-ui/ui");
    }
    println!("cargo:rerun-if-changed={}", dist.display());
    tauri_build::build();
}

/// Vite's page loads its script from `assets/`.
fn has_built_script(dist: &Path, page: &str) -> bool {
    page.split("src=\"/").skip(1).filter_map(|rest| rest.split('"').next()).any(|script| {
        script.starts_with("assets/") && script.ends_with(".js") && dist.join(script).is_file()
    })
}
