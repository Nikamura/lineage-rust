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
