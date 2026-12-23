//! macOS: keyboard and mouse through Quartz events. Needs Accessibility permission
//! (System Settings > Privacy & Security > Accessibility) for the app that runs the receiver.
//! A virtual gamepad needs an Apple entitlement (com.apple.developer.hid.virtual.device), so on
//! Mac the phone uses keyboard and mouse mode.

use core_graphics::display::CGDisplay;
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;

use super::Output;
use crate::keys;
use crate::proto::{MouseIn, Pad, CAP_KEYBOARD, CAP_MOUSE};

pub struct Mac {
    held: Vec<u8>,
    buttons: u8,
    warned_media: bool,
}

fn source() -> Option<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok()
}

fn flags_for(held: &[u8]) -> CGEventFlags {
    let mut f = CGEventFlags::CGEventFlagNull;
    for u in held {
        f |= match u {
            0xE0 | 0xE4 => CGEventFlags::CGEventFlagControl,
            0xE1 | 0xE5 => CGEventFlags::CGEventFlagShift,
            0xE2 | 0xE6 => CGEventFlags::CGEventFlagAlternate,
            0xE3 | 0xE7 => CGEventFlags::CGEventFlagCommand,
            _ => CGEventFlags::CGEventFlagNull,
        };
    }
    f
}

/// Union of all screens, so the pointer can cross displays but not leave them.
fn screen_bounds() -> (f64, f64, f64, f64) {
    let ids = CGDisplay::active_displays().unwrap_or_default();
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for id in ids {
        let r = CGDisplay::new(id).bounds();
        b.0 = b.0.min(r.origin.x);
        b.1 = b.1.min(r.origin.y);
        b.2 = b.2.max(r.origin.x + r.size.width - 1.0);
        b.3 = b.3.max(r.origin.y + r.size.height - 1.0);
    }
    if b.0 == f64::MAX { (0.0, 0.0, 1920.0, 1080.0) } else { b }
}

impl Mac {
    pub fn new() -> anyhow::Result<Self> {
        if source().is_none() {
            anyhow::bail!("cannot create a Quartz event source");
        }
        Ok(Self { held: Vec::new(), buttons: 0, warned_media: false })
    }

    fn key(&self, usage: u8, down: bool) {
        let Some((_, _, code)) = keys::lookup(usage) else { return };
        let Some(src) = source() else { return };
        if let Ok(ev) = CGEvent::new_keyboard_event(src, code, down) {
            ev.set_flags(flags_for(&self.held));
            ev.post(CGEventTapLocation::HID);
        }
    }

    fn pointer(&self) -> CGPoint {
        source().and_then(|s| CGEvent::new(s).ok()).map(|e| e.location()).unwrap_or(CGPoint::new(0.0, 0.0))
    }

    fn post_mouse(&self, kind: CGEventType, at: CGPoint, button: CGMouseButton, dx: i64, dy: i64) {
        let Some(src) = source() else { return };
        if let Ok(ev) = CGEvent::new_mouse_event(src, kind, at, button) {
            // Games that read raw mouse deltas (mouse-look) use these fields, not the position.
            ev.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_X, dx);
            ev.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y, dy);
            ev.set_flags(flags_for(&self.held));
            ev.post(CGEventTapLocation::HID);
        }
    }
}

impl Output for Mac {
    fn caps(&self) -> u8 {
        CAP_KEYBOARD | CAP_MOUSE
    }

    fn pad(&mut self, _pad: &Pad) {}

    fn keys(&mut self, report: &[u8; 8]) {
        let now = keys::held(report);
        let (up, down) = keys::diff(&self.held, &now);
        // Flags must describe the state after each event, so update before posting.
        for u in up {
            self.held.retain(|h| *h != u);
            self.key(u, false);
        }
        for u in down {
            self.held.push(u);
            self.key(u, true);
        }
    }

    fn mouse(&mut self, m: &MouseIn) {
        let mut at = self.pointer();
        if m.dx != 0 || m.dy != 0 {
            let (x0, y0, x1, y1) = screen_bounds();
            at.x = (at.x + m.dx as f64).clamp(x0, x1);
            at.y = (at.y + m.dy as f64).clamp(y0, y1);
            let (kind, btn) = if self.buttons & 1 != 0 {
                (CGEventType::LeftMouseDragged, CGMouseButton::Left)
            } else if self.buttons & 2 != 0 {
                (CGEventType::RightMouseDragged, CGMouseButton::Right)
            } else if self.buttons & 4 != 0 {
                (CGEventType::OtherMouseDragged, CGMouseButton::Center)
            } else {
                (CGEventType::MouseMoved, CGMouseButton::Left)
            };
            self.post_mouse(kind, at, btn, m.dx as i64, m.dy as i64);
        }
        let changes = [
            (1u8, CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, CGMouseButton::Left),
            (2, CGEventType::RightMouseDown, CGEventType::RightMouseUp, CGMouseButton::Right),
            (4, CGEventType::OtherMouseDown, CGEventType::OtherMouseUp, CGMouseButton::Center),
        ];
        for (bit, down, up, btn) in changes {
            let was = self.buttons & bit != 0;
            let is = m.buttons & bit != 0;
            if was != is {
                self.post_mouse(if is { down } else { up }, at, btn, 0, 0);
            }
        }
        self.buttons = m.buttons;
        if m.wheel != 0 || m.pan != 0 {
            if let Some(src) = source() {
                // Positive wheel scrolls up on both HID and Quartz.
                if let Ok(ev) = CGEvent::new_scroll_event(src, ScrollEventUnit::LINE, 2, m.wheel as i32, m.pan as i32, 0) {
                    ev.post(CGEventTapLocation::HID);
                }
            }
        }
    }

    fn media(&mut self, usage: u16) {
        if usage != 0 && !self.warned_media {
            eprintln!("Media keys are not supported on Mac yet.");
            self.warned_media = true;
        }
    }
}
