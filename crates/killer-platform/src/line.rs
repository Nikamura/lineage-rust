//! When to ask again for what a lost connection didn't bring.

use web_time::{Duration, Instant};

pub const FIRST_PAUSE: Duration = Duration::from_millis(500);
/// Also the longest time that passes unnoticed once the network is back.
const LONGEST_PAUSE: Duration = Duration::from_secs(4);

pub fn longer(pause: Duration) -> Duration {
    (pause * 2).min(LONGEST_PAUSE)
}

/// Whether the server's answer would be another one next time. All others are final, like the one about a missing file.
pub fn may_pass(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500..=599)
}

/// After so many answers that are too short the file on the server must be shorter than the list says.
const SHORT_ANSWERS: u32 = 5;
/// After so many answers of a server in trouble, about 50 s, whoever waits for the file has to go on without it for now.
const SERVER_ERRORS: u32 = 15;

/// After so many it is worth telling the player.
const REFUSALS: u32 = 3;

/// The answers to one download that didn't bring it. A lost connection isn't one, however often it is tried.
#[derive(Default)]
pub struct Answers {
    short: u32,
    errors: u32,
}

impl Answers {
    /// Whether to give up after another answer that was cut short.
    pub fn short(&mut self) -> bool {
        self.short += 1;
        self.short >= SHORT_ANSWERS
    }

    /// Whether the server has refused it more often than by a short hiccup.
    pub fn refused(&self) -> bool {
        self.errors >= REFUSALS
    }

    /// Whether to give up after another answer with a status that `may_pass`.
    pub fn failed(&mut self) -> bool {
        self.errors += 1;
        self.errors >= SERVER_ERRORS
    }
}

/// What one read after the other learns about a server, for a worker that waits for each of them.
#[derive(Default)]
pub struct Trouble {
    now: bool,
    ever: bool,
}

impl Trouble {
    pub fn answered(&mut self) {
        self.now = false;
    }

    /// Whether to give up too after an answer that `may_pass`, because the read before this one did.
    pub fn lasts(&self) -> bool {
        self.now
    }

    pub fn gave_up(&mut self) {
        *self = Self { now: true, ever: true };
    }

    /// The file on the server is shorter than the list says. The next one may be fine.
    pub fn cut_short(&mut self) {
        self.ever = true;
    }

    /// Whether something is missing from what was read, although the server may have it.
    pub fn ever(&self) -> bool {
        self.ever
    }
}

/// The connection that all downloads share. While it is down only one of them asks at a time, after a growing pause, and
/// the others wait. A game that lacks a hundred pieces then doesn't ask for a hundred again and again.
pub struct Line {
    /// While it is down: when somebody may ask next, and the pause before that.
    down: Option<(Instant, Duration)>,
}

impl Line {
    pub const fn new() -> Self {
        Self { down: None }
    }

    /// How long to wait before looking again. `None` means go ahead.
    pub fn wait(&mut self, now: Instant) -> Option<Duration> {
        let (next, pause) = self.down?;
        if now < next {
            return Some(next - now);
        }
        // The one who asks now. The next one's turn comes if there is no answer until then.
        let pause = longer(pause);
        self.down = Some((now + pause, pause));
        None
    }

    pub fn failed(&mut self, now: Instant) {
        match self.down {
            None => self.down = Some((now + FIRST_PAUSE, FIRST_PAUSE)),
            Some((next, pause)) if now >= next => self.down = Some((now + pause, pause)),
            // One of many that failed together, or the one who asked in the current pause.
            Some(_) => {}
        }
    }

    pub fn answered(&mut self) {
        self.down = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_dead_network_is_asked_once_per_pause_however_many_wait() {
        let start = Instant::now();
        let mut line = Line::new();
        assert_eq!(line.wait(start), None);
        for _ in 0..100 {
            line.failed(start);
        }
        let mut asked = Vec::new();
        for at in (0..20_000).step_by(100) {
            let now = start + ms(at);
            for _ in 0..100 {
                if line.wait(now).is_none() {
                    asked.push(at);
                    line.failed(now);
                }
            }
        }
        assert_eq!(asked, [500, 1500, 3500, 7500, 11500, 15500, 19500]);
    }

    #[test]
    fn everybody_goes_ahead_after_the_first_answer() {
        let start = Instant::now();
        let mut line = Line::new();
        line.failed(start);
        assert_eq!(line.wait(start + ms(200)), Some(ms(300)));
        assert_eq!(line.wait(start + ms(500)), None);
        assert_eq!(line.wait(start + ms(500)), Some(ms(1000)), "one at a time");
        line.answered();
        assert_eq!(line.wait(start + ms(501)), None);
        assert_eq!(line.wait(start + ms(501)), None);
        line.failed(start + ms(600));
        assert_eq!(line.wait(start + ms(600)), Some(FIRST_PAUSE), "the next loss starts over");
    }

    #[test]
    fn one_that_never_hears_back_does_not_keep_the_others_waiting() {
        let start = Instant::now();
        let mut line = Line::new();
        line.failed(start);
        assert_eq!(line.wait(start + ms(500)), None);
        assert_eq!(line.wait(start + ms(1500)), None);
        line.failed(start + ms(9000));
        assert_eq!(line.wait(start + ms(9000)), Some(ms(2000)), "a late failure starts the pause again");
    }

    #[test]
    fn a_file_that_always_answers_with_an_error_is_given_up() {
        let mut answers = Answers::default();
        assert!((1..SERVER_ERRORS).all(|_| !answers.failed()));
        assert!(answers.failed());
        let mut answers = Answers::default();
        assert!((1..SHORT_ANSWERS).all(|_| !answers.short()));
        assert!(answers.short());
    }

    #[test]
    fn after_one_read_gave_up_the_next_ones_do_until_the_server_answers() {
        let mut trouble = Trouble::default();
        assert!(!trouble.lasts() && !trouble.ever());
        trouble.gave_up();
        assert!(trouble.lasts() && trouble.ever());
        trouble.answered();
        assert!(!trouble.lasts() && trouble.ever());
        let mut answers = Answers::default();
        answers.failed();
        assert!(!answers.refused(), "a hiccup");
        for _ in 1..REFUSALS { answers.failed(); }
        assert!(answers.refused());
        let mut trouble = Trouble::default();
        trouble.cut_short();
        assert!(!trouble.lasts() && trouble.ever());
    }

    #[test]
    fn only_answers_that_may_change_are_asked_for_again() {
        assert!([408, 425, 429, 500, 502, 503, 504].into_iter().all(may_pass));
        assert!(![200, 206, 400, 401, 403, 404, 410, 416].into_iter().any(may_pass));
    }
}
