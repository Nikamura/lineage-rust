//! Long work in slices that needs the renderer now and then. The renderer draws between the slices, so the work can't keep
//! it: it hands over what it wants done and gets the result back.

use killer_platform::lost_reads;
use killer_platform::slices::{self, Work};
use killer_platform::time::{Duration, Instant};
use killer_render::renderer::Renderer;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

type Task = Box<dyn FnOnce(&mut Renderer)>;

#[derive(Clone, Default)]
pub struct Stage(Rc<RefCell<Option<Task>>>);

impl Stage {
    pub async fn with<T: 'static>(&self, task: impl FnOnce(&mut Renderer) -> T + 'static) -> T {
        let done = Rc::new(RefCell::new(None));
        let result = done.clone();
        *self.0.borrow_mut() = Some(Box::new(move |renderer| *result.borrow_mut() = Some(task(renderer))));
        std::future::poll_fn(move |_| done.borrow_mut().take().map_or(Poll::Pending, Poll::Ready)).await
    }
}

/// Work that hands its tasks to a stage.
pub struct Staged<T> {
    stage: Stage,
    work: Work<T>,
    lost: bool,
    refused: bool,
    /// Whether the graphics card still has to do what the last turn of `advance_behind` gave it.
    busy: Arc<AtomicBool>,
    drew: bool,
}

impl<T> Staged<T> {
    pub fn new<W: Future<Output = T> + 'static>(work: impl FnOnce(Stage) -> W) -> Self {
        let stage = Stage::default();
        Self { work: Box::pin(work(stage.clone())), stage, lost: false, refused: false, busy: Default::default(), drew: false }
    }

    /// Goes on for about as long as `time`, or until the work has to wait for something.
    pub fn advance(&mut self, renderer: &mut Renderer, time: Duration) -> Poll<T> {
        let (lost, all) = (lost_reads::count(), lost_reads::count_all());
        let result = self.go_on(renderer, time);
        self.lost |= lost_reads::count() != lost;
        self.refused |= lost_reads::count_all() != all;
        result
    }

    /// Like `advance`, but never ahead of the graphics card. A browser hands it the work through another process, and once
    /// enough is waiting there, the next call to it holds up the picture until all of that is done.
    pub fn advance_behind(&mut self, renderer: &mut Renderer, time: Duration) -> Poll<T> {
        if self.busy.load(Ordering::Acquire) { return Poll::Pending; }
        self.drew = false;
        let result = self.advance(renderer, time);
        if self.drew && result.is_pending() {
            self.busy.store(true, Ordering::Release);
            let busy = self.busy.clone();
            renderer.queue().on_submitted_work_done(move || busy.store(false, Ordering::Release));
        }
        result
    }

    /// Whether the server refused something that the work needed. What comes of it then isn't whole.
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// Whether the server refused anything, even if the work can do without. If the work failed, it may succeed later.
    pub fn refused(&self) -> bool {
        self.refused
    }

    fn go_on(&mut self, renderer: &mut Renderer, time: Duration) -> Poll<T> {
        let started = Instant::now();
        loop {
            let left = time.saturating_sub(started.elapsed());
            if let Poll::Ready(result) = slices::advance(self.work.as_mut(), left) { return Poll::Ready(result); }
            let Some(task) = self.stage.0.borrow_mut().take() else { return Poll::Pending };
            task(renderer);
            self.drew = true;
            if started.elapsed() >= time { return Poll::Pending; }
        }
    }

    /// Does everything now, and waits for the files it needs.
    pub fn finish(mut self, renderer: &mut Renderer) -> T {
        loop {
            if let Poll::Ready(result) = slices::go_on(self.work.as_mut()) { return result; }
            let task = self.stage.0.borrow_mut().take();
            task.expect("outside of a slice the work stops only for the renderer")(renderer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use killer_render::headless::Headless;

    /// Counts the tiles after each of three steps, with a rest after every one.
    fn counting() -> Staged<Vec<usize>> {
        Staged::new(async |stage: Stage| {
            let mut counts = Vec::new();
            for name in ["22_22", "22_23", "22_24"] {
                counts.push(stage.with(move |renderer| {
                    renderer.add_tile(name, &Default::default(), &mut NoTextures);
                    renderer.tiles().count()
                }).await);
                slices::pause().await;
            }
            counts
        })
    }

    struct NoTextures;

    impl killer_render::textures::TextureSource for NoTextures {
        fn texture(&mut self, path: &str) -> std::sync::Arc<killer_assets::textures::TextureData> {
            panic!("nobody needs {path}")
        }
    }

    #[test]
    fn staged_work_gets_the_renderer_between_its_slices() {
        let mut headless = Headless::new(32, 32).unwrap();
        let mut work = counting();
        for tiles in 1..=3 {
            assert!(work.advance(headless.renderer_mut(), Duration::from_secs(60)).is_pending());
            assert_eq!(headless.renderer_mut().tiles().count(), tiles);
        }
        assert_eq!(work.advance(headless.renderer_mut(), Duration::from_secs(60)), Poll::Ready(vec![1, 2, 3]));
    }

    #[test]
    fn behind_the_card_the_next_turn_waits_until_it_is_done() {
        let mut headless = Headless::new(32, 32).unwrap();
        let mut work = counting();
        let long = Duration::from_secs(60);
        assert!(work.advance_behind(headless.renderer_mut(), long).is_pending());
        work.busy.store(true, Ordering::Release);
        assert!(work.advance_behind(headless.renderer_mut(), long).is_pending());
        assert_eq!(headless.renderer_mut().tiles().count(), 1, "the card isn't done yet");
        let mut counts = Poll::Pending;
        for _ in 0..3 {
            headless.renderer_mut().queue().submit([]);
            headless.renderer_mut().device().poll(wgpu::PollType::wait_indefinitely()).unwrap();
            work.busy.store(false, Ordering::Release);
            counts = work.advance_behind(headless.renderer_mut(), long);
        }
        assert_eq!(counts, Poll::Ready(vec![1, 2, 3]));
    }

    #[test]
    fn without_time_a_slice_still_gets_one_task_done() {
        let mut headless = Headless::new(32, 32).unwrap();
        let mut work = counting();
        assert!(work.advance(headless.renderer_mut(), Duration::ZERO).is_pending());
        assert_eq!(headless.renderer_mut().tiles().count(), 1);
    }

    #[test]
    fn work_that_was_refused_a_file_says_so_but_not_because_of_reads_outside_of_it() {
        let mut headless = Headless::new(32, 32).unwrap();
        let mut work = Staged::new(async |stage: Stage| {
            slices::pause().await;
            stage.with(|_| lost_reads::note()).await;
        });
        let mut spared = Staged::new(async |stage: Stage| stage.with(|_| lost_reads::spared(lost_reads::note)).await);
        assert!(spared.advance(headless.renderer_mut(), Duration::from_secs(60)).is_ready());
        assert!(spared.refused() && !spared.lost());
        lost_reads::note();
        assert!(work.advance(headless.renderer_mut(), Duration::from_secs(60)).is_pending());
        lost_reads::note();
        assert!(!work.lost());
        assert!(work.advance(headless.renderer_mut(), Duration::from_secs(60)).is_ready());
        assert!(work.lost());
    }

    #[test]
    fn finished_at_once_the_work_does_the_same() {
        let mut headless = Headless::new(32, 32).unwrap();
        assert_eq!(counting().finish(headless.renderer_mut()), [1, 2, 3]);
    }
}
