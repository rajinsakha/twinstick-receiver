//! Linux: a virtual gamepad and a virtual keyboard-and-mouse through uinput.
//! Needs write access to /dev/uinput (add the user to the "input" group or a udev rule).

use evdev::uinput::{VirtualDevice, VirtualDeviceBuilder};
use evdev::{AbsInfo, AbsoluteAxisType, AttributeSet, EventType, InputEvent, Key, RelativeAxisType, UinputAbsSetup};

use super::Output;
use crate::keys;
use crate::proto::{button as b, MouseIn, Pad, CAP_GAMEPAD, CAP_KEYBOARD, CAP_MOUSE};

pub struct Linux {
    pad: VirtualDevice,
    kbm: VirtualDevice,
    held: Vec<u8>,
    buttons: u8,
    media: u16,
}

const PAD_BUTTONS: [(u16, Key); 11] = [
    (b::A, Key::BTN_SOUTH), (b::B, Key::BTN_EAST), (b::X, Key::BTN_WEST), (b::Y, Key::BTN_NORTH),
    (b::LB, Key::BTN_TL), (b::RB, Key::BTN_TR), (b::BACK, Key::BTN_SELECT), (b::START, Key::BTN_START),
    (b::GUIDE, Key::BTN_MODE), (b::LS, Key::BTN_THUMBL), (b::RS, Key::BTN_THUMBR),
];

fn media_key(u: u16) -> Option<Key> {
    Some(match u {
        0xCD => Key::KEY_PLAYPAUSE, 0xB5 => Key::KEY_NEXTSONG, 0xB6 => Key::KEY_PREVIOUSSONG, 0xB7 => Key::KEY_STOPCD,
        0xE2 => Key::KEY_MUTE, 0xE9 => Key::KEY_VOLUMEUP, 0xEA => Key::KEY_VOLUMEDOWN,
        0x223 => Key::KEY_HOMEPAGE, 0x224 => Key::KEY_BACK, _ => return None,
    })
}

impl Linux {
    pub fn new() -> anyhow::Result<Self> {
        let mut pk = AttributeSet::<Key>::new();
        for (_, k) in PAD_BUTTONS {
            pk.insert(k);
        }
        let stick = AbsInfo::new(0, -32767, 32767, 16, 128, 0);
        let trig = AbsInfo::new(0, 0, 255, 0, 0, 0);
        let hat = AbsInfo::new(0, -1, 1, 0, 0, 0);
        let pad = VirtualDeviceBuilder::new()?
            .name("Twinstick Gamepad")
            .with_keys(&pk)?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_X, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_Y, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_RX, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_RY, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_Z, trig))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_RZ, trig))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_HAT0X, hat))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisType::ABS_HAT0Y, hat))?
            .build()?;

        let mut kk = AttributeSet::<Key>::new();
        for r in keys::TABLE {
            kk.insert(Key::new(r.1));
        }
        for k in [Key::BTN_LEFT, Key::BTN_RIGHT, Key::BTN_MIDDLE] {
            kk.insert(k);
        }
        for u in [0xCD, 0xB5, 0xB6, 0xB7, 0xE2, 0xE9, 0xEA, 0x223, 0x224] {
            if let Some(k) = media_key(u) {
                kk.insert(k);
            }
        }
        let mut rel = AttributeSet::<RelativeAxisType>::new();
        for r in [RelativeAxisType::REL_X, RelativeAxisType::REL_Y, RelativeAxisType::REL_WHEEL, RelativeAxisType::REL_HWHEEL] {
            rel.insert(r);
        }
        let kbm = VirtualDeviceBuilder::new()?.name("Twinstick Keyboard and Mouse").with_keys(&kk)?.with_relative_axes(&rel)?.build()?;
        Ok(Self { pad, kbm, held: Vec::new(), buttons: 0, media: 0 })
    }
}

fn key_ev(k: Key, down: bool) -> InputEvent {
    InputEvent::new(EventType::KEY, k.code(), down as i32)
}

impl Output for Linux {
    fn caps(&self) -> u8 {
        CAP_GAMEPAD | CAP_KEYBOARD | CAP_MOUSE
    }

    fn pad(&mut self, p: &Pad) {
        let mut ev: Vec<InputEvent> = PAD_BUTTONS.iter().map(|(f, k)| key_ev(*k, p.buttons & f != 0)).collect();
        let (hx, hy) = match p.hat {
            0 => (0, -1), 1 => (1, -1), 2 => (1, 0), 3 => (1, 1), 4 => (0, 1), 5 => (-1, 1), 6 => (-1, 0), 7 => (-1, -1), _ => (0, 0),
        };
        let abs = |a: AbsoluteAxisType, v: i32| InputEvent::new(EventType::ABSOLUTE, a.0, v);
        ev.extend([
            abs(AbsoluteAxisType::ABS_X, p.lx as i32), abs(AbsoluteAxisType::ABS_Y, p.ly as i32),
            abs(AbsoluteAxisType::ABS_RX, p.rx as i32), abs(AbsoluteAxisType::ABS_RY, p.ry as i32),
            abs(AbsoluteAxisType::ABS_Z, p.lt as i32), abs(AbsoluteAxisType::ABS_RZ, p.rt as i32),
            abs(AbsoluteAxisType::ABS_HAT0X, hx), abs(AbsoluteAxisType::ABS_HAT0Y, hy),
        ]);
        let _ = self.pad.emit(&ev);
    }

    fn keys(&mut self, report: &[u8; 8]) {
        let now = keys::held(report);
        let (up, down) = keys::diff(&self.held, &now);
        let mut ev = Vec::new();
        for (list, d) in [(up, false), (down, true)] {
            for u in list {
                if let Some((code, _, _)) = keys::lookup(u) {
                    ev.push(key_ev(Key::new(code), d));
                }
            }
        }
        self.held = now;
        if !ev.is_empty() {
            let _ = self.kbm.emit(&ev);
        }
    }

    fn mouse(&mut self, m: &MouseIn) {
        let rel = |a: RelativeAxisType, v: i32| InputEvent::new(EventType::RELATIVE, a.0, v);
        let mut ev = Vec::new();
        if m.dx != 0 { ev.push(rel(RelativeAxisType::REL_X, m.dx as i32)); }
        if m.dy != 0 { ev.push(rel(RelativeAxisType::REL_Y, m.dy as i32)); }
        if m.wheel != 0 { ev.push(rel(RelativeAxisType::REL_WHEEL, m.wheel as i32)); }
        if m.pan != 0 { ev.push(rel(RelativeAxisType::REL_HWHEEL, m.pan as i32)); }
        for (bit, k) in [(1u8, Key::BTN_LEFT), (2, Key::BTN_RIGHT), (4, Key::BTN_MIDDLE)] {
            if (self.buttons ^ m.buttons) & bit != 0 {
                ev.push(key_ev(k, m.buttons & bit != 0));
            }
        }
        self.buttons = m.buttons;
        if !ev.is_empty() {
            let _ = self.kbm.emit(&ev);
        }
    }

    fn media(&mut self, usage: u16) {
        if usage == self.media {
            return;
        }
        let mut ev = Vec::new();
        if let Some(k) = media_key(self.media) { ev.push(key_ev(k, false)); }
        if let Some(k) = media_key(usage) { ev.push(key_ev(k, true)); }
        self.media = usage;
        if !ev.is_empty() {
            let _ = self.kbm.emit(&ev);
        }
    }
}
