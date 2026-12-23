use crate::background::Background;
use killer_assets::client::{Client, TrailerClass};
use killer_assets::options::ClientOptions;
use killer_assets::scene::emitters::{EmitterAsset, effect_asset};
use killer_assets::textures::{BankSource, TextureBank, TextureSource};
use killer_platform::deferred_io::Ticket;
use killer_render::renderer::{EffectId, Renderer};
use std::task::{Poll, ready};
use ue2_level::Emitter;

pub const PROJECTILE_BASE: &str = "Engine.NProjectile";
pub const PROJECTILE_DEFAULT_ACC_SPEED: f32 = 10.0;

/// What the scripts say about an effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectClass {
    pub flying: bool,
    pub acc_speed: f32,
    pub directional: bool,
    pub trailer: TrailerClass,
    /// It goes on until somebody takes it away.
    pub lasting: bool,
}

/// The effects of the client. In a browser one may not be there yet when it is asked for, see `Background`.
#[derive(Default)]
pub struct EffectLibrary {
    classes: Background<String, EffectClass>,
    assets: Background<String, EmitterAsset>,
    bank: TextureBank,
    /// Stands in for a browser that is still waiting for the pictures.
    #[cfg(test)]
    pub offline: bool,
}

impl EffectLibrary {
    /// Goes on reading what was asked for before. To be called once a frame.
    pub fn poll(&mut self, client: &mut Client, options: &ClientOptions) {
        self.classes.poll(|class| client.attempt(|client| read_class(client, class)));
        #[cfg(test)]
        if self.offline {
            return;
        }
        let Self { assets, bank, .. } = self;
        assets.poll(|class| read_asset(client, options, bank, class));
    }

    /// `Ready(None)` if the client has no such effect. The scripts are small, so this is usually known at once, also
    /// for an effect whose pictures are still on their way.
    pub fn class(&mut self, client: &mut Client, class: &str) -> Poll<Option<EffectClass>> {
        self.classes.get(class, |class| client.attempt(|client| read_class(client, class))).map(|class| class.copied())
    }

    /// The effect, with its textures in the bank. `Ready(None)` if the client has no such effect.
    pub fn asset(&mut self, client: &mut Client, options: &ClientOptions, class: &str) -> Poll<Option<&EmitterAsset>> {
        let Self { assets, bank, .. } = self;
        // The bank drops textures that nobody draws, and drawing must not wait for them.
        if assets.held(class).is_some_and(|asset| !asset.texture_paths().all(|path| bank.has_texture(path))) {
            assets.retain(|name, _| name != class);
        }
        #[cfg(test)]
        if self.offline {
            return assets.get(class, |_| Err(Ticket::default()));
        }
        assets.get(class, |class| read_asset(client, options, bank, class))
    }

    /// Starts the effect as `adjust` changes it. It is not drawn before it has a place.
    pub fn start(&mut self, renderer: &mut Renderer, client: &mut Client, options: &ClientOptions, class: &str, adjust: impl FnOnce(&mut Emitter)) -> Poll<Option<EffectId>> {
        let Some(mut asset) = ready!(self.asset(client, options, class)).cloned() else { return Poll::Ready(None) };
        adjust(&mut asset.definition);
        Poll::Ready(Some(renderer.add_effect(&asset, &mut BankSource { bank: &mut self.bank, catalog: client.catalog() })))
    }

    pub fn trim_over(&mut self, limit: usize) -> usize {
        self.bank.trim_over(limit)
    }

    pub fn clear(&mut self) {
        self.assets.clear();
        self.bank = TextureBank::new();
    }
}

fn read_class(client: &mut Client, class: &str) -> Option<EffectClass> {
    let emitter = client.emitter_class(class)?;
    Some(EffectClass {
        flying: client.class_is_a(class, PROJECTILE_BASE).unwrap_or(false),
        acc_speed: client.class_float_defaults(class, &["AccSpeed"]).ok().and_then(|defaults| defaults.get("AccSpeed").copied()).unwrap_or(PROJECTILE_DEFAULT_ACC_SPEED),
        directional: client.class_boolean_defaults(class, &["bDirectional"]).ok().and_then(|defaults| defaults.get("bDirectional").copied()).unwrap_or(false),
        trailer: client.trailer_class(class).unwrap_or_default(),
        lasting: lasting(&emitter),
    })
}

fn read_asset(client: &mut Client, options: &ClientOptions, bank: &mut TextureBank, class: &str) -> Result<Option<EmitterAsset>, Ticket> {
    // What an attempt has read that then lacks a file doesn't count, so it must not get into the bank.
    let mut read = TextureBank::new();
    let asset = client.attempt(|client| {
        let emitter = client.emitter_class(class)?;
        let asset = effect_asset(client, &emitter, options);
        let mut source = BankSource { bank: &mut read, catalog: client.catalog() };
        for path in asset.texture_paths().filter(|path| !bank.has_texture(path)) {
            source.texture(path);
            source.wet_texture(path);
        }
        Some(asset)
    })?;
    bank.absorb(read);
    Ok(asset)
}

/// `ParticleSystem` ends an effect once every sprite has spawned all its particles and they are dead.
fn lasting(actor: &Emitter) -> bool {
    let mut sprites = actor.sprites.iter().filter(|sprite| !sprite.disabled && !sprite.class.is_empty());
    !actor.auto_destroy || sprites.any(|sprite| sprite.respawn_dead_particles || sprite.particles_per_second > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ue2_level::SpriteEmitter;

    #[test]
    fn an_effect_lasts_unless_all_its_particles_die_and_it_goes_with_them() {
        let effect = |auto_destroy, sprites| Emitter { auto_destroy, sprites, ..Default::default() };
        let burst = SpriteEmitter { class: "SpriteEmitter".into(), respawn_dead_particles: false, particles_per_second: 0.0, disabled: false, ..Default::default() };
        let glow = SpriteEmitter { respawn_dead_particles: true, ..burst.clone() };
        let fountain = SpriteEmitter { particles_per_second: 5.0, ..burst.clone() };
        assert!(!lasting(&effect(true, vec![burst.clone(), burst.clone()])));
        assert!(lasting(&effect(false, vec![burst.clone()])));
        assert!(lasting(&effect(true, vec![burst.clone(), glow.clone()])));
        assert!(lasting(&effect(true, vec![fountain, burst.clone()])));
        assert!(!lasting(&effect(true, vec![burst, SpriteEmitter { disabled: true, ..glow }])));
    }

    #[test]
    #[ignore]
    fn the_scripts_tell_markers_and_status_effects_from_spells() {
        let root = std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR");
        let mut client = Client::open(std::path::Path::new(&root)).unwrap();
        let mut library = EffectLibrary::default();
        let mut lasting = |class: &str| match library.class(&mut client, &format!("LineageEffect.{class}")) {
            Poll::Ready(class) => class.map(|class| class.lasting),
            Poll::Pending => panic!("{class} has to be ready"),
        };
        for class in ["a_u004_a", "e_u088_a", "e_u093_a", "e_u520_selected_b"] {
            assert_eq!(lasting(class), Some(true), "{class}");
        }
        for class in ["a_u000_a", "e_u088_b", "e_u093_b", "e_u056_b", "el_wind_strike_ca"] {
            assert_eq!(lasting(class), Some(false), "{class}");
        }
        assert_eq!(lasting("nothing_like_this"), None);
    }

    #[test]
    #[ignore]
    fn an_effect_whose_textures_the_bank_has_dropped_is_read_again_before_it_starts() {
        let root = std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR");
        let mut client = Client::open(std::path::Path::new(&root)).unwrap();
        let options = ClientOptions::load(&mut client).unwrap();
        let mut library = EffectLibrary::default();
        let class = "LineageEffect.e_u093_b";
        let paths: Vec<String> = match library.asset(&mut client, &options, class) {
            Poll::Ready(Some(asset)) => asset.texture_paths().map(str::to_owned).collect(),
            _ => panic!("{class} is there"),
        };
        assert!(!paths.is_empty() && paths.iter().all(|path| library.bank.texture_available(path) == Some(true)));
        assert!(library.trim_over(0) > 0);
        library.offline = true;
        assert!(library.asset(&mut client, &options, class).is_pending());
        library.offline = false;
        library.poll(&mut client, &options);
        assert!(library.asset(&mut client, &options, class).is_ready());
        assert!(paths.iter().all(|path| library.bank.has_texture(path)));
    }
}
