//! Headless "CCTV" mode: log in as a camera account, put it into observer mode over each
//! configured spot in turn (the server answers `.cctv x y z` with ObserverStart), wait for the
//! scene and the characters to load, and write one still per camera plus an `index.json`.
//!
//! Everything goes to `out`, atomically: `<id>.webp` (via `cwebp`, or `<id>.png` without it) and
//! `index.json` = `{"time": ms, "cameras": [{"id", "name", "x", "y", "z", "file", "time"}]}`.
//! Anything unexpected (closed connection, no capture for a while) ends the process with code 3,
//! so the service manager restarts it with a clean login. A refused login ends it with code 4.

use crate::camera::FreeCamera;
use glam::Vec3;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Deserialize)]
pub struct CameraSpec {
    pub id: String,
    pub name: String,
    /// The observed point sent to the server (`.cctv x y z`); the server streams everyone around it.
    pub target: [i32; 3],
    /// Where the lens sits and what it looks at, in world units.
    pub eye: [f32; 3],
    pub look: [f32; 3],
}

fn default_interval() -> u64 {
    60
}
fn default_size() -> [u32; 2] {
    [1280, 720]
}
fn default_quality() -> u8 {
    70
}
fn default_settle() -> f32 {
    6.0
}
fn default_settle_max() -> f32 {
    90.0
}
fn default_fps() -> f32 {
    4.0
}
fn default_cwebp() -> String {
    "cwebp".into()
}

#[derive(Clone, Debug, Deserialize)]
pub struct Config {
    pub cameras: Vec<CameraSpec>,
    /// Output directory; overridable with `KILLER_CCTV_OUT`.
    #[serde(default)]
    pub out: Option<PathBuf>,
    /// Seconds between the starts of two rounds over all cameras.
    #[serde(default = "default_interval")]
    pub interval_seconds: u64,
    #[serde(default = "default_size")]
    pub size: [u32; 2],
    #[serde(default = "default_quality")]
    pub quality: u8,
    /// Seconds to wait after arriving at a camera before capturing (characters stream in).
    #[serde(default = "default_settle")]
    pub settle_seconds: f32,
    /// Capture anyway once this many seconds have passed since the move.
    #[serde(default = "default_settle_max")]
    pub settle_max_seconds: f32,
    /// Frames per second while a camera is being prepared; nothing renders between rounds.
    #[serde(default = "default_fps")]
    pub fps: f32,
    #[serde(default = "default_cwebp")]
    pub cwebp: String,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut config: Config = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(out) = std::env::var_os("KILLER_CCTV_OUT") {
            config.out = Some(PathBuf::from(out));
        }
        if config.cameras.is_empty() {
            return Err("cctv: no cameras".into());
        }
        if config.out.is_none() {
            return Err("cctv: no output directory (out or KILLER_CCTV_OUT)".into());
        }
        for camera in &config.cameras {
            if camera.id.is_empty() || !camera.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(format!("cctv: bad camera id {:?}", camera.id));
            }
        }
        Ok(config)
    }
}

/// What the app tells the controller each frame.
pub struct Status {
    pub in_world: bool,
    pub me: Option<Vec3>,
    pub observing: bool,
    /// A tile, a neighbour or a character model is still loading.
    pub loading: bool,
}

pub enum Action {
    Say(String),
}

#[derive(Clone, Debug)]
struct Shot {
    file: String,
    time: u64,
}

#[derive(Debug)]
enum Phase {
    /// Waiting for the lobby to be ready to log in.
    Starting,
    /// Login sent; waiting to be in the world, loaded and steady for `STEADY`.
    Entering { since: Instant, steady: Option<Instant> },
    /// Asked the server to observe camera `index`.
    /// `asked` is when `.cctv` was last sent; it is repeated every `RESEND` until the client arrives.
    Moving { index: usize, sent: Instant, asked: Instant, arrived: Option<Instant>, frames: u32 },
    /// Capture camera `index` in the next frame.
    Capture { index: usize },
    /// Between rounds.
    Idle { until: Instant },
}

const ENTER_TIMEOUT: Duration = Duration::from_secs(180);
const NO_SHOT_TIMEOUT: Duration = Duration::from_secs(600);
/// The observer teleport lands within this many units of the requested spot.
const ARRIVAL_RADIUS: f32 = 400.0;
const IDLE_POLL: Duration = Duration::from_millis(500);
/// An ObserverStart that arrives while the client is still entering the world is lost, so wait a little.
const STEADY: Duration = Duration::from_secs(3);
const RESEND: Duration = Duration::from_secs(15);

pub struct Cctv {
    pub config: Config,
    phase: Phase,
    shots: Vec<Option<Shot>>,
    round_started: Option<Instant>,
    last_shot: Instant,
    last_frame: Option<Instant>,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Cctv {
    pub fn new(config: Config) -> Self {
        let shots = config.cameras.iter().map(|_| None).collect();
        Self { config, phase: Phase::Starting, shots, round_started: None, last_shot: Instant::now(), last_frame: None }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.size[0].max(16), self.config.size[1].max(16))
    }

    fn out(&self) -> &Path {
        self.config.out.as_deref().expect("checked in Config::load")
    }

    /// Credentials once the client is ready to log in, exactly once.
    pub fn login(&mut self, ready: bool) -> Option<(String, String)> {
        if !matches!(self.phase, Phase::Starting) || !ready {
            return None;
        }
        let account = std::env::var("KILLER_ACCOUNT").unwrap_or_default();
        let password = std::env::var("KILLER_PASSWORD").unwrap_or_default();
        if account.is_empty() || password.is_empty() {
            fail("KILLER_ACCOUNT and KILLER_PASSWORD must be set");
        }
        log::info!("cctv: logging in as {account}");
        self.phase = Phase::Entering { since: Instant::now(), steady: None };
        Some((account, password))
    }

    /// The login server refused the account. Exits with code 4, which the container entrypoint
    /// answers by waiting an hour: the login server bans an address after a few wrong passwords,
    /// and the renderer shares its address with every browser player.
    pub fn refused(&self, why: &str) -> ! {
        log::error!("cctv: login refused ({why}); exiting");
        eprintln!("cctv: login refused ({why})");
        std::process::exit(4);
    }

    /// Ends the process: the service restarts it with a fresh login.
    pub fn connection_lost(&self, why: &str) -> ! {
        fail(&format!("connection lost ({why})"));
    }

    /// Frame pacing: whether to render now. Between rounds only the network is polled.
    pub fn wants_frame(&mut self, now: Instant) -> bool {
        let interval = match self.phase {
            Phase::Idle { .. } => return false,
            Phase::Starting | Phase::Entering { .. } => Duration::from_millis(250),
            Phase::Moving { .. } | Phase::Capture { .. } => Duration::from_secs_f32(1.0 / self.config.fps.clamp(0.5, 30.0)),
        };
        if self.last_frame.is_some_and(|at| now < at + interval) {
            return false;
        }
        self.last_frame = Some(now);
        true
    }

    /// When the event loop should wake up next.
    pub fn next_wake(&self, now: Instant) -> Instant {
        match self.phase {
            Phase::Idle { until } => until.min(now + IDLE_POLL),
            _ => {
                let interval = Duration::from_secs_f32(1.0 / self.config.fps.clamp(0.5, 30.0)).min(Duration::from_millis(250));
                self.last_frame.map_or(now, |at| at + interval)
            }
        }
    }

    /// The fixed lens of the camera being prepared, if any.
    pub fn lens(&self) -> Option<FreeCamera> {
        let index = match self.phase {
            Phase::Moving { index, arrived: Some(_), .. } | Phase::Capture { index } => index,
            _ => return None,
        };
        let spec = &self.config.cameras[index];
        let eye = Vec3::from(spec.eye);
        let forward = Vec3::from(spec.look) - eye;
        let yaw = forward.y.atan2(forward.x);
        let pitch = forward.z.atan2(forward.truncate().length());
        Some(FreeCamera { position: eye, yaw, pitch })
    }

    /// Called instead of `step` while nothing renders between rounds.
    pub fn idle(&mut self) -> Option<Action> {
        let now = Instant::now();
        if now.duration_since(self.last_shot) > NO_SHOT_TIMEOUT {
            fail("no capture for ten minutes");
        }
        match self.phase {
            Phase::Idle { until } if now >= until => Some(self.start_round(now)),
            _ => None,
        }
    }

    pub fn wants_capture(&self) -> bool {
        matches!(self.phase, Phase::Capture { .. })
    }

    /// Advances the state machine once per rendered frame (and per idle poll).
    pub fn step(&mut self, status: Status) -> Option<Action> {
        let now = Instant::now();
        if now.duration_since(self.last_shot) > NO_SHOT_TIMEOUT && !matches!(self.phase, Phase::Starting) {
            fail("no capture for ten minutes");
        }
        match self.phase {
            Phase::Starting | Phase::Capture { .. } => None,
            Phase::Entering { since, ref mut steady } => {
                if status.in_world && status.me.is_some() && !status.loading {
                    let from = *steady.get_or_insert(now);
                    if now.duration_since(from) < STEADY {
                        return None;
                    }
                    log::info!("cctv: in the world after {:.1?}", since.elapsed());
                    Some(self.start_round(now))
                } else {
                    *steady = None;
                    if since.elapsed() > ENTER_TIMEOUT {
                        fail("did not enter the world");
                    }
                    None
                }
            }
            Phase::Idle { until } => (now >= until).then(|| self.start_round(now)),
            Phase::Moving { index, sent, ref mut asked, ref mut arrived, ref mut frames } => {
                let spec = &self.config.cameras[index];
                let target = Vec3::new(spec.target[0] as f32, spec.target[1] as f32, spec.target[2] as f32);
                let here = status.in_world
                    && status.observing
                    && status.me.is_some_and(|me| me.truncate().distance(target.truncate()) < ARRIVAL_RADIUS);
                if here && arrived.is_none() {
                    *arrived = Some(now);
                    log::info!("cctv: {} arrived after {:.1?}", spec.id, sent.elapsed());
                }
                if arrived.is_some() {
                    *frames += 1;
                }
                let waited = sent.elapsed().as_secs_f32();
                let settled = arrived.is_some_and(|at| at.elapsed().as_secs_f32() >= self.config.settle_seconds) && *frames >= 3;
                if settled && (!status.loading || waited > self.config.settle_max_seconds) {
                    if status.loading {
                        log::warn!("cctv: {} still loading after {waited:.0} s; capturing anyway", spec.id);
                    }
                    self.phase = Phase::Capture { index };
                } else if waited > self.config.settle_max_seconds + 30.0 {
                    log::warn!("cctv: {} never arrived; skipping", spec.id);
                    return self.next_camera(index, now);
                } else if arrived.is_none() && now.duration_since(*asked) >= RESEND {
                    log::info!("cctv: {} not there yet; asking again", spec.id);
                    *asked = now;
                    return Some(Action::Say(say(spec)));
                }
                None
            }
        }
    }

    fn start_round(&mut self, now: Instant) -> Action {
        self.round_started = Some(now);
        self.move_to(0, now)
    }

    fn move_to(&mut self, index: usize, now: Instant) -> Action {
        let spec = &self.config.cameras[index];
        let text = say(spec);
        self.phase = Phase::Moving { index, sent: now, asked: now, arrived: None, frames: 0 };
        Action::Say(text)
    }

    fn next_camera(&mut self, index: usize, now: Instant) -> Option<Action> {
        if index + 1 < self.config.cameras.len() {
            return Some(self.move_to(index + 1, now));
        }
        let started = self.round_started.unwrap_or(now);
        let until = (started + Duration::from_secs(self.config.interval_seconds)).max(now + Duration::from_secs(1));
        log::info!("cctv: round took {:.1?}; next in {:.0?}", now - started, until - now);
        self.phase = Phase::Idle { until };
        None
    }

    /// Takes the frame read back from the surface for the camera in `Capture`.
    pub fn captured(&mut self, size: (u32, u32), rgba: Result<Vec<u8>, String>) -> Option<Action> {
        let Phase::Capture { index } = self.phase else { return None };
        let now = Instant::now();
        match rgba.and_then(|rgba| self.write(index, size, &rgba)) {
            Ok(shot) => {
                log::info!("cctv: {} written ({})", self.config.cameras[index].id, shot.file);
                self.shots[index] = Some(shot);
                self.last_shot = now;
                if let Err(e) = self.write_index() {
                    log::error!("cctv: index: {e}");
                }
            }
            Err(e) => log::error!("cctv: {}: {e}", self.config.cameras[index].id),
        }
        self.next_camera(index, now)
    }

    fn write(&self, index: usize, size: (u32, u32), rgba: &[u8]) -> Result<Shot, String> {
        let spec = &self.config.cameras[index];
        let out = self.out();
        std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
        let png = out.join(format!(".{}.png", spec.id));
        killer_assets::textures::write_png(&png, size.0, size.1, rgba).map_err(|e| e.to_string())?;
        let time = now_ms();
        let webp = out.join(format!(".{}.webp.tmp", spec.id));
        let encoded = std::process::Command::new(&self.config.cwebp)
            .args(["-quiet", "-q", &self.config.quality.to_string(), "-m", "4", "-mt"])
            .arg(&png)
            .arg("-o")
            .arg(&webp)
            .status();
        let file = match encoded {
            Ok(status) if status.success() => {
                let file = format!("{}.webp", spec.id);
                std::fs::rename(&webp, out.join(&file)).map_err(|e| e.to_string())?;
                let _ = std::fs::remove_file(&png);
                file
            }
            other => {
                log::warn!("cctv: cwebp failed ({other:?}); keeping PNG");
                let _ = std::fs::remove_file(&webp);
                let file = format!("{}.png", spec.id);
                std::fs::rename(&png, out.join(&file)).map_err(|e| e.to_string())?;
                file
            }
        };
        Ok(Shot { file, time })
    }

    fn write_index(&self) -> Result<(), String> {
        let cameras: Vec<serde_json::Value> = self
            .config
            .cameras
            .iter()
            .zip(&self.shots)
            .filter_map(|(spec, shot)| {
                let shot = shot.as_ref()?;
                Some(serde_json::json!({
                    "id": spec.id,
                    "name": spec.name,
                    "x": spec.target[0],
                    "y": spec.target[1],
                    "z": spec.target[2],
                    "file": shot.file,
                    "time": shot.time,
                }))
            })
            .collect();
        let index = serde_json::json!({ "time": now_ms(), "cameras": cameras });
        let out = self.out();
        let temp = out.join(".index.json.tmp");
        std::fs::write(&temp, format!("{index}\n")).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, out.join("index.json")).map_err(|e| e.to_string())
    }
}

fn say(spec: &CameraSpec) -> String {
    format!(".cctv {} {} {}", spec.target[0], spec.target[1], spec.target[2])
}

fn fail(why: &str) -> ! {
    log::error!("cctv: {why}; exiting");
    eprintln!("cctv: {why}");
    std::process::exit(3);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(out: &Path) -> Config {
        serde_json::from_str::<Config>(&format!(
            r#"{{"out": {:?}, "cameras": [
                {{"id": "giran", "name": "Giran", "target": [82620, 147720, -3464], "eye": [82000, 147000, -3000], "look": [82620, 147720, -3464]}},
                {{"id": "dion", "name": "Dion", "target": [15671, 142994, -2704], "eye": [15000, 142000, -2300], "look": [15671, 142994, -2704]}}
            ], "settle_seconds": 0}}"#,
            out.display().to_string()
        ))
        .unwrap()
    }

    fn status(me: Option<Vec3>, observing: bool, loading: bool) -> Status {
        Status { in_world: true, me, observing, loading }
    }

    #[test]
    fn a_round_moves_settles_captures_each_camera_and_writes_the_index() {
        let dir = std::env::temp_dir().join(format!("cctv-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: the only test in this binary that reads these variables.
        unsafe {
            std::env::set_var("KILLER_ACCOUNT", "cctv");
            std::env::set_var("KILLER_PASSWORD", "secret");
        }
        let mut cctv = Cctv::new(Config { cwebp: "/nonexistent/cwebp".into(), ..config(&dir) });
        assert!(cctv.login(true).is_some());
        assert!(cctv.login(true).is_none());
        assert!(cctv.step(status(Some(Vec3::ZERO), false, false)).is_none(), "waits until steady");
        let Phase::Entering { ref mut steady, .. } = cctv.phase else { panic!("not entering") };
        *steady = Some(Instant::now() - STEADY);
        let Some(Action::Say(text)) = cctv.step(status(Some(Vec3::ZERO), false, false)) else { panic!("no move") };
        assert_eq!(text, ".cctv 82620 147720 -3464");
        assert!(cctv.lens().is_none());
        // Far away or still loading: no capture yet.
        assert!(cctv.step(status(Some(Vec3::ZERO), true, false)).is_none());
        let giran = Vec3::new(82620.0, 147720.0, -3400.0);
        for _ in 0..3 {
            assert!(cctv.step(status(Some(giran), true, true)).is_none());
        }
        assert!(!cctv.wants_capture());
        let lens = cctv.lens().unwrap();
        assert_eq!(lens.position, Vec3::new(82000.0, 147000.0, -3000.0));
        assert!(lens.pitch < 0.0);
        cctv.step(status(Some(giran), true, false));
        assert!(cctv.wants_capture());
        let Some(Action::Say(text)) = cctv.captured((2, 1), Ok(vec![255; 8])) else { panic!("no second move") };
        assert_eq!(text, ".cctv 15671 142994 -2704");
        let index: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
        assert_eq!(index["cameras"][0]["id"], "giran");
        assert_eq!(index["cameras"][0]["file"], "giran.png");
        assert_eq!(index["cameras"].as_array().unwrap().len(), 1);
        assert!(dir.join("giran.png").exists());
        let dion = Vec3::new(15671.0, 142994.0, -2700.0);
        for _ in 0..4 {
            cctv.step(status(Some(dion), true, false));
        }
        assert!(cctv.captured((2, 1), Ok(vec![0; 8])).is_none());
        assert!(matches!(cctv.phase, Phase::Idle { .. }));
        assert!(!cctv.wants_frame(Instant::now()));
        let index: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
        assert_eq!(index["cameras"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
