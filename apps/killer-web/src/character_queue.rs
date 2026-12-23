use crate::characters::{self, AppearanceKey, BESIDE_YOU, CharacterCache, LoadedCharacter};
use crate::loader::{LoadResult, Shared};
use killer_assets::client::{Client, DatTables};
use killer_assets::textures::BankSource;
use killer_platform::deferred_io::{self, Ticket};
use killer_platform::time::{Duration, Instant};
use killer_render::renderer::Renderer;
use std::sync::Arc;

const INFLIGHT: usize = 16;
const BUDGET_MS: f64 = 4.0;
/// After this long without a new body, whoever is being loaded gives up their place, but is still loaded. Files that don't
/// come must not hold up everybody else.
const PATIENCE: Duration = Duration::from_secs(8);

struct Load {
    key: AppearanceKey,
    ticket: Ticket,
    /// It has given up its place.
    stalled: bool,
}

/// Characters whose files are being read in the background. A load that lacks a file gives the frame back and is
/// tried again once the file has arrived, so neither the network nor the disk ever holds up drawing.
///
/// All downloads share one line. So the player comes first and alone, then the people beside them, then everybody else.
#[derive(Default)]
pub struct CharacterQueue {
    inflight: Vec<Load>,
    /// Since when no body was finished, while there is one to wait for.
    waiting_since: Option<Instant>,
}

#[derive(Default)]
pub struct LoadTimes {
    pub loads: u32,
    pub total: f64,
    pub worst: f64,
}

impl CharacterQueue {
    pub fn clear(&mut self) { *self = Self::default(); }

    /// The nearest first. Those whose turn it is get a place even if people farther away have taken them all.
    fn next(&mut self, cache: &mut CharacterCache, now: Instant) -> Vec<Load> {
        // The look of people who have all left would take up a place that somebody here is waiting for.
        let mut looks: Vec<_> = std::mem::take(&mut self.inflight).into_iter().filter(|load| cache.is_pending(load.key)).collect();
        if now.duration_since(*self.waiting_since.get_or_insert(now)) >= PATIENCE {
            looks.iter_mut().for_each(|load| load.stalled = true);
            self.waiting_since = Some(now);
        }
        let coming = || looks.iter().filter(|load| !load.stalled).map(|load| cache.distance(load.key));
        let reach = match coming().fold(cache.nearest_wanted(), f32::min) {
            0.0 => 0.0,
            near if near <= BESIDE_YOU => BESIDE_YOU,
            _ => f32::INFINITY,
        };
        let begun = coming().filter(|distance| *distance <= reach).count();
        let fresh = cache.take_wanted_within(reach, INFLIGHT.saturating_sub(begun));
        looks.extend(fresh.into_iter().map(|key| Load { key, ticket: Ticket::default(), stalled: false }));
        if looks.is_empty() { self.waiting_since = None; }
        looks.sort_by(|a, b| cache.distance(a.key).total_cmp(&cache.distance(b.key)));
        looks
    }

    pub fn poll(&mut self, client: &mut Client, shared: &mut Shared, cache: &mut CharacterCache, tables: &DatTables, renderer: &mut Renderer) -> LoadTimes {
        let mut times = LoadTimes::default();
        let started = Instant::now();
        let mut waiting = Vec::new();
        for Load { key, ticket, stalled } in self.next(cache, started) {
            if started.elapsed().as_secs_f64() * 1000.0 >= BUDGET_MS || !deferred_io::ready(&ticket) {
                waiting.push(Load { key, ticket, stalled });
                continue;
            }
            let load_started = Instant::now();
            let Some(look) = characters::look(key, tables) else {
                cache.fail(key);
                continue;
            };
            match crate::loader::try_load_character(client, shared, key, &look.appearance, look.draw_scale) {
                Err(ticket) => {
                    waiting.push(Load { key, ticket, stalled });
                    times.total += load_started.elapsed().as_secs_f64() * 1000.0;
                    continue;
                }
                Ok(LoadResult::Character { parts, animation, draw_scale, weapon_type, mut bank, render_defaults, effects, .. }) => {
                    let parts = parts.into_iter().map(|mesh| {
                        let id = renderer.upload_character(&mesh, &mut BankSource { bank: &mut bank, catalog: client.catalog() });
                        (id, Arc::new(mesh))
                    }).collect();
                    if let Some(mut character) = LoadedCharacter::new(parts, animation, draw_scale, weapon_type) {
                        character.render_defaults = render_defaults;
                        cache.insert(key, character.with_effects(effects.effects, effects.bank));
                    } else {
                        cache.fail(key);
                    }
                }
                Ok(_) => cache.fail(key),
            }
            self.waiting_since = None;
            let spent = load_started.elapsed().as_secs_f64() * 1000.0;
            times.worst = times.worst.max(spent);
            times.total += spent;
            times.loads += 1;
        }
        self.inflight = waiting;
        deferred_io::dispatch();
        times
    }
}
