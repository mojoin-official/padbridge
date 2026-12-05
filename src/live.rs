//! What is being pressed right now, for the app's live highlights.
//!
//! Three feeds are combined by the app:
//! * [`LiveInputs`]: edges seen by the mapping thread while padbridge is running (it swallows
//!   the keys it maps, so Windows' own key state no longer shows them);
//! * [`poll_keys_and_buttons`]: Windows' key state, which works while padbridge is stopped;
//! * [`Controllers`]: real (and virtual) XInput controllers.
//!
//! [`active_outputs`] turns a controller report into the outputs it shows as pressed.

use crate::keys::{MouseButton, Source};
use crate::layout;
use crate::pad::{Output, Report};
use std::time::{Duration, Instant};

/// How long a wheel notch stays lit (a notch has no "up" edge).
pub const WHEEL_FLASH: Duration = Duration::from_millis(180);

/// Held inputs and recent wheel notches, fed from input edges.
#[derive(Default, Debug)]
pub struct LiveInputs {
    held: Vec<Source>,
    flashes: Vec<(Source, Instant)>,
}

impl LiveInputs {
    pub fn down(&mut self, src: Source) {
        if !self.held.contains(&src) {
            self.held.push(src);
        }
    }

    pub fn up(&mut self, src: Source) {
        self.held.retain(|s| *s != src);
    }

    /// A one-shot input such as a wheel notch.
    pub fn flash(&mut self, src: Source, now: Instant) {
        self.flashes.retain(|(s, _)| *s != src);
        self.flashes.push((src, now));
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.flashes.clear();
    }

    /// Everything held now, plus wheel notches from the last [`WHEEL_FLASH`].
    pub fn snapshot(&mut self, now: Instant) -> Vec<Source> {
        self.flashes
            .retain(|(_, t)| now.saturating_duration_since(*t) < WHEEL_FLASH);
        let mut out = self.held.clone();
        for (s, _) in &self.flashes {
            if !out.contains(s) {
                out.push(*s);
            }
        }
        out
    }
}

/// Stick deflection (of 32767) that counts as "pushed" in a direction.
pub const STICK_LIT: i16 = 9000;
/// Trigger travel (of 255) that counts as pressed.
pub const TRIGGER_LIT: u8 = 30;

/// The outputs a controller report shows as pressed.
pub fn active_outputs(r: &Report) -> Vec<Output> {
    let mut out = Vec::new();
    for o in Output::ALL {
        let on = match o {
            Output::DpadUp => r.buttons & crate::pad::BTN_DPAD_UP != 0,
            Output::DpadDown => r.buttons & crate::pad::BTN_DPAD_DOWN != 0,
            Output::DpadLeft => r.buttons & crate::pad::BTN_DPAD_LEFT != 0,
            Output::DpadRight => r.buttons & crate::pad::BTN_DPAD_RIGHT != 0,
            Output::Lt => r.left_trigger >= TRIGGER_LIT,
            Output::Rt => r.right_trigger >= TRIGGER_LIT,
            Output::LsUp => r.thumb_ly >= STICK_LIT,
            Output::LsDown => r.thumb_ly <= -STICK_LIT,
            Output::LsLeft => r.thumb_lx <= -STICK_LIT,
            Output::LsRight => r.thumb_lx >= STICK_LIT,
            Output::RsUp => r.thumb_ry >= STICK_LIT,
            Output::RsDown => r.thumb_ry <= -STICK_LIT,
            Output::RsLeft => r.thumb_rx <= -STICK_LIT,
            Output::RsRight => r.thumb_rx >= STICK_LIT,
            Output::Walk => false,
            other => other.button_bit().is_some_and(|b| r.buttons & b != 0),
        };
        if on {
            out.push(o);
        }
    }
    out
}

/// Windows virtual-key code for a padbridge key id (scan code, `0xE000 | code` if extended).
#[cfg(windows)]
fn vk_for(id: crate::keys::KeyId) -> Option<i32> {
    // Keys whose scan code does not map back to the right virtual key.
    let fixed = match id {
        crate::keys::KEY_PAUSE => Some(0x13),
        crate::keys::KEY_NUMLOCK => Some(0x90),
        0x47 => Some(0x67), // numpad 7..9
        0x48 => Some(0x68),
        0x49 => Some(0x69),
        0x4B => Some(0x64), // numpad 4..6
        0x4C => Some(0x65),
        0x4D => Some(0x66),
        0x4F => Some(0x61), // numpad 1..3
        0x50 => Some(0x62),
        0x51 => Some(0x63),
        0x52 => Some(0x60), // numpad 0
        0x53 => Some(0x6E), // numpad decimal
        _ => None,
    };
    if fixed.is_some() {
        return fixed;
    }
    // MAPVK_VSC_TO_VK_EX understands the 0xE0 prefix in the high byte.
    let vk = unsafe { crate::sys::MapVirtualKeyW(u32::from(id), 3) };
    (vk != 0).then_some(vk as i32)
}

/// Keys and mouse buttons Windows reports as held right now. Sees everything while padbridge is
/// stopped; while it runs, keys it swallows are missing here (use [`LiveInputs`] for those).
#[cfg(windows)]
pub fn poll_keys_and_buttons() -> Vec<Source> {
    use std::sync::OnceLock;
    static TABLE: OnceLock<Vec<(Source, i32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = Vec::new();
        for s in layout::KEYBOARD.iter().chain(layout::MOUSE.iter()) {
            let src = layout::slot_source(s);
            let vk = match src {
                Source::Key(id) => vk_for(id),
                Source::Mouse(MouseButton::Left) => Some(0x01),
                Source::Mouse(MouseButton::Right) => Some(0x02),
                Source::Mouse(MouseButton::Middle) => Some(0x04),
                Source::Mouse(MouseButton::X1) => Some(0x05),
                Source::Mouse(MouseButton::X2) => Some(0x06),
                Source::Wheel(_) => None,
            };
            if let Some(vk) = vk {
                t.push((src, vk));
            }
        }
        t
    });
    table
        .iter()
        .filter(|(_, vk)| unsafe { crate::sys::GetAsyncKeyState(*vk) } as u16 & 0x8000 != 0)
        .map(|(s, _)| *s)
        .collect()
}

#[cfg(not(windows))]
pub fn poll_keys_and_buttons() -> Vec<Source> {
    let _ = (layout::KEYBOARD, MouseButton::Left);
    Vec::new()
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct XInputState {
    packet: u32,
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[cfg(windows)]
const _: () = assert!(std::mem::size_of::<XInputState>() == 16);

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

/// Reads XInput controllers. Connected slots are read every call; empty slots are checked
/// only every couple of seconds, because asking an empty slot is slow.
pub struct Controllers {
    get_state: Option<XInputGetStateFn>,
    connected: [bool; 4],
    next_scan: Instant,
}

impl Default for Controllers {
    fn default() -> Self {
        Self::new()
    }
}

impl Controllers {
    pub fn new() -> Controllers {
        Controllers {
            get_state: load_xinput(),
            connected: [false; 4],
            next_scan: Instant::now(),
        }
    }

    /// Connected controllers as (slot 0..3, report).
    pub fn poll(&mut self) -> Vec<(u32, Report)> {
        let Some(get) = self.get_state else {
            return Vec::new();
        };
        let now = Instant::now();
        let scan = now >= self.next_scan;
        if scan {
            self.next_scan = now + Duration::from_secs(2);
        }
        let mut out = Vec::new();
        for slot in 0..4u32 {
            if !scan && !self.connected[slot as usize] {
                continue;
            }
            let mut st = XInputState::default();
            let ok = unsafe { get(slot, &mut st) } == 0;
            self.connected[slot as usize] = ok;
            if ok {
                out.push((
                    slot,
                    Report {
                        buttons: st.buttons,
                        left_trigger: st.left_trigger,
                        right_trigger: st.right_trigger,
                        thumb_lx: st.thumb_lx,
                        thumb_ly: st.thumb_ly,
                        thumb_rx: st.thumb_rx,
                        thumb_ry: st.thumb_ry,
                    },
                ));
            }
        }
        out
    }
}

#[cfg(windows)]
fn load_xinput() -> Option<XInputGetStateFn> {
    for name in ["xinput1_4.dll", "xinput9_1_0.dll"] {
        let lib = unsafe { crate::sys::LoadLibraryW(crate::sys::wide(name).as_ptr()) };
        if lib.is_null() {
            continue;
        }
        let f = unsafe { crate::sys::GetProcAddress(lib, c"XInputGetState".as_ptr().cast()) };
        if !f.is_null() {
            return Some(unsafe {
                std::mem::transmute::<*const std::ffi::c_void, XInputGetStateFn>(f)
            });
        }
    }
    None
}

#[cfg(not(windows))]
fn load_xinput() -> Option<XInputGetStateFn> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::WheelDir;

    #[test]
    fn held_and_released() {
        let mut l = LiveInputs::default();
        let w = Source::parse("W").unwrap();
        let now = Instant::now();
        l.down(w);
        l.down(w);
        assert_eq!(l.snapshot(now), vec![w]);
        l.up(w);
        assert!(l.snapshot(now).is_empty());
    }

    #[test]
    fn wheel_flash_fades() {
        let mut l = LiveInputs::default();
        let up = Source::Wheel(WheelDir::Up);
        let t0 = Instant::now();
        l.flash(up, t0);
        assert_eq!(l.snapshot(t0 + Duration::from_millis(50)), vec![up]);
        assert!(l.snapshot(t0 + WHEEL_FLASH).is_empty());
    }

    #[test]
    fn report_to_outputs() {
        let r = Report {
            buttons: crate::pad::BTN_A | crate::pad::BTN_DPAD_LEFT,
            left_trigger: 0,
            right_trigger: 200,
            thumb_lx: 0,
            thumb_ly: 20000,
            thumb_rx: -32767,
            thumb_ry: 100,
        };
        let o = active_outputs(&r);
        assert_eq!(
            o,
            vec![
                Output::A,
                Output::DpadLeft,
                Output::Rt,
                Output::LsUp,
                Output::RsLeft
            ]
        );
        assert!(active_outputs(&Report::default()).is_empty());
    }
}
