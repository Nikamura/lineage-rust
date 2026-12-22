use crate::texture_queue::BUDGET_MS;
use crate::tiles::NeighbourSet;
use glam::Vec2;
use killer_assets::client::Client;
use killer_assets::options::ClientOptions;
use killer_assets::scene::deco::Decoration;
use killer_assets::scene::zone_lighting;
use killer_assets::textures::{BankSource, TextureBank};
use killer_assets::tiles::TileId;
use killer_platform::deferred_io::{self, Ticket};
use killer_platform::time::Instant;
use killer_render::renderer::Renderer;
use std::collections::VecDeque;
use std::sync::Arc;
use ue2_level::Level;

/// Tiles whose grass is still to grow after the video options changed. Each frame plants a little of it, so that drawing
/// goes on.
#[derive(Default)]
pub struct GrassQueue {
    tiles: VecDeque<Tile>,
    missing: Ticket,
}

struct Tile {
    /// What the renderer calls it, which is nothing for the main one.
    name: String,
    level: Arc<Level>,
    plants: Option<(Decoration<Arc<Level>>, TextureBank)>,
}

impl GrassQueue {
    /// Clears the grass of every tile. What the options ask for grows again, first where the viewer is.
    pub fn replant(&mut self, neighbours: &NeighbourSet, viewer: Vec2, renderer: &mut Renderer) {
        renderer.remove_decorations();
        let main = (neighbours.window.main, String::new(), &neighbours.main_level);
        let others = neighbours.tiles.iter().filter_map(|(name, tile)| Some((TileId::parse(name)?, name.clone(), &tile.level)));
        let mut tiles: Vec<_> = std::iter::once(main).chain(others).collect();
        tiles.sort_by(|a, b| viewer.distance(a.0.center().into()).total_cmp(&viewer.distance(b.0.center().into())));
        self.tiles = tiles.into_iter().map(|(_, name, level)| Tile { name, level: level.clone(), plants: None }).collect();
        self.missing = Ticket::default();
    }

    /// Goes on until `BUDGET_MS` after `started`.
    pub fn poll(&mut self, started: Instant, client: &mut Client, neighbours: &NeighbourSet, options: &ClientOptions, renderer: &mut Renderer) {
        while started.elapsed().as_secs_f64() * 1000.0 < BUDGET_MS && let Some(tile) = self.tiles.front_mut() {
            if !tile.is_loaded(neighbours) {
                self.tiles.pop_front();
            } else if let Some((plants, bank)) = &mut tile.plants {
                match plants.next() {
                    Some(draws) => renderer.add_decorations(&tile.name, &draws, &mut BankSource { bank, catalog: client.catalog() }),
                    None => { self.tiles.pop_front(); }
                }
            } else {
                if !deferred_io::ready(&self.missing) { break; }
                match client.attempt(|client| read(client, &tile.level, options)) {
                    Ok(plants) => tile.plants = Some(plants),
                    Err(missing) => self.missing = missing,
                }
            }
        }
        deferred_io::dispatch();
    }
}

impl Tile {
    /// Whether it hasn't been left behind since. One that is loaded again brings its own grass.
    fn is_loaded(&self, neighbours: &NeighbourSet) -> bool {
        let level = if self.name.is_empty() { Some(&neighbours.main_level) } else { neighbours.tiles.get(&self.name).map(|tile| &tile.level) };
        level.is_some_and(|level| Arc::ptr_eq(level, &self.level))
    }
}

fn read(client: &mut Client, level: &Arc<Level>, options: &ClientOptions) -> (Decoration<Arc<Level>>, TextureBank) {
    let plants = Decoration::read(client, level.clone(), &zone_lighting(level), options);
    let mut bank = TextureBank::new();
    for path in plants.materials().flat_map(|material| material.texture_paths()) { bank.texture(client.catalog(), path); }
    (plants, bank)
}
