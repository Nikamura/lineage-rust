//! The camera of a viewer who asked for a director: cuts between a few kinds of shot and never sends anything.
use glam::Vec3;
use std::f32::consts::{FRAC_PI_2, PI};

/// Shorter than this and a new target or a kill does not cut: the picture would flicker between shots.
const SETTLED: f32 = 3.5;
const FAR_FOE: f32 = 600.0;
const JUMP: f32 = 1500.0;
/// The aim keeps this far from a wall or the ground ahead of it. Terrain only stops what comes from above, so from an aim
/// just under a hill the camera would go right into it.
const CLEAR: f32 = 30.0;

#[derive(Clone, Copy, Debug)]
pub struct Subject {
    pub id: i32,
    /// Where the camera normally looks: the character, at head height.
    pub focus: Vec3,
    /// The way they face, in radians.
    pub facing: f32,
    pub moving: bool,
    pub dead: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Foe {
    pub id: i32,
    pub focus: Vec3,
    pub radius: f32,
    pub dead: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Orbit,
    Shoulder,
    Wide,
    Duel,
    Face,
}

#[derive(Clone, Copy, Debug)]
struct Shot {
    kind: Kind,
    side: f32,
    yaw: f32,
    pitch: f32,
    distance: f32,
    length: f32,
}

#[derive(Clone, Debug)]
pub struct Director {
    shot: Option<Shot>,
    age: f32,
    squeezed: f32,
    offset: Vec3,
    seen: (i32, Vec3),
    foe: Option<(i32, bool)>,
    dead: bool,
    random: u32,
    /// The camera is still on its way: the first shot waits for it, on this side.
    arriving: Option<f32>,
}

impl Default for Director {
    fn default() -> Self {
        Self { shot: None, age: 0.0, squeezed: 0.0, offset: Vec3::ZERO, seen: (0, Vec3::ZERO), foe: None, dead: false, random: 0x9e37_79b9, arriving: None }
    }
}

fn direction(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin(), pitch.sin())
}

fn turn_to(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(2.0 * PI) - PI
}

fn heading(from: Vec3, to: Vec3) -> Option<f32> {
    let line = to - from;
    (line.truncate().length() > 1.0).then(|| line.y.atan2(line.x))
}

impl Director {
    /// Start over with a cut, as after the viewer steered or the channel changed.
    pub fn cut(&mut self) {
        self.shot = None;
    }

    /// The camera comes from this side. Until `arrived` there is one quiet shot for it to go to.
    pub fn expect(&mut self, yaw: f32) {
        self.shot = None;
        self.arriving = Some(yaw);
    }

    pub fn arrived(&mut self) {
        self.arriving = None;
    }

    #[cfg(test)]
    fn kind(&self) -> Option<Kind> {
        self.shot.map(|shot| shot.kind)
    }

    fn roll(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 8) as f32 / (1u32 << 24) as f32
    }

    /// The view for this frame. `reached` is how far from its focus the camera got last frame, and `room` how far
    /// something can move from the first point toward the second before it hits a wall.
    pub fn update(&mut self, dt: f32, me: &Subject, foe: Option<&Foe>, reached: f32, room: impl Fn(Vec3, Vec3) -> f32) -> View {
        let foe = foe.filter(|foe| foe.focus.distance(me.focus) < FAR_FOE);
        if self.arriving.is_none() { self.age += dt; }
        let jumped = self.seen.0 != me.id || self.seen.1.distance(me.focus) > JUMP;
        self.seen = (me.id, me.focus);
        let now = foe.map(|foe| (foe.id, foe.dead));
        if let Some(shot) = &mut self.shot {
            if now != self.foe || me.dead != self.dead {
                let killed = foe.is_some_and(|foe| foe.dead) || me.dead;
                let fresh = foe.is_some_and(|foe| !foe.dead && self.foe.is_none_or(|old| old.0 != foe.id));
                if killed {
                    // Long enough to see them fall.
                    shot.length = shot.length.min((self.age + 1.2).max(SETTLED));
                } else if fresh && shot.kind != Kind::Duel {
                    shot.length = shot.length.min(self.age.max(SETTLED));
                }
            }
            self.squeezed = if self.arriving.is_none() && reached < shot.distance * 0.5 { self.squeezed + dt } else { 0.0 };
        }
        self.foe = now;
        self.dead = me.dead;
        let foe = foe.filter(|foe| !foe.dead);
        if jumped || self.squeezed > 0.7 || self.shot.is_none_or(|shot| self.age >= shot.length) {
            let shot = self.choose(me, foe, &room);
            self.shot = Some(shot);
            self.age = 0.0;
            self.squeezed = 0.0;
            self.offset = Self::offset(&shot, me, foe, &room);
        }
        let mut shot = self.shot.expect("chosen above");
        let ease = (dt * 1.5).min(1.0);
        match shot.kind {
            Kind::Orbit => shot.yaw += shot.side * 0.14 * dt,
            Kind::Wide => {
                shot.yaw += shot.side * 0.05 * dt;
                shot.distance -= 8.0 * dt;
            }
            Kind::Face => shot.yaw += shot.side * 0.05 * dt,
            Kind::Shoulder | Kind::Duel => {
                if let Some(yaw) = Self::aim(shot.kind, shot.side, me, foe) {
                    shot.yaw += turn_to(shot.yaw, yaw) * ease;
                }
            }
        }
        self.shot = Some(shot);
        let wanted = Self::offset(&shot, me, foe, &room);
        self.offset += (wanted - self.offset) * ease;
        // The way from the old aim to the new one, or the character's own steps, can lead through a hill too.
        if self.offset.distance(wanted) > 0.5 { self.offset = Self::clear(me.focus, self.offset, &room).0; }
        View { focus: me.focus + self.offset, yaw: shot.yaw, pitch: shot.pitch, distance: shot.distance }
    }

    /// Where the camera stands around the focus, for shots that depend on who is facing whom.
    fn aim(kind: Kind, side: f32, me: &Subject, foe: Option<&Foe>) -> Option<f32> {
        let line = foe.and_then(|foe| heading(me.focus, foe.focus));
        match kind {
            Kind::Shoulder => Some(line.unwrap_or(me.facing) + PI + side * 0.45),
            Kind::Duel => line.map(|line| line + side * FRAC_PI_2),
            Kind::Face => Some(me.facing + side * 0.5),
            Kind::Orbit | Kind::Wide => None,
        }
    }

    fn offset(shot: &Shot, me: &Subject, foe: Option<&Foe>, room: &impl Fn(Vec3, Vec3) -> f32) -> Vec3 {
        let Some(foe) = foe.filter(|_| shot.kind == Kind::Duel) else { return Vec3::ZERO };
        let offset = ((foe.focus - me.focus) * 0.5).clamp_length_max(150.0);
        // The point between them can be inside a pillar.
        let (clear, free) = Self::clear(me.focus, offset, room);
        if free < offset.length() * 0.95 { Vec3::ZERO } else { clear }
    }

    /// `offset`, or as much of it as stays clear of what is in the way, and how far from the focus that is.
    fn clear(focus: Vec3, offset: Vec3, room: &impl Fn(Vec3, Vec3) -> f32) -> (Vec3, f32) {
        let length = offset.length();
        if length < 1.0 { return (offset, f32::INFINITY); }
        let ahead = offset / length;
        let reach = length + CLEAR;
        let free = room(focus, focus + ahead * reach);
        if free >= reach - 0.5 { (offset, f32::INFINITY) } else { (ahead * (free - CLEAR).clamp(0.0, length), free) }
    }

    fn choose(&mut self, me: &Subject, foe: Option<&Foe>, room: &impl Fn(Vec3, Vec3) -> f32) -> Shot {
        let last = self.shot.map(|shot| shot.kind);
        let kinds: &[Kind] = match foe {
            _ if me.dead || self.arriving.is_some() => &[Kind::Wide, Kind::Orbit],
            Some(_) => &[Kind::Duel, Kind::Duel, Kind::Shoulder, Kind::Orbit, Kind::Wide],
            None if me.moving => &[Kind::Shoulder, Kind::Orbit, Kind::Wide],
            None => &[Kind::Orbit, Kind::Face, Kind::Wide],
        };
        let first = (self.roll() * kinds.len() as f32) as usize;
        let side = if self.roll() < 0.5 { 1.0 } else { -1.0 };
        let around = self.roll() * 2.0 * PI;
        let around = self.arriving.unwrap_or(around);
        let length = 6.0 + self.roll() * 5.0;
        let bulk = foe.map_or(0.0, |foe| foe.radius);
        let gap = foe.map_or(0.0, |foe| foe.focus.distance(me.focus));
        let mut best: Option<(f32, Shot)> = None;
        for index in 0..kinds.len() {
            let kind = kinds[(first + index) % kinds.len()];
            if Some(kind) == last {
                continue;
            }
            // The lens sees 18 degrees up and down, so a pitch under 0.3 keeps the horizon in the picture.
            let (pitch, distance) = match kind {
                Kind::Orbit => (0.24, 260.0 + bulk * 2.0),
                Kind::Shoulder => (0.2, 190.0 + bulk),
                Kind::Wide => (0.2, 400.0 + bulk * 2.0),
                Kind::Duel => (0.2, (gap * 1.2 + 130.0 + bulk * 2.0).clamp(230.0, 620.0)),
                Kind::Face => (0.1, 150.0),
            };
            for step in 0..6u32 {
                let side = if step % 2 == 0 { side } else { -side };
                let yaw = match Self::aim(kind, side, me, foe) {
                    Some(yaw) if step < 2 => yaw,
                    Some(_) => break,
                    None => around + side * step.div_ceil(2) as f32 * PI / 3.0,
                };
                let shot = Shot { kind, side, yaw, pitch, distance, length };
                let focus = me.focus + Self::offset(&shot, me, foe, room);
                let free = room(focus, focus + distance * direction(yaw, pitch)) / distance;
                if free >= 0.95 {
                    return shot;
                }
                if best.is_none_or(|(most, _)| free > most) {
                    best = Some((free, shot));
                }
            }
        }
        let (free, mut shot) = best.expect("every list has more than one kind");
        // Nothing fits, as in a corridor: come closer, but not so close that only a back is left.
        shot.distance = (shot.distance * free).max(110.0);
        shot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;
    const OPEN: fn(Vec3, Vec3) -> f32 = |from, to| from.distance(to);

    fn me() -> Subject {
        Subject { id: 1, focus: Vec3::new(1000.0, 1000.0, 0.0), facing: 0.0, moving: false, dead: false }
    }

    fn foe() -> Foe {
        Foe { id: 7, focus: Vec3::new(1100.0, 1000.0, 0.0), radius: 20.0, dead: false }
    }

    /// The cuts of `seconds`, as (time, kind).
    fn run(director: &mut Director, seconds: f32, me: &Subject, foe: Option<&Foe>, room: impl Fn(Vec3, Vec3) -> f32) -> Vec<(f32, Kind)> {
        let mut cuts = Vec::new();
        let mut reached = 1000.0;
        for frame in 0..(seconds / FRAME) as usize {
            let view = director.update(FRAME, me, foe, reached, &room);
            assert!(view.focus.is_finite() && view.yaw.is_finite() && view.distance > 0.0);
            reached = room(view.focus, view.focus + view.distance * direction(view.yaw, view.pitch));
            if director.age == 0.0 {
                cuts.push((frame as f32 * FRAME, director.kind().unwrap()));
            }
        }
        cuts
    }

    #[test]
    fn shots_last_six_to_eleven_seconds_and_never_repeat() {
        let cuts = run(&mut Director::default(), 120.0, &me(), Some(&foe()), OPEN);
        assert!(cuts.len() > 10, "{cuts:?}");
        for pair in cuts.windows(2) {
            assert!((5.9..11.2).contains(&(pair[1].0 - pair[0].0)), "{pair:?}");
            assert_ne!(pair[0].1, pair[1].1);
        }
        assert!(cuts.iter().any(|cut| cut.1 == Kind::Duel));
    }

    #[test]
    fn the_first_shot_waits_for_the_camera_on_the_side_it_comes_from() {
        for seed in 1..40 {
            let mut director = Director { random: seed * 7919, ..Default::default() };
            director.expect(1.0);
            // The camera is still far away, and a wall nearby does not matter yet.
            for frame in 0..300 {
                let view = director.update(FRAME, &me(), Some(&foe()), 10.0, OPEN);
                assert!(frame > 0 || (view.yaw - 1.0).abs() < 0.01);
                assert!(matches!(director.kind(), Some(Kind::Orbit | Kind::Wide)) && (view.yaw - 1.0).abs() < 0.8);
            }
            director.arrived();
            let cuts = run(&mut director, 12.0, &me(), Some(&foe()), OPEN);
            assert!(cuts[0].0 >= 3.0, "the shot is still worth its time: {cuts:?}");
        }
    }

    #[test]
    fn a_duel_shows_both_of_them() {
        let mut director = Director::default();
        let (me, foe) = (me(), foe());
        for _ in 0..12000 {
            let view = director.update(FRAME, &me, Some(&foe), 1000.0, OPEN);
            if director.kind() != Some(Kind::Duel) {
                continue;
            }
            let eye = view.focus + view.distance * direction(view.yaw, view.pitch);
            for who in [me.focus, foe.focus] {
                let angle = (view.focus - eye).angle_between(who - eye);
                assert!(angle.to_degrees() < 25.0, "outside a 60 degree lens: {}", angle.to_degrees());
            }
            return;
        }
        panic!("no duel in 200 seconds");
    }

    #[test]
    fn a_new_foe_a_kill_and_a_teleport_cut_early_but_not_at_once() {
        for seed in 1..40 {
            let mut director = Director { random: seed * 7919, ..Default::default() };
            run(&mut director, 1.0, &me(), None, OPEN);
            let cuts = run(&mut director, 4.0, &me(), Some(&foe()), OPEN);
            assert_eq!(cuts.len(), 1, "{cuts:?}");
            assert!(cuts[0].0 > 2.0);
            let dead = Foe { dead: true, ..foe() };
            let cuts = run(&mut director, 4.0, &me(), Some(&dead), OPEN);
            assert!(!cuts.is_empty() && cuts[0].0 > 1.0, "{cuts:?}");
            let away = Subject { focus: Vec3::new(90000.0, 0.0, 0.0), ..me() };
            assert_eq!(run(&mut director, 0.05, &away, None, OPEN)[0].0, 0.0);
        }
    }

    /// Flat ground and a hill beside them that begins just before the point between the two. Like the game's, it only stops
    /// what comes from above.
    #[test]
    fn a_duel_beside_a_hill_does_not_aim_into_the_ground() {
        let above = |at: Vec3| at.z + 20.0 - (at.x - 1030.0).max(0.0) * 2.5;
        let room = |from: Vec3, to: Vec3| {
            let (start, end) = (above(from), above(to));
            from.distance(to) * if start >= 0.0 && end < 0.0 { (1038.0 - from.x) / (to.x - from.x) } else { 1.0 }
        };
        let mut duels = 0;
        for x in 60..140 {
            for seed in 1..12 {
                let mut director = Director { random: seed * 7919, ..Default::default() };
                for frame in 0..900 {
                    // The foe steps to and fro.
                    let foe = Foe { focus: Vec3::new(1000.0 + x as f32 + 5.0 * (frame as f32 * 0.05).sin(), 1000.0, 0.0), ..foe() };
                    let view = director.update(FRAME, &me(), Some(&foe), 1000.0, room);
                    duels += usize::from(director.kind() == Some(Kind::Duel) && view.focus != me().focus);
                    assert!(above(view.focus) >= 0.0, "foe {x} away: {:?} aims {} under the ground", director.kind(), -above(view.focus));
                }
            }
        }
        assert!(duels > 0);
    }

    #[test]
    fn a_wall_is_avoided_and_a_cupboard_brings_the_camera_closer() {
        // Everything beyond x = 960 is rock, 40 behind the character.
        let wall = |from: Vec3, to: Vec3| if to.x < 960.0 { from.distance(to) * (from.x - 960.0) / (from.x - to.x) } else { from.distance(to) };
        let mut director = Director::default();
        for _ in 0..6000 {
            let view = director.update(FRAME, &me(), Some(&foe()), 1000.0, wall);
            if director.age == 0.0 {
                let eye = view.focus + view.distance * direction(view.yaw, view.pitch);
                assert!(wall(view.focus, eye) >= view.distance * 0.9, "{:?}", director.kind());
            }
        }
        let cuts = run(&mut Director::default(), 60.0, &me(), None, |from, to| from.distance(to).min(60.0));
        assert!(cuts.len() < 12, "a cramped place must not make it cut all the time: {cuts:?}");
    }
}
