//! Translate browser pointer IDs and backing pixels into the same touch stream as UIKit.
use super::WebClient;
use crate::{
    mobile::{Layout, Mobile},
    touch::Touches,
};
use killer_platform::time::Instant;
use wasm_bindgen::prelude::*;
use winit::{
    dpi::PhysicalPosition,
    event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent},
};

#[derive(Default)]
pub(super) struct BrowserTouch {
    pub layout: Option<Layout>,
    pub login: Mobile,
    touches: Touches,
    cursor: (f32, f32),
    buttons: u32,
}

#[wasm_bindgen]
impl WebClient {
    pub fn set_mobile_view(&mut self, dpr: f32, left: f32, top: f32, right: f32, bottom: f32) {
        self.scale = dpr.max(0.1);
        let layout = Layout::browser((self.config.width, self.config.height), self.scale, [left, top, right, bottom]);
        self.touch_input.layout = Some(layout);
        self.touch_input.touches.set_scale(layout.density as f64);
        if let Some(runtime) = &mut self.runtime {
            runtime.layout = Some(layout);
        }
    }

    // DOM focus must happen synchronously in the pointer-up event. Publish
    // only geometry to the main thread, never the field contents.
    pub fn keyboard_targets(&self) -> Vec<f32> {
        let Some(l) = self.touch_input.layout else { return vec![] };
        let rects = if let Some(runtime) = &self.runtime {
            runtime.mobile.input_rects(l, false)
        } else if self.c4_lobby()
            && self.lobby.as_ref().is_some_and(|v| v.lobby.screen == crate::lobby::LobbyScreen::Login)
        {
            self.touch_input.login.input_rects(l, true)
        } else {
            return vec![];
        };
        rects
            .into_iter()
            .flat_map(|r| [r.left(), r.top(), r.right(), r.bottom()])
            .map(|v| v * l.density / self.scale)
            .collect()
    }

    pub fn touch(&mut self, kind: &str, id: u32, x: f32, y: f32) {
        let Some(layout) = self.touch_input.layout else { return };
        let phase = match kind {
            "down" => TouchPhase::Started,
            "move" => TouchPhase::Moved,
            "up" => TouchPhase::Ended,
            "cancel" => TouchPhase::Cancelled,
            _ => return,
        };
        let t = Touch {
            device_id: DeviceId::dummy(),
            phase,
            id: id.into(),
            force: None,
            location: PhysicalPosition::new((x * self.scale) as f64, (y * self.scale) as f64),
        };
        let c4 = self.c4_lobby();
        if c4
            && let Some(lobby) = &mut self.lobby
            && lobby.touch_login(layout, &mut self.touch_input.login, t)
        {
            return;
        }
        self.touch_input.touches.set_direct(c4);
        let mut input = vec![t];
        if let Some(runtime) = &mut self.runtime {
            let busy = runtime.mobile.busy(&runtime.ui);
            self.touch_input.touches.set_world_input(!busy);
            if let Some(events) = runtime.mobile.board_touch(layout, t, runtime.scale, &mut runtime.ui) {
                self.touch_events(events);
                return;
            }
            if runtime.mobile.handle(
                layout,
                t,
                &mut runtime.ui,
                &mut runtime.world,
                &mut runtime.orbit,
                !runtime.online,
            ) {
                return;
            }
            if !busy && (phase != TouchPhase::Started || layout.on_stick(t)) {
                input = runtime.joystick.handle(
                    t,
                    (self.config.width as f64, self.config.height as f64),
                    layout.density as f64,
                );
            }
        }
        for t in input {
            let events = self.touch_input.touches.handle(t, Instant::now());
            self.touch_events(events);
        }
        let delta = self.touch_input.touches.take_zoom();
        if delta != 0.
            && let Some(runtime) = &mut self.runtime
        {
            runtime.orbit.touch_zoom(delta);
        }
    }
}

impl WebClient {
    /// The sign-in panel is shared with iOS, even when the world uses
    /// keyboard controls. Keep the form and its hit boxes on the same scale.
    pub(super) fn login_layout(&self) -> Layout {
        self.touch_input.layout.unwrap_or_else(|| {
            let size = (self.config.width, self.config.height);
            let density = (size.0 as f32 / 960.).min(size.1 as f32 / 540.).clamp(self.scale, self.scale * 1.5);
            Layout::browser(size, density, [0.; 4])
        })
    }

    pub(super) fn desktop_login_pointer(&mut self, kind: &str, x: f32, y: f32, button: i32) -> bool {
        if self.touch_input.layout.is_some() {
            return false;
        }
        let phase = match (kind, button) {
            ("down", 0) => TouchPhase::Started,
            ("up", 0) => TouchPhase::Ended,
            ("cancel", _) => TouchPhase::Cancelled,
            _ => return false,
        };
        let layout = self.login_layout();
        let touch = Touch {
            device_id: DeviceId::dummy(),
            phase,
            id: 0,
            force: None,
            location: PhysicalPosition::new((x * self.scale) as f64, (y * self.scale) as f64),
        };
        let handled =
            self.lobby.as_mut().is_some_and(|lobby| lobby.touch_login(layout, &mut self.touch_input.login, touch));
        // There is no software keyboard to move the form above on desktop.
        self.touch_input.login.editing = false;
        handled
    }

    pub(super) fn tick_touch(&mut self) {
        if self.touch_input.layout.is_none() {
            return;
        }
        let now = Instant::now();
        if let Some(runtime) = &mut self.runtime {
            for t in runtime.joystick.tick(now) {
                let events = self.touch_input.touches.handle(t, now);
                self.touch_events(events);
            }
        }
        let events = self.touch_input.touches.tick(now);
        self.touch_events(events);
    }

    fn touch_events(&mut self, events: Vec<WindowEvent>) {
        for event in events {
            let (x, y) = self.touch_input.cursor;
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    let scale = if let Some(runtime) = &self.runtime {
                        runtime.scale
                    } else if self.c4_lobby() {
                        self.touch_input.layout.unwrap().scale(None, Some(self.lobby.as_ref().unwrap().lobby.screen))
                    } else {
                        self.scale
                    };
                    let (nx, ny) = (position.x as f32 / scale, position.y as f32 / scale);
                    self.touch_input.cursor = (nx, ny);
                    self.pointer("move", nx, ny, nx - x, ny - y, self.touch_input.buttons, -1);
                }
                WindowEvent::MouseInput { button, state, .. } => {
                    let down = state == ElementState::Pressed;
                    let right = button == MouseButton::Right;
                    self.touch_input.buttons = if !down {
                        0
                    } else if right {
                        2
                    } else {
                        1
                    };
                    self.pointer(
                        if down { "down" } else { "up" },
                        x,
                        y,
                        0.,
                        0.,
                        self.touch_input.buttons,
                        if right { 2 } else { 0 },
                    );
                }
                WindowEvent::MouseWheel { delta: MouseScrollDelta::LineDelta(_, ticks), .. } => {
                    self.wheel(x as i32, y as i32, ticks)
                }
                _ => {}
            }
        }
    }
}
