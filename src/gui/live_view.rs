//! Live input feed for the binding pages: what is pressed right now on the keyboard, the mouse
//! and any controller, and which controller outputs that drives. Every page reads the same
//! snapshot, so a press lights up the key, the mouse button and the controller button together.

use crate::{Dialog, PadApp, Tab};
use eframe::egui;
use padbridge::keys::{MouseButton, Source, WheelDir};
use padbridge::live::{active_outputs, poll_keys_and_buttons, Controllers, LiveInputs};
use padbridge::pad::Output;
use std::time::{Duration, Instant};

/// One frame's view of live input.
#[derive(Default)]
pub struct LiveView {
    /// Keys, mouse buttons and wheel directions held right now.
    pub sources: Vec<Source>,
    /// Controller outputs pressed right now: from held inputs through the bindings, and from
    /// connected controllers (including padbridge's own virtual one while mapping).
    pub outputs: Vec<Output>,
    /// Outputs pressed on a real or virtual controller (not just implied by a binding).
    pub pad_outputs: Vec<Output>,
    /// Connected XInput slots (0..3).
    pub pads: Vec<u32>,
    prev_sources: Vec<Source>,
    prev_pad_outputs: Vec<Output>,
}

impl LiveView {
    pub fn source_on(&self, s: Source) -> bool {
        self.sources.contains(&s)
    }
    pub fn output_on(&self, o: Output) -> bool {
        self.outputs.contains(&o)
    }
    pub fn pad_output_on(&self, o: Output) -> bool {
        self.pad_outputs.contains(&o)
    }
}

/// Feeds that need to live across frames.
pub struct LiveFeeds {
    controllers: Controllers,
    /// Wheel notches seen by this window (Windows has no wheel "state" to poll).
    wheel: LiveInputs,
}

impl Default for LiveFeeds {
    fn default() -> Self {
        LiveFeeds {
            controllers: Controllers::new(),
            wheel: LiveInputs::default(),
        }
    }
}

fn push_unique<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if !v.contains(&x) {
        v.push(x);
    }
}

impl PadApp {
    /// Reads every live feed once per frame and applies "press to select".
    pub fn poll_live(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let mut sources = poll_keys_and_buttons();
        if let Some(rt) = &self.runtime {
            for s in rt.held_sources() {
                push_unique(&mut sources, s);
            }
        }
        let scroll = ctx.input(|i| i.raw_scroll_delta);
        if scroll.y != 0.0 {
            let dir = if scroll.y > 0.0 {
                WheelDir::Up
            } else {
                WheelDir::Down
            };
            self.feeds.wheel.flash(Source::Wheel(dir), now);
        }
        if scroll.x != 0.0 {
            let dir = if scroll.x > 0.0 {
                WheelDir::Left
            } else {
                WheelDir::Right
            };
            self.feeds.wheel.flash(Source::Wheel(dir), now);
        }
        for s in self.feeds.wheel.snapshot(now) {
            push_unique(&mut sources, s);
        }

        // For screenshots: PADBRIDGE_DEMO_LIVE="W,MouseLeft" holds inputs,
        // PADBRIDGE_DEMO_PAD="A,RT" presses controller buttons.
        if let Ok(list) = std::env::var("PADBRIDGE_DEMO_LIVE") {
            for s in list.split(',').filter_map(|n| Source::parse(n.trim()).ok()) {
                push_unique(&mut sources, s);
            }
        }
        let mut pad_outputs = Vec::new();
        let mut pads = Vec::new();
        if let Ok(list) = std::env::var("PADBRIDGE_DEMO_PAD") {
            for o in list.split(',').filter_map(|n| Output::parse(n.trim())) {
                push_unique(&mut pad_outputs, o);
            }
            pads.push(0);
        }
        for (slot, report) in self.feeds.controllers.poll() {
            pads.push(slot);
            for o in active_outputs(&report) {
                push_unique(&mut pad_outputs, o);
            }
        }
        if let Some(rt) = &self.runtime {
            for o in active_outputs(&rt.last_report()) {
                push_unique(&mut pad_outputs, o);
            }
        }
        let mut outputs = pad_outputs.clone();
        for s in &sources {
            for o in self.cfg.bindings.outputs(*s) {
                push_unique(&mut outputs, *o);
            }
        }

        let fresh: Vec<Source> = sources
            .iter()
            .copied()
            .filter(|s| !self.live.prev_sources.contains(s))
            .collect();
        let fresh_pad: Vec<Output> = pad_outputs
            .iter()
            .copied()
            .filter(|o| !self.live.prev_pad_outputs.contains(o))
            .collect();

        // Press to select: only while this window has focus and nothing else wants the keys.
        let focused = ctx.input(|i| i.focused);
        let free = focused
            && !ctx.wants_keyboard_input()
            && self.recording.is_none()
            && matches!(self.dialog, Dialog::None);
        if free {
            match self.tab {
                Tab::Keyboard => {
                    if let Some(s) = fresh.iter().rev().find(|s| matches!(s, Source::Key(_))) {
                        self.selected_input = Some(*s);
                    }
                }
                Tab::Mouse => {
                    // Left and right clicks are for using the app itself.
                    if let Some(s) = fresh.iter().rev().find(|s| {
                        matches!(
                            s,
                            Source::Wheel(_)
                                | Source::Mouse(
                                    MouseButton::Middle | MouseButton::X1 | MouseButton::X2
                                )
                        )
                    }) {
                        self.selected_input = Some(*s);
                    }
                }
                Tab::Controller => {
                    if let Some(o) = fresh_pad.last() {
                        self.selected_output = Some(*o);
                    }
                }
                _ => {}
            }
        }

        self.live = LiveView {
            prev_sources: sources.clone(),
            prev_pad_outputs: pad_outputs.clone(),
            sources,
            outputs,
            pad_outputs,
            pads,
        };

        // Keep polling: fast while anything is lit or the window is in front.
        let lit = !self.live.sources.is_empty() || !self.live.outputs.is_empty();
        let ms = if lit || focused { 30 } else { 120 };
        ctx.request_repaint_after(Duration::from_millis(ms));
    }
}
