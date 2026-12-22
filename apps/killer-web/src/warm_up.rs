use killer_assets::client::Client;
use killer_platform::deferred_io::{self, Ticket};
use killer_platform::time::Instant;
use std::path::PathBuf;

const BUDGET_MS: f64 = 2.0;

enum Asset {
    Texture(String),
    File(PathBuf),
}

/// Reads what the next screens are going to ask for while the current one is on display. Those reads happen in the
/// middle of a frame, and one that is not in memory by then stops drawing until it comes back from the server.
#[derive(Default)]
pub struct WarmUp {
    waiting: Vec<(Asset, Ticket)>,
}

impl WarmUp {
    pub fn new(textures: impl IntoIterator<Item = String>, files: impl IntoIterator<Item = PathBuf>) -> Self {
        let assets = textures.into_iter().map(Asset::Texture).chain(files.into_iter().map(Asset::File));
        Self { waiting: assets.map(|asset| (asset, Ticket::default())).collect() }
    }

    pub fn poll(&mut self, client: &mut Client) {
        if self.waiting.is_empty() { return; }
        let started = Instant::now();
        self.waiting.retain_mut(|(asset, ticket)| {
            if started.elapsed().as_secs_f64() * 1000.0 >= BUDGET_MS || !deferred_io::ready(ticket) { return true; }
            client.begin_attempt();
            deferred_io::take_blocked();
            deferred_io::take_ticket();
            deferred_io::set(true);
            // Only the bytes left in the read cache matter. A missing asset is reported when it is really used.
            match asset {
                Asset::Texture(name) => { let _ = client.catalog().texture_raw(name); }
                Asset::File(path) => { let _ = killer_platform::fs::read(path); }
            }
            deferred_io::set(false);
            let blocked = deferred_io::take_blocked();
            client.finish_attempt(!blocked);
            *ticket = deferred_io::take_ticket();
            blocked
        });
        deferred_io::dispatch();
    }
}
