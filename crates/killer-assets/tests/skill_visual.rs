//! The real `animations/skill.usk` of the client folder, read by `skill_visual`.

use killer_assets::skill_visual::{self, SkillVisualEffect};
use std::path::PathBuf;

fn interlude_client() -> PathBuf {
    PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"))
}

fn phases(effect: &SkillVisualEffect) -> [&[skill_visual::SkillActionRef]; 5] {
    [&effect.casting, &effect.channeling, &effect.preshot, &effect.shot, &effect.explosion]
}

#[test]
#[ignore = "needs a client with skill.usk, which the 2007 Interlude client doesn't have"]
fn the_interlude_client_skill_usk_loads_with_the_expected_shape() {
    let table = skill_visual::SkillVisualTable::load(&interlude_client()).expect("skill.usk");
    assert_eq!(table.len(), 244);
    let mut casting = 0;
    let mut shot = 0;
    let mut explosion = 0;
    let mut channeling = 0;
    let mut flying = 0;
    let mut actions = 0;
    let mut empty_classes = 0;
    for (_key, effect) in table.effects() {
        casting += (!effect.casting.is_empty()) as usize;
        shot += (!effect.shot.is_empty()) as usize;
        explosion += (!effect.explosion.is_empty()) as usize;
        channeling += (!effect.channeling.is_empty()) as usize;
        flying += effect.flying_time.is_some() as usize;
        for phase in phases(effect) {
            actions += phase.len();
            empty_classes += phase.iter().filter(|action| action.locate_effect.effect_class.is_empty()).count();
        }
    }
    assert_eq!((casting, shot, explosion, channeling), (241, 159, 17, 3));
    assert_eq!(flying, 16);
    assert_eq!(actions, 524);
    assert_eq!(empty_classes, 2);

    let cure = table.get("skill.wh.1012").expect("skill.wh.1012");
    assert_eq!(cure.desc.as_deref(), Some("큐어 포이즌"));
    assert_eq!(cure.casting.len(), 1);
    assert_eq!(cure.shot.len(), 1);
    assert!(cure.explosion.is_empty() && cure.channeling.is_empty());
    assert_eq!(cure.shot[0].locate_effect.effect_class, "LineageEffect.wh_cure_poison_ta");

    let judgement = table.get("skill.attack.401").expect("skill.attack.401");
    assert_eq!(judgement.casting.len(), 3);
    assert_eq!(judgement.shot.len(), 1);
    assert_eq!(judgement.casting[0].locate_effect.effect_class, "LineageEffect.at_sting_ca");
}

/// Only five skills channel, and no action uses a negative `SpawnDelay` or a foot. This fails if another client's file
/// does, as feet are not drawn.
#[test]
#[ignore]
fn the_interlude_client_channels_with_three_effects_and_attaches_nothing_to_a_foot() {
    let mut client = killer_assets::client::Client::open(&interlude_client()).unwrap();
    let tables = client.tables().unwrap();
    let mut channelling: Vec<u32> = tables
        .skillgrp
        .keys()
        .filter(|(id, level)| tables.skill_visual_effect(*id, *level).is_some_and(|effect| !effect.channeling.is_empty()))
        .map(|(id, _)| *id)
        .collect();
    channelling.sort_unstable();
    channelling.dedup();
    assert_eq!(channelling, [426, 427, 3626, 3627, 3628]);
    for (key, effect) in tables.skill_visual.effects() {
        for action in phases(effect).into_iter().flatten().map(|action| &action.locate_effect) {
            assert!(action.spawn_delay >= 0.0, "{key}: {}", action.effect_class);
            assert!(!matches!(action.attach_on, skill_visual::AttachOn::EAM_RF | skill_visual::AttachOn::EAM_LF), "{key}: {}", action.effect_class);
        }
    }
}
