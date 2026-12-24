//! The way of a viewer's camera from one watched character to the next, when they are close to each other.
use glam::Vec3;
use killer_platform::time::{Duration, Instant};
use std::f32::consts::PI;

/// Farther than this it looks like falling out of the sky, and the people between the two would pop in and out.
pub const REACH: f32 = 4000.0;
/// A feed that takes longer than this to begin gets a cut: until then the old picture has stood still.
pub const SLOW: Duration = Duration::from_millis(2500);
/// A feed begins with everybody who is there, in one go. After a pause this long they have all arrived.
const QUIET: Duration = Duration::from_millis(100);
/// In a fight there is no pause.
const PATIENCE: Duration = Duration::from_millis(800);
/// How far the arc goes up and to the side, as shares of the distance. The first that has a clear way is taken.
const ARCS: [(f32, f32); 8] = [(0.1, 0.0), (0.25, 0.0), (0.25, 0.2), (0.25, -0.2), (0.5, 0.0), (0.5, 0.3), (0.5, -0.3), (0.75, 0.0)];
const PIECES: usize = 16;
/// Room around the camera on the way, and at both ends, where it can be close to a wall.
const ROOM: f32 = 20.0;
const TIGHT: f32 = 0.1;

fn arrived(began: Instant, last: Instant, now: Instant) -> bool {
    now.duration_since(last) >= QUIET || now.duration_since(began) >= PATIENCE
}

/// The next picture, while its people arrive. The last one goes on until everybody can be exchanged in one frame.
pub struct Waiting<E> {
    next: Option<(Vec<E>, Instant, Instant)>,
    exchanged: bool,
}

impl<E> Default for Waiting<E> {
    fn default() -> Self {
        Self { next: None, exchanged: false }
    }
}

impl<E> Waiting<E> {
    pub fn begin(&mut self, events: Vec<E>, now: Instant) {
        *self = Self { next: Some((events, now, now)), exchanged: false };
    }

    /// Whether these wait too, because their feed isn't in the picture yet.
    pub fn add(&mut self, events: &mut Vec<E>, now: Instant) -> bool {
        let Some((waiting, _, last)) = &mut self.next else { return false };
        waiting.append(events);
        *last = now;
        true
    }

    /// The feed is over or not wanted any more, so nobody of it may appear.
    pub fn leave(&mut self) {
        *self = Self::default();
    }

    /// Everything that waited, once everybody is there.
    pub fn take(&mut self, now: Instant) -> Option<Vec<E>> {
        let (events, ..) = self.next.take_if(|(_, began, last)| arrived(*began, *last, now))?;
        self.exchanged = true;
        Some(events)
    }

    /// Once after the exchange.
    pub fn exchanged(&mut self) -> bool {
        std::mem::take(&mut self.exchanged)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub eye: Vec3,
    pub target: Vec3,
}

impl Look {
    fn yaw_pitch(&self) -> (f32, f32) {
        let ahead = (self.target - self.eye).normalize_or(Vec3::X);
        (ahead.y.atan2(ahead.x), ahead.z.clamp(-1.0, 1.0).asin())
    }
}

fn turn_to(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(2.0 * PI) - PI
}

/// On which side of `focus` a camera that comes from `from` should end up: the near one, so that it need not turn around on
/// the way. An angle as in the orbit camera. Right beside each other it keeps the way it looks.
pub fn near_side(from: &Look, focus: Vec3) -> f32 {
    let line = if from.eye.truncate().distance(focus.truncate()) < 500.0 { from.eye - from.target } else { from.eye - focus };
    line.y.atan2(line.x)
}

#[derive(Clone, Debug)]
pub struct Flight {
    from: Look,
    /// From the middle of the straight way to that of the arc.
    bow: Vec3,
    length: f32,
    age: f32,
    /// How far the view has to turn in all. It goes on from where it was, so that it can't change its mind about the side.
    turn: Option<f32>,
    goal: Option<Vec3>,
}

impl Flight {
    /// Nothing if it is too far, or no arc has a clear way. `clear` tells whether something this large can go from one point
    /// to the other.
    pub fn plan(from: Look, to: Look, mut clear: impl FnMut(Vec3, Vec3, f32) -> bool) -> Option<Self> {
        let distance = from.eye.distance(to.eye);
        if !(distance < REACH) { return None; }
        let side = (to.eye - from.eye).cross(Vec3::Z).normalize_or_zero();
        let bow = ARCS.into_iter().map(|(up, aside)| distance * (up * Vec3::Z + aside * side)).find(|&bow| {
            let place = |piece: usize| Self::place(from.eye, to.eye, bow, piece as f32 / PIECES as f32);
            (0..PIECES).all(|piece| clear(place(piece), place(piece + 1), if piece == 0 || piece + 1 == PIECES { TIGHT } else { ROOM }))
        })?;
        Some(Self { from, bow, length: 1.0 + distance / REACH, age: 0.0, turn: None, goal: None })
    }

    fn place(from: Vec3, to: Vec3, bow: Vec3, share: f32) -> Vec3 {
        from.lerp(to, share) + bow * 4.0 * share * (1.0 - share)
    }

    /// The view after `dt` more seconds on the way to `to`, which may move meanwhile. Nothing once it is there.
    pub fn step(&mut self, dt: f32, to: Look) -> Option<Look> {
        // A slow frame, as the one that exchanges everybody, must not swallow the flight.
        self.age += dt.min(0.05);
        let time = self.age / self.length;
        // They were taken somewhere else meanwhile.
        let gone = self.goal.replace(to.target).is_some_and(|goal| goal.distance(to.target) > 500.0);
        if gone || time >= 1.0 { return None; }
        let eased = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let eye = Self::place(self.from.eye, to.eye, self.bow, eased(time));
        // It looks at the new character well before it gets there.
        let ((yaw, pitch), (to_yaw, to_pitch)) = (self.from.yaw_pitch(), Look { eye, target: to.target }.yaw_pitch());
        let before = self.turn.unwrap_or_else(|| turn_to(yaw, to_yaw));
        let turn = before + turn_to(yaw + before, to_yaw);
        self.turn = Some(turn);
        let turned = eased((time * 1.4).min(1.0));
        let (yaw, pitch) = (yaw + turn * turned, pitch + (to_pitch - pitch) * turned);
        Some(Look { eye, target: eye + 100.0 * Vec3::new(pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin(), pitch.sin()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn look(x: f32, y: f32, z: f32, tx: f32, ty: f32) -> Look {
        Look { eye: Vec3::new(x, y, z), target: Vec3::new(tx, ty, z - 60.0) }
    }

    fn fly(mut flight: Flight, to: impl Fn(f32) -> Look) -> Vec<Look> {
        let (mut seen, mut age) = (Vec::new(), 0.0);
        while let Some(view) = flight.step(if seen.is_empty() { 0.0 } else { FRAME }, to(age)) {
            seen.push(view);
            age += FRAME;
            assert!(seen.len() < 200);
        }
        seen
    }

    #[test]
    fn it_starts_and_ends_gently_without_a_jump() {
        let from = look(0.0, 0.0, 200.0, 250.0, 0.0);
        for (x, y) in [(3000.0, 1500.0), (-2000.0, 10.0), (-300.0, -20.0), (60.0, 0.0), (0.0, 3900.0)] {
            let to = |age: f32| look(x + 150.0 * age, y, 220.0, x + 150.0 * age + 200.0, y + 100.0);
            let seen = fly(Flight::plan(from, to(0.0), |_, _, _| true).unwrap(), to);
            let seconds = seen.len() as f32 * FRAME;
            assert!((1.0..=2.05).contains(&seconds), "{seconds}");
            assert!(seen[0].eye.distance(from.eye) < 0.01);
            assert!((seen[0].target - seen[0].eye).normalize().dot((from.target - from.eye).normalize()) > 0.99999);
            let end = to(seen.len() as f32 * FRAME);
            let last = seen.last().unwrap();
            assert!(last.eye.distance(end.eye) < 10.0, "{x} {y}: {} from the end", last.eye.distance(end.eye));
            assert!((last.target - last.eye).normalize().dot((end.target - end.eye).normalize()) > 0.999);
            let steps: Vec<f32> = seen.windows(2).map(|pair| pair[0].eye.distance(pair[1].eye)).collect();
            assert!(steps[..3].iter().all(|step| *step < 6.0), "{:?}", &steps[..3]);
            for pair in seen.windows(2) {
                let angle = (pair[0].target - pair[0].eye).angle_between(pair[1].target - pair[1].eye).to_degrees();
                assert!(angle < 12.0, "{x} {y}: turned {angle} degrees in one frame");
            }
        }
    }

    #[test]
    fn a_wall_is_flown_over_and_a_roof_or_too_long_a_way_is_not_flown() {
        let (from, to) = (look(0.0, 0.0, 100.0, 200.0, 0.0), look(2000.0, 0.0, 100.0, 2200.0, 0.0));
        // A wall as high as `top` in the middle, and a roof over everything.
        let blocked = |top: f32, roof: f32| move |a: Vec3, b: Vec3, room: f32| !((a.x..=b.x).contains(&1000.0) && a.z.min(b.z) - room < top) && a.z.max(b.z) + room < roof;
        let low = Flight::plan(from, to, blocked(0.0, 9000.0)).unwrap().bow.z;
        let over = Flight::plan(from, to, blocked(500.0, 9000.0)).unwrap();
        assert!(low < 400.0 && over.bow.z > 400.0);
        assert!(fly(over, |_| to).iter().filter(|view| (900.0..1100.0).contains(&view.eye.x)).all(|view| view.eye.z > 500.0));
        assert!(Flight::plan(from, to, blocked(500.0, 550.0)).is_none());
        // A tower too high to fly over, with room on one side of it.
        let tower = |a: Vec3, b: Vec3, room: f32| !((a.x..=b.x).contains(&1000.0) && a.y.min(b.y) - room < 300.0);
        let around = Flight::plan(from, to, tower).unwrap();
        assert!(fly(around, |_| to).iter().filter(|view| (990.0..1010.0).contains(&view.eye.x)).all(|view| view.eye.y > 300.0));
        assert!(Flight::plan(from, look(4200.0, 0.0, 100.0, 4400.0, 0.0), |_, _, _| true).is_none());
        assert!(Flight::plan(from, look(f32::NAN, 0.0, 100.0, 4400.0, 0.0), |_, _, _| true).is_none());
    }

    #[test]
    fn a_second_change_starts_where_the_camera_is() {
        let (from, to) = (look(0.0, 0.0, 200.0, 250.0, 0.0), look(2000.0, 0.0, 200.0, 2200.0, 0.0));
        let half = fly(Flight::plan(from, to, |_, _, _| true).unwrap(), |_| to)[40];
        let next = look(500.0, 2500.0, 200.0, 500.0, 2700.0);
        let seen = fly(Flight::plan(half, next, |_, _, _| true).unwrap(), |_| next);
        assert!(seen[0].eye.distance(half.eye) < 0.01);
        assert!((seen[0].target - half.target).length() < 0.1);
    }

    #[test]
    fn a_slow_frame_does_not_swallow_the_flight() {
        let (from, to) = (look(0.0, 0.0, 200.0, 250.0, 0.0), look(2000.0, 0.0, 200.0, 2200.0, 0.0));
        let mut flight = Flight::plan(from, to, |_, _, _| true).unwrap();
        assert!(flight.step(0.4, to).unwrap().eye.distance(from.eye) < 5.0);
    }

    #[test]
    fn the_camera_ends_up_on_the_near_side() {
        let from = look(0.0, 0.0, 200.0, 250.0, 0.0);
        assert!(near_side(&from, Vec3::new(3000.0, 0.0, 0.0)).abs() > 3.1);
        assert!((near_side(&from, Vec3::new(0.0, 3000.0, 0.0)) + PI / 2.0).abs() < 0.01);
        assert!(near_side(&from, Vec3::new(300.0, 80.0, 0.0)).abs() > 3.1, "beside each other it keeps looking the same way");
    }

    #[test]
    fn nobody_appears_from_a_feed_that_was_left_and_the_page_hears_of_an_exchange_only() {
        let began = Instant::now();
        let at = |ms| began + Duration::from_millis(ms);
        let mut waiting = Waiting::default();
        assert!(!waiting.add(&mut vec!["live"], began));
        waiting.begin(vec!["B"], began);
        assert!(waiting.add(&mut vec!["beside B"], at(50)));
        assert!(waiting.take(at(100)).is_none() && !waiting.exchanged(), "the old picture still stands");
        waiting.leave();
        assert!(waiting.take(at(5000)).is_none() && !waiting.exchanged());
        waiting.begin(vec!["C"], at(5000));
        waiting.add(&mut vec!["beside C"], at(5050));
        assert_eq!(waiting.take(at(5150)), Some(vec!["C", "beside C"]));
        assert!(waiting.exchanged() && !waiting.exchanged());
    }

    #[test]
    fn everybody_has_arrived_after_a_pause_or_when_patience_ends() {
        let began = Instant::now();
        let at = |ms| began + Duration::from_millis(ms);
        assert!(!arrived(began, began, at(60)));
        assert!(!arrived(began, at(180), at(240)));
        assert!(arrived(began, at(180), at(290)));
        assert!(arrived(began, at(790), at(800)));
    }
}
