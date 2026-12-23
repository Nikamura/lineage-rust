use super::movers::{Follows, MovingDraw};
use super::{ActorState, Renderer, TextureSource};
use killer_assets::scene::MeshDraw;
use killer_assets::scene::actor_view::ViewType;
use ue2_level::Placement;

impl Renderer {
    pub fn add_spawned(&mut self, key: u64, tile: &str, draws: &[MeshDraw], textures: &mut dyn TextureSource) -> bool {
        self.spawn(key, tile, draws, None, textures)
    }

    /// Something that `place_spawned` moves about, made for `origin`. In the place of an earlier one it does not fade in again.
    pub fn add_moving_spawned(&mut self, key: u64, tile: &str, draws: &[MeshDraw], origin: Placement, textures: &mut dyn TextureSource) -> bool {
        self.spawn(key, tile, draws, Some(origin), textures)
    }

    fn spawn(&mut self, key: u64, tile: &str, draws: &[MeshDraw], origin: Option<Placement>, textures: &mut dyn TextureSource) -> bool {
        let fades = origin.is_none() || !self.has_spawned(key);
        if !self.has_tile(tile) && origin.is_some() {
            return false;
        }
        self.remove_spawned(key);
        let Some(index) = self.tiles.iter().position(|loaded| loaded.name == tile) else { return false };
        self.reserve_materials(draws.iter().map(|draw| draw.material.passes.len() as u32).sum());
        let mut added = false;
        for draw in draws {
            let Some(mut gpu) = self.gpu_draw(draw, textures, index) else { continue };
            gpu.spawned = Some(key);
            if let Some(view) = gpu.view
                && let Some(state) = self.tiles[index].views.get_mut(view)
            {
                *state = ActorState::default();
                if fades {
                    state.view.set_view_type(ViewType::Spawning);
                }
            }
            gpu.moving = origin.map(|origin| MovingDraw::placed(draw, gpu.center, origin));
            self.draws.push(gpu);
            added = true;
        }
        added
    }

    /// Seen from the next `tick_movers` on.
    pub fn place_spawned(&mut self, key: u64, place: Placement) {
        for number in self.draws.moving(&self.zones) {
            let draw = self.draws.get_mut(number);
            if draw.spawned == Some(key)
                && let Some(MovingDraw { follows: Follows::Placed { pose, .. }, .. }) = &mut draw.moving
            {
                *pose = place;
            }
        }
    }

    pub fn has_spawned(&self, key: u64) -> bool {
        self.draws.iter().rev().any(|draw| draw.spawned == Some(key))
    }

    pub fn despawn(&mut self, key: u64) {
        let views: Vec<(usize, usize)> =
            self.draws.iter().filter(|draw| draw.spawned == Some(key)).filter_map(|draw| Some((draw.tile, draw.view?))).collect();
        for (tile, view) in views {
            if let Some(state) = self.tiles.get_mut(tile).and_then(|tile| tile.views.get_mut(view)) {
                state.view.set_view_type(ViewType::Despawning);
            }
        }
    }

    pub fn remove_spawned(&mut self, key: u64) {
        self.remove_draws(|draw| draw.spawned == Some(key));
    }
}
