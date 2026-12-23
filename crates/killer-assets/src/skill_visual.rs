//! Reader of the Interlude client's `animations/skill.usk`, named by the `visual_effect` column of `skillgrp.dat`
//! (`skill.wh.1012`: package, group, object). A `SkillVisualEffect` of `Engine.u` holds one `*Actions` array per
//! phase; each element is a tagged property list (`Action` object, int `SpecificStage`).
//! Every action of the real file is a `SkillAction_LocateEffect`; other `SkillAction` subclasses of the game DLL
//! (`SkillAction_SwordTrail`) are skipped with a warning. The class defaults of `Engine.u` are zero except
//! `bRelativeToCylinder = true`.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use glam::Vec3;
use ue2_assets::{Property, find, object_properties};
use ue2_package::{Export, ObjectRef, Package};

use crate::engine_math::{Coords, coords_mul_rotator, transform_vector_by};
use crate::scene::transform::vector_rotation;
use crate::skill_effects::Actor;

const PACKAGE_NAME: &str = "skill";

/// `EAttachMethod` of `Engine.u`.
#[allow(non_camel_case_types, reason = "the variants spell the EAttachMethod members of Engine.u")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachOn {
    #[default]
    EAM_None = 0,
    EAM_RH = 1,
    EAM_LH = 2,
    EAM_BoneSpecified = 3,
    EAM_AliasSpecified = 4,
    EAM_Trail = 5,
    EAM_RF = 6,
    EAM_LF = 7,
}

impl AttachOn {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::EAM_None,
            1 => Self::EAM_RH,
            2 => Self::EAM_LH,
            3 => Self::EAM_BoneSpecified,
            4 => Self::EAM_AliasSpecified,
            5 => Self::EAM_Trail,
            6 => Self::EAM_RF,
            7 => Self::EAM_LF,
            other => {
                log::warn!("skill.usk: EAttachMethod desconhecido {other}");
                Self::EAM_None
            }
        }
    }
}

/// The `SkillActionInfo` struct of `Engine.u`.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillActionRef {
    pub locate_effect: LocateEffect,
    pub specific_stage: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocateEffect {
    /// `EffectClass`, e.g. `LineageEffect.el_wind_strike_pr`.
    pub effect_class: String,
    pub attach_on: AttachOn,
    pub offset: [f32; 3],
    pub spawn_on_target: bool,
    pub on_multi_target: bool,
    pub size_scale: bool,
    pub spawn_delay: f32,
    pub relative_to_cylinder: bool,
    pub attach_bone_name: Option<String>,
    pub absolute: bool,
    pub use_character_rotation: bool,
}

impl Default for LocateEffect {
    fn default() -> Self {
        Self {
            effect_class: String::new(),
            attach_on: AttachOn::EAM_None,
            offset: [0.0; 3],
            spawn_on_target: false,
            on_multi_target: false,
            size_scale: false,
            spawn_delay: 0.0,
            relative_to_cylinder: true,
            attach_bone_name: None,
            absolute: false,
            use_character_rotation: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillVisualEffect {
    pub desc: Option<String>,
    pub casting: Vec<SkillActionRef>,
    pub channeling: Vec<SkillActionRef>,
    /// No effect of the real file writes `PreshotActions`.
    pub preshot: Vec<SkillActionRef>,
    pub shot: Vec<SkillActionRef>,
    pub explosion: Vec<SkillActionRef>,
    pub flying_time: Option<f32>,
}

/// Keyed by the lowercased `visual_effect` path of `skillgrp.dat`; lookups ignore case.
#[derive(Debug, Default)]
pub struct SkillVisualTable {
    effects: HashMap<String, SkillVisualEffect>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("leitura do skill.usk: {0}")]
    Read(#[from] io::Error),
    #[error("decifragem do skill.usk: {0:?}")]
    Crypto(l2_crypto::Error),
    #[error("pacote do skill.usk: {0:?}")]
    Package(#[from] ue2_package::Error),
    #[error("objeto {path} do skill.usk: {error:?}")]
    Object { path: String, error: ue2_assets::Error },
}

impl SkillVisualTable {
    pub fn load(client_root: &Path) -> Result<Self, Error> {
        let folder = client_root.join("animations");
        // the client's own file is `Skill.usk`, which only some file systems find by another case
        let path = crate::client::find_file_by_name(&folder, "skill.usk").unwrap_or_else(|| folder.join("skill.usk"));
        let raw = killer_platform::fs::read(&path)?;
        let plain = l2_crypto::decrypt_owned(raw, &path).map_err(Error::Crypto)?;
        Self::parse(&plain)
    }

    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let package = Package::parse(data)?;
        let mut effects = HashMap::new();
        for (index, export) in package.exports().iter().enumerate() {
            if !package.class_name(export).eq_ignore_ascii_case("SkillVisualEffect") {
                continue;
            }
            let path = package.object_path(ObjectRef::Export(index));
            let properties = object_properties(&package, data, export)
                .map_err(|error| Error::Object { path: path.clone(), error })?;
            let effect = effect_of(&package, data, &properties, &path);
            effects.insert(format!("{PACKAGE_NAME}.{path}").to_lowercase(), effect);
        }
        Ok(Self { effects })
    }

    pub fn get(&self, visual_effect: &str) -> Option<&SkillVisualEffect> {
        self.effects.get(&visual_effect.to_lowercase())
    }

    pub fn from_effects(effects: impl IntoIterator<Item = (String, SkillVisualEffect)>) -> Self {
        Self { effects: effects.into_iter().map(|(key, effect)| (key.to_lowercase(), effect)).collect() }
    }

    pub fn effects(&self) -> impl Iterator<Item = (&str, &SkillVisualEffect)> {
        self.effects.iter().map(|(key, effect)| (key.as_str(), effect))
    }

    pub fn len(&self) -> usize {
        self.effects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }
}

fn effect_of(package: &Package, data: &[u8], properties: &[Property<'_>], path: &str) -> SkillVisualEffect {
    let mut effect = SkillVisualEffect::default();
    for property in properties {
        let name = property.name;
        if name.eq_ignore_ascii_case("Desc") {
            effect.desc = property.name_value(package).map(str::to_owned);
        } else if name.eq_ignore_ascii_case("FlyingTime") {
            effect.flying_time = property.float();
        } else if let Some(elements) = property.structs(package) {
            fill_phase(&mut effect, name, elements, package, data, path);
        }
    }
    effect
}

fn fill_phase(
    effect: &mut SkillVisualEffect,
    name: &str,
    elements: Vec<Vec<Property<'_>>>,
    package: &Package,
    data: &[u8],
    path: &str,
) {
    let slot = if name.eq_ignore_ascii_case("CastingActions") {
        &mut effect.casting
    } else if name.eq_ignore_ascii_case("ChannelingActions") {
        &mut effect.channeling
    } else if name.eq_ignore_ascii_case("PreshotActions") {
        &mut effect.preshot
    } else if name.eq_ignore_ascii_case("ShotActions") {
        &mut effect.shot
    } else if name.eq_ignore_ascii_case("ExplosionActions") {
        &mut effect.explosion
    } else {
        return;
    };
    *slot = elements.iter().filter_map(|element| action_of(package, element, data, path)).collect();
}

fn action_of(package: &Package, element: &[Property<'_>], data: &[u8], path: &str) -> Option<SkillActionRef> {
    let reference = find(element, "Action").and_then(|action| action.object(package))?;
    let locate_effect = match reference {
        ObjectRef::Export(index)
            if package.class_name(&package.exports()[index]).eq_ignore_ascii_case("SkillAction_LocateEffect") =>
        {
            parse_locate_effect(package, data, &package.exports()[index])
        }
        ObjectRef::Export(index) => {
            let class = package.class_name(&package.exports()[index]);
            log::warn!("skill.usk: {path}: ação {} ({class}) sem leitor, ignorada", package.object_name(reference));
            None
        }
        reference => {
            log::warn!("skill.usk: {path}: ação {reference:?} sem leitor, ignorada");
            None
        }
    }?;
    let specific_stage = find(element, "SpecificStage").and_then(Property::int).unwrap_or(0);
    Some(SkillActionRef { locate_effect, specific_stage })
}

fn parse_locate_effect(package: &Package, data: &[u8], export: &Export) -> Option<LocateEffect> {
    let Ok(properties) = object_properties(package, data, export) else {
        log::warn!("skill.usk: objeto {} sem propriedades legíveis", package.name(export.name));
        return None;
    };
    let mut action = LocateEffect::default();
    for property in &properties {
        let name = property.name;
        if name.eq_ignore_ascii_case("EffectClass") {
            action.effect_class = match property.object(package) {
                Some(ObjectRef::Null) => String::new(),
                Some(reference) => package.object_path(reference),
                None => action.effect_class.clone(),
            };
        } else if name.eq_ignore_ascii_case("AttachOn") {
            action.attach_on = property.byte().map_or(AttachOn::EAM_None, AttachOn::from_byte);
        } else if name.eq_ignore_ascii_case("offset") {
            action.offset = property.vector().unwrap_or(action.offset);
        } else if name.eq_ignore_ascii_case("AttachBoneName") {
            action.attach_bone_name =
                property.name_value(package).map(str::to_owned).filter(|bone| !bone.eq_ignore_ascii_case("None"));
        } else if name.eq_ignore_ascii_case("SpawnDelay") {
            action.spawn_delay = property.float().unwrap_or(0.0);
        } else if name.eq_ignore_ascii_case("bOnMultiTarget") {
            action.on_multi_target = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bAbsolute") {
            action.absolute = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bUseCharacterRotation") {
            action.use_character_rotation = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bRelativeToCylinder") {
            action.relative_to_cylinder = property.bool().unwrap_or(true);
        } else if name.eq_ignore_ascii_case("bSpawnOnTarget") {
            action.spawn_on_target = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bSizeScale") {
            action.size_scale = property.bool().unwrap_or(false);
        }
    }
    Some(action)
}

/// What `LocateEffect::Notify` (Engine.dll) is called with: the acting actor and its aim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cast {
    /// The pawn while casting and shooting, the projectile at the explosion.
    pub ctx: Actor,
    pub aim: Option<Actor>,
    /// The aim is the pawn of `ctx` itself.
    pub self_aim: bool,
    pub projectile: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attach {
    /// `EAM_None` and `EAM_Trail`.
    World,
    Hand {
        left: bool,
        absolute: bool,
    },
    Bone {
        name: String,
        absolute: bool,
    },
    Alias {
        name: String,
        absolute: bool,
    },
    /// No action of the real `skill.usk` attaches to a foot, and the foot bones of the client's meshes are not mapped.
    Foot {
        left: bool,
        absolute: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub class: String,
    /// The aim hosts the emitter, not `ctx`: at the explosion `ctx` is a projectile with no mesh to attach to.
    pub on_target: bool,
    /// Host location plus the offset, scaled by the host's collision cylinder and turned by `rotation`.
    pub location: Vec3,
    pub rotation: [i32; 3],
    pub attach: Attach,
    /// The offset scaled but not turned: bone space already turns with the pawn (INFERRED; `bAbsolute` is not modelled).
    pub relative: Vec3,
    /// `bSizeScale`: the aim's `CollisionRadius` over 9.0 (a constant of the DLL); `None` when not above 0.0001.
    pub size: Option<f32>,
    /// `SpawnDelay` as written in the file, see `timing`.
    pub delay: f32,
}

/// `LocateEffect::Notify` (Engine.dll). The host is the aim when the action spawns on the target, so a cast
/// without a target notifies nothing. The rotation is the host's when the action asks for the character's, then
/// the context's for a projectile, the direction to the aim, or zero.
pub fn place(action: &LocateEffect, cast: &Cast) -> Option<Placement> {
    if action.effect_class.is_empty() {
        return None;
    }
    let host = if action.spawn_on_target { cast.aim? } else { cast.ctx };
    let rotation = if action.use_character_rotation {
        host.rotation
    } else if cast.projectile {
        cast.ctx.rotation
    } else if cast.aim.is_some() && !cast.self_aim {
        vector_rotation(cast.aim.map(|aim| aim.position).unwrap_or_default() - cast.ctx.position)
    } else {
        [0, 0, 0]
    };
    let mut offset = action.offset;
    if action.relative_to_cylinder {
        offset[0] *= host.radius;
        offset[1] *= host.radius;
        offset[2] *= host.height;
    }
    let turned = transform_vector_by(offset, &coords_mul_rotator(&Coords::UNIT, rotation));
    let size = if action.size_scale {
        let scale = cast.aim.map_or(0.0, |aim| f64::from(aim.radius) / 9.0);
        (scale > 0.0001).then_some(scale as f32)
    } else {
        None
    };
    Some(Placement {
        class: action.effect_class.clone(),
        on_target: action.spawn_on_target,
        location: host.position + Vec3::new(turned[0], turned[1], turned[2]),
        rotation,
        attach: attach_of(action),
        relative: Vec3::new(offset[0], offset[1], offset[2]),
        size,
        delay: action.spawn_delay,
    })
}

fn attach_of(action: &LocateEffect) -> Attach {
    let absolute = action.absolute;
    let bone_name = action.attach_bone_name.clone().filter(|name| !name.is_empty());
    match action.attach_on {
        AttachOn::EAM_RH => Attach::Hand { left: false, absolute },
        AttachOn::EAM_LH => Attach::Hand { left: true, absolute },
        AttachOn::EAM_BoneSpecified => bone_name.map_or(Attach::World, |name| Attach::Bone { name, absolute }),
        AttachOn::EAM_AliasSpecified => bone_name.map_or(Attach::World, |name| Attach::Alias { name, absolute }),
        AttachOn::EAM_RF => Attach::Foot { left: false, absolute },
        AttachOn::EAM_LF => Attach::Foot { left: true, absolute },
        AttachOn::EAM_None | AttachOn::EAM_Trail => Attach::World,
    }
}

/// What `LocateEffect::Notify` (Engine.dll, 0x104ecd5a) makes of `SpawnDelay` in a cast of `cast_time` seconds: how
/// long the emitter waits, and the life it is told to have. A negative delay counts back from the end of the cast. A
/// life of zero leaves the choice to the trigger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub delay: f32,
    pub life: f32,
}

pub fn timing(spawn_delay: f32, cast_time: f32) -> Timing {
    let delay = if spawn_delay < 0.0 { cast_time + spawn_delay } else { spawn_delay };
    if delay > 0.0 {
        Timing { delay, life: cast_time - delay }
    } else {
        Timing { delay: 0.0, life: if spawn_delay == 0.0 { 0.0 } else { cast_time } }
    }
}

const CHANNEL_STYLE: i32 = 13;
const CHANNEL_SPARE: f32 = 0.466_666_67;

/// The life `TriggerCasting` hands `AdjustParticleLife`; `None` for a skill without a cast time.
pub fn cast_life(timing: Timing, cast_time: f32, cast_style: i32) -> Option<f32> {
    let life = match timing.life {
        0.0 if cast_style == CHANNEL_STYLE => cast_time - CHANNEL_SPARE,
        0.0 => cast_time + 0.2,
        life => life,
    };
    // An effect that only starts after the cast would get a negative life; the engine lets the particles wrap.
    (cast_time > 0.0 && life > 0.0).then_some(life)
}

/// `TriggerChanneling`: the same after the `intro` seconds of the first animation of the cast.
pub fn channel_life(timing: Timing, cast_time: f32, intro: f32) -> Option<f32> {
    let life = if timing.life == 0.0 { cast_time - intro + CHANNEL_SPARE } else { timing.life };
    (cast_time > 0.0 && life > 0.0).then_some(life)
}

/// What `TriggerChanneling` does to an emitter that begins with a beam: the beam ends at the caster and is renewed for
/// `life` seconds. The engine names the caster as the end; here it is the point where they stand, as nobody walks
/// while casting.
pub fn aim_beam(emitter: &mut ue2_level::Emitter, end: Vec3, life: f32) -> bool {
    let Some(sprite) = emitter.sprites.first_mut() else { return false };
    let Some(beam) = &mut sprite.beam else { return false };
    beam.endpoint_by = BEAM_END_AT_POINT;
    beam.endpoints = vec![ue2_level::BeamEndpoint { actor_tag: None, offset: end.to_array().map(|at| [at, at]), weight: 1.0 }];
    sprite.max_particles = (sprite.initial_particles_per_second * life).max(0.0) as u32;
    true
}

const BEAM_END_AT_POINT: u8 = 5;

/// `TriggerCasting` (Engine.dll): one notify per casting action.
pub fn cast(visual: &SkillVisualEffect, cast: &Cast) -> Vec<Placement> {
    visual.casting.iter().filter_map(|action| place(&action.locate_effect, cast)).collect()
}

/// What one shot action of `TriggerShot` (Engine.dll) becomes. An attached emitter never flies, as in the
/// hard-coded `SkillEffectShot`.
#[derive(Clone, Debug, PartialEq)]
pub enum Shot {
    /// `bOnMultiTarget` with an area: one emitter per target, paired with its index in `area`.
    Spread(Vec<(usize, Placement)>),
    /// The emitter flies to the target as the skill projectile and runs the explosion on its hit. `flying_time` is
    /// `None` when the class's own projectile physics flies it (INFERRED: the reader of `FlyingTime` was not found
    /// in the DLL).
    Flies { placement: Placement, flying_time: Option<f32> },
    /// A class with no `FlyingTime` that is not a projectile (INFERRED; most `*_ta` on-target effects): it stands
    /// where it was placed and the explosion actions run along with it.
    Landed { placement: Placement, explosion: Vec<(Option<usize>, Placement)> },
}

/// `TriggerShot` (Engine.dll). `area` holds the targets of MagicSkillLaunched; `class_flies` says whether a class
/// is a projectile, asked only when the effect has no `FlyingTime`.
pub fn shot(visual: &SkillVisualEffect, cast: &Cast, area: &[Cast], class_flies: &impl Fn(&str) -> bool) -> Vec<Shot> {
    let mut out = Vec::new();
    for action in &visual.shot {
        // `SpecificStage` is 0 on all 524 actions of the real file
        if action.specific_stage != 0 {
            continue;
        }
        if action.locate_effect.on_multi_target && !area.is_empty() {
            let at = area
                .iter()
                .enumerate()
                .filter_map(|(index, target)| place(&action.locate_effect, target).map(|placed| (index, placed)))
                .collect();
            out.push(Shot::Spread(at));
            continue;
        }
        let Some(placement) = place(&action.locate_effect, cast) else { continue };
        let flies = placement.attach == Attach::World
            && !cast.self_aim
            && (visual.flying_time.is_some() || class_flies(&placement.class));
        out.push(if flies {
            Shot::Flies { placement, flying_time: visual.flying_time }
        } else {
            Shot::Landed { placement, explosion: explosion(visual, cast, area) }
        });
    }
    out
}

/// `TriggerExplosion` (Engine.dll): a multi-target action notifies once per target of `area` (`Some(index)`), any
/// other once for the hit (`None`).
pub fn explosion(visual: &SkillVisualEffect, aim: &Cast, area: &[Cast]) -> Vec<(Option<usize>, Placement)> {
    let mut out = Vec::new();
    for action in &visual.explosion {
        if action.locate_effect.on_multi_target && !area.is_empty() {
            out.extend(area.iter().enumerate().filter_map(|(index, target)| {
                place(&action.locate_effect, target).map(|placed| (Some(index), placed))
            }));
            continue;
        }
        let Some(placed) = place(&action.locate_effect, aim) else { continue };
        out.push((None, placed));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spawn_delay_moves_the_effect_inside_the_cast_and_a_negative_one_counts_back_from_its_end() {
        assert_eq!(timing(0.0, 4.0), Timing { delay: 0.0, life: 0.0 });
        assert_eq!(timing(1.0, 4.0), Timing { delay: 1.0, life: 3.0 });
        assert_eq!(timing(-1.0, 4.0), Timing { delay: 3.0, life: 1.0 });
        assert_eq!(timing(-5.0, 4.0), Timing { delay: 0.0, life: 4.0 });
        assert_eq!(cast_life(timing(0.0, 4.0), 4.0, 1), Some(4.2));
        assert_eq!(cast_life(timing(0.0, 4.0), 4.0, 13), Some(4.0 - CHANNEL_SPARE));
        assert_eq!(cast_life(timing(1.0, 4.0), 4.0, 13), Some(3.0));
        assert_eq!(cast_life(timing(360.0, 4.0), 4.0, 1), None);
        assert_eq!(cast_life(timing(0.0, 0.0), 0.0, 1), None);
        assert_eq!(channel_life(timing(0.0, 15.0), 15.0, 1.0), Some(14.0 + CHANNEL_SPARE));
    }

    const BYTE: u8 = 1;
    const INT: u8 = 2;
    const FLOAT: u8 = 4;
    const OBJECT: u8 = 5;
    const ARRAY: u8 = 9;
    const STRUCT: u8 = 10;
    const CLASS_KIND: u8 = 8;

    const NAMES: [&str; 37] = [
        "None",
        "SkillVisualEffect",
        "SkillAction_LocateEffect",
        "SkillAction_SwordTrail",
        "Engine",
        "Core",
        "Class",
        "Package",
        "LineageEffect",
        "Effect",
        "wh_heal_ca",
        "Vector",
        "offset",
        "Desc",
        "CastingActions",
        "ShotActions",
        "FlyingTime",
        "AttachOn",
        "AttachBoneName",
        "bAbsolute",
        "SpawnDelay",
        "bUseCharacterRotation",
        "bRelativeToCylinder",
        "bSpawnOnTarget",
        "bSizeScale",
        "bOnMultiTarget",
        "SpecificStage",
        "Action",
        "EffectClass",
        "half",
        "1012",
        "401",
        "trails",
        "trail",
        "defaults",
        "locates",
        "poison",
    ];

    fn index(name: &str) -> usize {
        NAMES.iter().position(|known| *known == name).unwrap_or_else(|| panic!("nome do fixture {name}"))
    }

    /// Compact index of `ue2-core`: 6 bits on the first byte (0x80 signs, 0x40 continues), then 7 per byte.
    fn compact(value: i32) -> Vec<u8> {
        let (negative, magnitude) = (value < 0, value.unsigned_abs());
        let mut out = Vec::new();
        let mut more = magnitude > 0x3F;
        out.push(((magnitude & 0x3F) as u8) | (u8::from(more) * 0x40) | (u8::from(negative) * 0x80));
        let mut rest = magnitude >> 6;
        while more {
            more = rest >> 7 > 0;
            let mut byte = (rest & 0x7F) as u8;
            if more {
                byte |= 0x80;
            }
            out.push(byte);
            rest >>= 7;
        }
        out
    }

    fn name_entry(name: &str) -> Vec<u8> {
        let mut out = compact(name.len() as i32 + 1);
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn name_value(name: &str, value: &str) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push(0x06);
        out.extend(compact(index(value) as i32));
        out
    }

    /// A bool carries its value in the high bit of the tag and has no value bytes.
    fn bool_value(name: &str, value: bool) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push(if value { 0x83 } else { 0x03 });
        out
    }

    fn float_value(name: &str, value: f32) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push((2 << 4) | FLOAT);
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    fn byte_value(name: &str, value: u8) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push(BYTE);
        out.push(value);
        out
    }

    /// The real file gives every object reference of these structs a two-byte window.
    fn class_value(name: &str, reference: i32) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push((1 << 4) | CLASS_KIND);
        out.extend(object_window(reference));
        out
    }

    fn object_window(value: i32) -> Vec<u8> {
        let mut out = compact(value);
        out.resize(2, 0);
        out
    }

    fn vector_value(name: &str, vector: [f32; 3]) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push((3 << 4) | STRUCT);
        out.extend(compact(index("Vector") as i32));
        for axis in vector {
            out.extend_from_slice(&axis.to_le_bytes());
        }
        out
    }

    fn element(action: i32, stage: i32) -> Vec<u8> {
        let mut out = compact(index("Action") as i32);
        out.push((1 << 4) | OBJECT);
        out.extend(object_window(action));
        out.extend(compact(index("SpecificStage") as i32));
        out.push((2 << 4) | INT);
        out.extend_from_slice(&stage.to_le_bytes());
        out.push(0);
        out
    }

    fn actions_array(name: &str, elements: &[(i32, i32)]) -> Vec<u8> {
        let mut payload = compact(elements.len() as i32);
        for (action, stage) in elements {
            payload.extend(element(*action, *stage));
        }
        let mut out = compact(index(name) as i32);
        out.push((5 << 4) | ARRAY);
        out.push(payload.len() as u8);
        out.extend(payload);
        out
    }

    struct Exported {
        class: i32,
        outer: i32,
        name: usize,
        serial: Vec<u8>,
    }

    impl Exported {
        fn null(name: usize) -> Self {
            Self { class: 0, outer: 0, name, serial: Vec::new() }
        }

        fn class(class: i32, outer: i32, name: usize, serial: Vec<u8>) -> Self {
            Self { class, outer, name, serial }
        }
    }

    fn package_bytes(imports: &[([usize; 2], i32, usize)], exports: &[Exported]) -> Vec<u8> {
        let mut names_blob = Vec::new();
        for name in NAMES {
            names_blob.extend(name_entry(name));
        }
        let mut serial = Vec::new();
        let mut serial_offsets = Vec::new();
        for exported in exports {
            serial_offsets.push(serial.len());
            serial.extend_from_slice(&exported.serial);
        }
        let mut exports_blob = Vec::new();
        for (exported, serial_offset) in exports.iter().zip(&serial_offsets) {
            exports_blob.extend(compact(exported.class));
            exports_blob.extend(compact(0)); // super class
            exports_blob.extend_from_slice(&exported.outer.to_le_bytes());
            exports_blob.extend(compact(exported.name as i32));
            exports_blob.extend_from_slice(&0u32.to_le_bytes()); // flags
            exports_blob.extend(compact(exported.serial.len() as i32));
            if !exported.serial.is_empty() {
                // serial offsets are absolute: header, names, then the serial bytes
                exports_blob.extend(compact((12 + 24 + names_blob.len() + serial_offset) as i32));
            }
        }
        let mut imports_blob = Vec::new();
        for ([class_package, class_name], outer, name) in imports {
            imports_blob.extend(compact(*class_package as i32));
            imports_blob.extend(compact(*class_name as i32));
            imports_blob.extend_from_slice(&outer.to_le_bytes());
            imports_blob.extend(compact(*name as i32));
        }
        let name_offset = 12 + 24;
        let export_offset = name_offset + names_blob.len() + serial.len();
        let import_offset = export_offset + exports_blob.len();
        let mut header = 0x9E2A83C1u32.to_le_bytes().to_vec();
        header.extend_from_slice(&123u16.to_le_bytes());
        header.extend_from_slice(&28u16.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        header.extend_from_slice(&(NAMES.len() as u32).to_le_bytes());
        header.extend_from_slice(&(name_offset as u32).to_le_bytes());
        header.extend_from_slice(&(exports.len() as u32).to_le_bytes());
        header.extend_from_slice(&(export_offset as u32).to_le_bytes());
        header.extend_from_slice(&(imports.len() as u32).to_le_bytes());
        header.extend_from_slice(&(import_offset as u32).to_le_bytes());
        [header.as_slice(), &names_blob, &serial, &exports_blob, &imports_blob].concat()
    }

    fn fixture() -> Vec<u8> {
        let healed = index("wh_heal_ca");
        let imports: [([usize; 2], i32, usize); 5] = [
            ([index("Engine"), index("Class")], 0, index("SkillVisualEffect")),
            ([index("Engine"), index("Class")], 0, index("SkillAction_LocateEffect")),
            ([index("Engine"), index("Class")], 0, index("SkillAction_SwordTrail")),
            ([index("Core"), index("Package")], 0, index("LineageEffect")),
            ([index("LineageEffect"), index("Effect")], -4, healed),
        ];
        let (group, _cure, trail, defaults, locates, _judgement) = (0usize, 1usize, 2usize, 3usize, 4usize, 5usize);
        let element_defaults = [(defaults as i32 + 1, 0)];
        let mut defaults_serial = class_value("EffectClass", -5);
        defaults_serial.push(0);
        let mut locates_serial = class_value("EffectClass", -5);
        locates_serial.extend(byte_value("AttachOn", 3));
        locates_serial.extend(name_value("AttachBoneName", "trails"));
        locates_serial.extend(bool_value("bAbsolute", true));
        locates_serial.extend(float_value("SpawnDelay", 2.5));
        locates_serial.extend(bool_value("bUseCharacterRotation", true));
        locates_serial.extend(vector_value("offset", [1.0, -1.0, 0.5]));
        locates_serial.extend(bool_value("bRelativeToCylinder", false));
        locates_serial.extend(bool_value("bSpawnOnTarget", true));
        locates_serial.extend(bool_value("bSizeScale", true));
        locates_serial.extend(bool_value("bOnMultiTarget", true));
        locates_serial.push(0);
        let mut cure_serial = name_value("Desc", "poison");
        cure_serial.extend(actions_array("CastingActions", &element_defaults));
        cure_serial.push(0);
        let casting = [(locates as i32 + 1, 7), (defaults as i32 + 1, 0), (trail as i32 + 1, 0)];
        let mut judgement_serial = actions_array("CastingActions", &casting);
        judgement_serial.extend(actions_array("ShotActions", &[(locates as i32 + 1, 7)]));
        judgement_serial.extend(float_value("FlyingTime", 3.5));
        judgement_serial.push(0);
        let exports = [
            Exported::null(index("half")),
            Exported::class(-1, group as i32 + 1, index("1012"), cure_serial),
            Exported::class(-3, group as i32 + 1, index("trail"), Vec::new()),
            Exported::class(-2, group as i32 + 1, index("defaults"), defaults_serial),
            Exported::class(-2, group as i32 + 1, index("locates"), locates_serial),
            Exported::class(-1, group as i32 + 1, index("401"), judgement_serial),
        ];
        package_bytes(&imports, &exports)
    }

    #[test]
    fn bytes_that_are_not_a_package_fail_to_parse() {
        assert!(matches!(SkillVisualTable::parse(&[1u8, 2, 3, 4]), Err(Error::Package(_))));
    }

    #[test]
    fn effects_are_keyed_by_the_lowercase_package_group_and_object() {
        let table = SkillVisualTable::parse(&fixture()).unwrap();
        assert_eq!(table.len(), 2);
        assert!(table.get("skill.half.1012").is_some());
        assert!(table.get("skill.half.401").is_some());
        assert!(table.get("skill.half.trouble").is_none());
        assert!(table.get("half.1012").is_none());
    }

    #[test]
    fn an_effect_with_one_casting_action_keeps_the_defaults_of_engine_u() {
        let table = SkillVisualTable::parse(&fixture()).unwrap();
        let cure = table.get("SKILL.HALF.1012").expect("skill.half.1012");
        assert_eq!(cure.desc.as_deref(), Some("poison"));
        assert_eq!(cure.flying_time, None);
        assert!(cure.shot.is_empty() && cure.explosion.is_empty() && cure.channeling.is_empty());
        assert!(cure.preshot.is_empty());
        assert_eq!(cure.casting.len(), 1);
        assert_eq!(cure.casting[0].specific_stage, 0);
        assert_eq!(
            cure.casting[0].locate_effect,
            LocateEffect { effect_class: "LineageEffect.wh_heal_ca".to_owned(), ..LocateEffect::default() }
        );
    }

    #[test]
    fn the_judgement_effect_decodes_two_casting_actions_and_skips_the_unknown_class() {
        let table = SkillVisualTable::parse(&fixture()).unwrap();
        let judgement = table.get("skill.half.401").expect("skill.half.401");
        assert_eq!(judgement.flying_time, Some(3.5));
        assert_eq!(judgement.casting.len(), 2);
        assert_eq!(judgement.shot.len(), 1);
        assert!(judgement.channeling.is_empty() && judgement.explosion.is_empty() && judgement.preshot.is_empty());
        let first = &judgement.casting[0];
        assert_eq!(first.specific_stage, 7);
        let located = &first.locate_effect;
        assert_eq!(located.effect_class, "LineageEffect.wh_heal_ca");
        assert_eq!(located.attach_on, AttachOn::EAM_BoneSpecified);
        assert_eq!(located.spawn_delay, 2.5);
        assert_eq!(located.offset, [1.0, -1.0, 0.5]);
        assert_eq!(located.attach_bone_name.as_deref(), Some("trails"));
        assert!(located.spawn_on_target && located.size_scale && located.on_multi_target);
        assert!(located.absolute && located.use_character_rotation && !located.relative_to_cylinder);
        assert_eq!(judgement.shot[0].locate_effect, *located);
        let second = &judgement.casting[1];
        assert_eq!(second.specific_stage, 0);
        assert_eq!(
            second.locate_effect,
            LocateEffect { effect_class: "LineageEffect.wh_heal_ca".to_owned(), ..LocateEffect::default() }
        );
    }

    fn pawn(x: f32, y: f32, radius: f32) -> Actor {
        Actor {
            position: Vec3::new(x, y, 300.0),
            rotation: [0, 16384, 0],
            radius,
            height: 40.0,
            aim: [0, 0, 0],
            skill_rate: 1.0,
            draw_scale: 1.0,
            mesh_origin_z: None,
            mover: None,
        }
    }

    fn notify(spawn_on_target: bool) -> LocateEffect {
        LocateEffect {
            effect_class: "LineageEffect.test_ta".into(),
            offset: [1.0, 2.0, 3.0],
            spawn_on_target,
            ..LocateEffect::default()
        }
    }

    fn acting(ctx: Actor, aim: Option<Actor>, self_aim: bool) -> Cast {
        Cast { ctx, aim, self_aim, projectile: false }
    }

    #[test]
    fn the_host_of_a_notify_is_the_target_only_when_the_action_spawns_on_it() {
        let caster = pawn(100.0, 200.0, 20.0);
        let aim = pawn(100.0, 700.0, 30.0);
        let near = |location: Vec3, want: Vec3| (location - want).length() < 0.05;
        let at_caster = place(&notify(false), &acting(caster, Some(aim), false)).unwrap();
        // offset [1, 2, 3] scales to [20, 40, 120] and the caster's facing turns x onto +y, y onto -x
        assert!(near(at_caster.location, caster.position + Vec3::new(-40.0, 20.0, 120.0)), "{}", at_caster.location);
        let at_target = place(&notify(true), &acting(caster, Some(aim), false)).unwrap();
        assert!(near(at_target.location, aim.position + Vec3::new(-60.0, 30.0, 120.0)), "{}", at_target.location);
    }

    #[test]
    fn the_rotation_is_the_host_s_the_projectile_s_the_aim_s_or_zero() {
        let caster = pawn(100.0, 200.0, 20.0);
        let aim = pawn(200.0, 100.0, 30.0);
        let turned = vector_rotation(aim.position - caster.position);
        let own =
            place(&LocateEffect { use_character_rotation: true, ..notify(true) }, &acting(caster, Some(aim), false))
                .unwrap();
        assert_eq!(own.rotation, [0, 16384, 0]);
        let to_aim = place(&notify(false), &acting(caster, Some(aim), false)).unwrap();
        assert_eq!(to_aim.rotation, turned);
        let aimed_at_self = place(&notify(false), &acting(caster, Some(caster), true)).unwrap();
        assert_eq!(aimed_at_self.rotation, [0, 0, 0]);
        let aimed_nowhere = place(&notify(false), &acting(caster, None, false)).unwrap();
        assert_eq!(aimed_nowhere.location, caster.position + Vec3::new(20.0, 40.0, 120.0));
        let projectile = Cast { ctx: caster, aim: Some(aim), self_aim: false, projectile: true };
        let shot = place(&notify(false), &projectile).unwrap();
        assert_eq!(shot.location, caster.position + Vec3::new(-40.0, 20.0, 120.0));
        assert_eq!(shot.rotation, [0, 16384, 0]);
    }

    #[test]
    fn the_offset_of_a_notify_scales_with_the_cylinder_unless_the_action_says_otherwise() {
        let caster = pawn(100.0, 200.0, 20.0);
        let absolute =
            place(&LocateEffect { relative_to_cylinder: false, ..notify(false) }, &acting(caster, None, false))
                .unwrap();
        assert_eq!(absolute.location, caster.position + Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(absolute.relative, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(absolute.attach, Attach::World);
    }

    #[test]
    fn the_size_scale_of_a_notify_is_the_ninth_of_the_aim_s_radius() {
        let caster = pawn(100.0, 200.0, 20.0);
        let small = place(
            &LocateEffect { size_scale: true, ..notify(false) },
            &acting(caster, Some(pawn(0.0, 0.0, 27.0)), false),
        )
        .unwrap();
        assert_eq!(small.size, Some(3.0));
        let large = place(&LocateEffect { size_scale: true, ..notify(false) }, &acting(caster, None, false)).unwrap();
        assert_eq!(large.size, None);
        let unmeasured = place(&notify(false), &acting(caster, Some(pawn(0.0, 0.0, 27.0)), false)).unwrap();
        assert_eq!(unmeasured.size, None);
    }

    #[test]
    fn every_attach_method_leaves_the_emitter_where_its_enum_says() {
        let caster = pawn(100.0, 200.0, 20.0);
        let attached = |attach_on: AttachOn, bone: Option<&str>, absolute: bool| {
            place(
                &LocateEffect { attach_on, attach_bone_name: bone.map(str::to_owned), absolute, ..notify(false) },
                &acting(caster, None, false),
            )
            .unwrap()
            .attach
        };
        assert_eq!(attached(AttachOn::EAM_RH, Some("x"), false), Attach::Hand { left: false, absolute: false });
        assert_eq!(attached(AttachOn::EAM_LH, Some("x"), true), Attach::Hand { left: true, absolute: true });
        assert_eq!(
            attached(AttachOn::EAM_BoneSpecified, Some("spine"), true),
            Attach::Bone { name: "spine".into(), absolute: true }
        );
        assert_eq!(
            attached(AttachOn::EAM_AliasSpecified, Some("e_bone"), false),
            Attach::Alias { name: "e_bone".into(), absolute: false }
        );
        assert_eq!(attached(AttachOn::EAM_Trail, None, false), Attach::World);
        assert_eq!(attached(AttachOn::EAM_RF, Some("foot"), false), Attach::Foot { left: false, absolute: false });
        assert_eq!(attached(AttachOn::EAM_LF, Some("foot"), false), Attach::Foot { left: true, absolute: false });
        assert_eq!(attached(AttachOn::EAM_None, None, false), Attach::World);
        assert_eq!(attached(AttachOn::EAM_BoneSpecified, None, false), Attach::World);
        let classless = LocateEffect { effect_class: String::new(), ..notify(false) };
        assert_eq!(place(&classless, &acting(caster, None, false)), None);
        assert_eq!(place(&notify(true), &acting(caster, None, false)), None);
    }

    #[test]
    fn the_shot_of_a_multi_target_action_spreads_over_the_cast_s_area_and_quits() {
        let caster = pawn(100.0, 200.0, 20.0);
        let targets = [pawn(500.0, 0.0, 30.0), pawn(600.0, 0.0, 30.0), pawn(700.0, 0.0, 30.0)];
        let area: Vec<Cast> = targets
            .iter()
            .map(|target| Cast { ctx: caster, aim: Some(*target), self_aim: false, projectile: false })
            .collect();
        let action = LocateEffect {
            effect_class: "LineageEffect.test_ta".into(),
            spawn_on_target: true,
            on_multi_target: true,
            ..LocateEffect::default()
        };
        let visual = SkillVisualEffect {
            shot: vec![SkillActionRef { locate_effect: action, specific_stage: 0 }],
            ..SkillVisualEffect::default()
        };
        let cast = acting(caster, Some(pawn(0.0, 0.0, 30.0)), false);
        let outcomes = shot(&visual, &cast, &area, &|_| false);
        let [Shot::Spread(at)] = outcomes.as_slice() else { panic!("{outcomes:?}") };
        assert_eq!(at.len(), 3);
        for ((position, (index, placement)), target) in at.iter().enumerate().zip(&targets) {
            assert_eq!(*index, position, "o índice marca o alvo da área que hospedou o emissor");
            assert_eq!(placement.location, target.position, "{placement:?}");
            assert_eq!(placement.attach, Attach::World);
        }
    }

    #[test]
    fn the_shot_of_the_cast_target_flies_or_lands_only_where_the_class_and_the_file_agree() {
        let caster = pawn(100.0, 200.0, 20.0);
        let aim = pawn(900.0, 0.0, 30.0);
        let cast = acting(caster, Some(aim), false);
        let action = LocateEffect {
            effect_class: "LineageEffect.test_ta".into(),
            spawn_on_target: true,
            ..LocateEffect::default()
        };
        let explosion_action = LocateEffect {
            effect_class: "LineageEffect.test_boom".into(),
            spawn_on_target: true,
            ..LocateEffect::default()
        };
        let visual = |flying_time: Option<f32>, shot: &LocateEffect| SkillVisualEffect {
            flying_time,
            shot: vec![SkillActionRef { locate_effect: shot.clone(), specific_stage: 0 }],
            explosion: vec![SkillActionRef { locate_effect: explosion_action.clone(), specific_stage: 0 }],
            ..SkillVisualEffect::default()
        };
        let late = SkillVisualEffect {
            shot: vec![SkillActionRef { locate_effect: action.clone(), specific_stage: 7 }],
            ..SkillVisualEffect::default()
        };
        assert!(shot(&late, &cast, &[], &|_| false).is_empty());
        let flying_no_time = shot(&visual(None, &action), &cast, &[], &|_| true);
        let [Shot::Flies { placement, flying_time }] = flying_no_time.as_slice() else { panic!("{flying_no_time:?}") };
        assert_eq!(flying_time, &None);
        assert_eq!(placement.location, aim.position);
        assert_eq!(placement.rotation, vector_rotation(aim.position - caster.position));
        let landed = shot(&visual(None, &action), &cast, &[], &|_| false);
        let [Shot::Landed { placement, explosion }] = landed.as_slice() else { panic!("{landed:?}") };
        assert_eq!(placement.class, "LineageEffect.test_ta");
        assert_eq!(explosion.len(), 1);
        assert_eq!(explosion[0].1.class, "LineageEffect.test_boom");
        assert_eq!(explosion[0].1.location, placement.location, "the explosion lands on the target as well");
        let flying_by_time = shot(&visual(Some(0.4), &action), &cast, &[], &|_| false);
        let [Shot::Flies { flying_time, .. }] = flying_by_time.as_slice() else { panic!("{flying_by_time:?}") };
        assert_eq!(flying_time, &Some(0.4));
        let self_cast = acting(caster, Some(caster), true);
        let self_shot = shot(&visual(Some(0.4), &action), &self_cast, &[], &|_| true);
        assert!(matches!(self_shot.as_slice(), [Shot::Landed { .. }]), "{self_shot:?}");
    }

    #[test]
    fn the_explosion_of_a_multi_target_action_reaches_every_target_of_the_area() {
        let projectile =
            Cast { ctx: pawn(100.0, 200.0, 0.0), aim: Some(pawn(900.0, 0.0, 30.0)), self_aim: false, projectile: true };
        let targets = [pawn(500.0, 0.0, 30.0), pawn(600.0, 0.0, 30.0)];
        let area: Vec<Cast> = targets
            .iter()
            .map(|target| Cast { ctx: projectile.ctx, aim: Some(*target), self_aim: false, projectile: true })
            .collect();
        let multi = LocateEffect {
            effect_class: "LineageEffect.test_boom".into(),
            spawn_on_target: true,
            on_multi_target: true,
            ..LocateEffect::default()
        };
        let solo = LocateEffect {
            effect_class: "LineageEffect.test_boom".into(),
            spawn_on_target: true,
            ..LocateEffect::default()
        };
        let visual = SkillVisualEffect {
            explosion: vec![
                SkillActionRef { locate_effect: multi, specific_stage: 0 },
                SkillActionRef { locate_effect: solo, specific_stage: 0 },
            ],
            ..SkillVisualEffect::default()
        };
        let placements = explosion(&visual, &projectile, &area);
        assert_eq!(placements.len(), 3);
        assert_eq!(placements[0].1.location, targets[0].position);
        assert_eq!(placements[1].1.location, targets[1].position);
        assert_eq!(placements[2].1.location, projectile.aim.unwrap().position);
        assert_eq!(placements[0].0, Some(0));
        assert_eq!(placements[1].0, Some(1));
        assert_eq!(placements[2].0, None);
        assert_eq!(explosion(&visual, &projectile, &[]).len(), 2);
    }

    #[test]
    #[ignore = "needs a client with skill.usk, which the 2007 Interlude client doesn't have"]
    fn the_real_client_spreads_1235_on_its_targets_and_flies_1237_for_its_0_4_seconds() {
        use std::path::PathBuf;
        let root = PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
        let table = SkillVisualTable::load(&root).expect("skill.usk");
        let named = |suffix: &str| table.effects().find(|(key, _)| key.ends_with(suffix)).expect(suffix).1.clone();
        let caster = pawn(0.0, 0.0, 20.0);
        let targets = [pawn(500.0, 0.0, 30.0), pawn(600.0, 0.0, 30.0), pawn(700.0, 0.0, 30.0)];
        let area: Vec<Cast> = targets
            .iter()
            .map(|target| Cast { ctx: caster, aim: Some(*target), self_aim: false, projectile: false })
            .collect();
        let cast = acting(caster, Some(pawn(500.0, 0.0, 30.0)), false);
        // 1235: `offset` [0, 0, -1] of the file times the 40 of height puts each emitter below its target
        let spread = named(".1235");
        let outcomes = shot(&spread, &cast, &area, &|_| false);
        let [Shot::Spread(at)] = outcomes.as_slice() else { panic!("{outcomes:?}") };
        assert_eq!(at.len(), targets.len());
        for ((_, placement), target) in at.iter().zip(&targets) {
            assert_eq!(placement.class, "LineageEffect.el_hydro_blast_ta");
            assert_eq!(placement.attach, Attach::World);
            assert!(
                (placement.location.x - target.position.x).abs() < 1e-3
                    && (placement.location.y - target.position.y).abs() < 1e-3,
                "{placement:?}"
            );
            assert!((placement.location.z - (target.position.z - target.height)).abs() < 1e-3, "{placement:?}");
        }
        let flight = named(".1237");
        assert_eq!(flight.flying_time, Some(0.4));
        let outcomes = shot(&flight, &cast, &[], &|_| false);
        let [Shot::Flies { flying_time, placement }] = outcomes.as_slice() else { panic!("{outcomes:?}") };
        assert_eq!(*flying_time, Some(0.4));
        assert_eq!(placement.attach, Attach::World);
        let aim = pawn(500.0, 0.0, 30.0);
        let projectile = Cast { ctx: caster, aim: Some(aim), self_aim: false, projectile: true };
        let landed = explosion(&flight, &projectile, &[]);
        assert_eq!(landed.len(), 1, "{landed:?}");
        let (at, boom) = &landed[0];
        assert_eq!(*at, None, "the single explosion notify ran for the hit");
        assert!((boom.location - aim.position).length() < 80.0, "{boom:?}");
    }
}
