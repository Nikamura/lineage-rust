use killer_assets::client::Client;
use killer_assets::textures::{BankSource, TextureBank};
use killer_platform::deferred_io::{self, Ticket};
use killer_platform::time::Instant;
use killer_render::renderer::Renderer;
use killer_render::textures::OutdatedTexture;
use std::collections::VecDeque;

const INFLIGHT: usize = 16;
/// What a changed video option may take of each frame, for the textures and the grass together.
pub const BUDGET_MS: f64 = 4.0;

/// Textures that are still drawn in the size of an earlier texture detail. Each frame replaces a few of them, so changing
/// the detail never holds up drawing, however many people are around and wherever their files are.
#[derive(Default)]
pub struct TextureQueue {
    waiting: VecDeque<OutdatedTexture>,
    reading: Vec<(OutdatedTexture, Ticket)>,
}

impl TextureQueue {
    /// A change that is still under way ends here. What it has done so far is part of the next one.
    pub fn change_detail(&mut self, renderer: &mut Renderer, detail: i32) {
        renderer.set_texture_detail(detail);
        self.reading.clear();
        self.waiting = renderer.outdated_textures().into();
    }

    /// Goes on until `BUDGET_MS` after `started`.
    pub fn poll(&mut self, started: Instant, client: &mut Client, renderer: &mut Renderer) {
        if self.waiting.is_empty() && self.reading.is_empty() { return; }
        let in_time = || started.elapsed().as_secs_f64() * 1000.0 < BUDGET_MS;
        self.reading.retain_mut(|(texture, ticket)| {
            if !in_time() || !deferred_io::ready(ticket) { return true; }
            match replace(texture, client, renderer) {
                Ok(()) => false,
                Err(missing) => {
                    *ticket = missing;
                    true
                }
            }
        });
        while in_time() && self.reading.len() < INFLIGHT && let Some(texture) = self.waiting.pop_front() {
            if let Err(missing) = replace(&texture, client, renderer) { self.reading.push((texture, missing)); }
        }
        renderer.show_resized_textures();
        deferred_io::dispatch();
    }
}

fn replace(texture: &OutdatedTexture, client: &mut Client, renderer: &mut Renderer) -> Result<(), Ticket> {
    // Its people may have left, and somebody new brings a texture in the right size.
    if !renderer.is_outdated(texture) { return Ok(()); }
    let mut bank = TextureBank::new();
    client.attempt(|client| for path in &texture.files { bank.texture(client.catalog(), path); })?;
    // One that can't be read stays as it is.
    if texture.files.iter().all(|path| bank.texture_available(path) == Some(true)) {
        renderer.resize_texture(texture, &mut BankSource { bank: &mut bank, catalog: client.catalog() });
    }
    Ok(())
}
