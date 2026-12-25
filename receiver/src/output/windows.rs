//! Windows: keyboard and mouse through SendInput, gamepad as a virtual Xbox 360 controller
//! through ViGEmBus (https://github.com/nefarius/ViGEmBus). Without ViGEmBus only keyboard and
//! mouse are offered.

use std::mem::size_of;

use vigem_client::{Client, Error, TargetId, XButtons, XGamepad, Xbox360Wired};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

use super::Output;
use crate::keys;
use crate::proto::{button as b, MouseIn, Pad, CAP_GAMEPAD, CAP_KEYBOARD, CAP_MOUSE};

pub struct Win {
    pad: Option<Xbox360Wired<Client>>,
    held: Vec<u8>,
    buttons: u8,
    media: u16,
}

fn send(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

fn kbd(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn plug_in() -> Result<Xbox360Wired<Client>, Error> {
    let mut t = Xbox360Wired::new(Client::connect()?, TargetId::XBOX360_WIRED);
    t.plugin()?;
    t.wait_ready()?;
    Ok(t)
}

impl Win {
    pub fn new() -> Self {
        let pad = match plug_in() {
            Ok(t) => Some(t),
            Err(Error::BusNotFound) => {
                eprintln!("ViGEmBus not found: gamepad mode is off. Install ViGEmBus for a virtual Xbox controller.");
                None
            }
            Err(e) => {
                eprintln!("ViGEmBus is installed but the virtual controller did not start ({e:?}): gamepad mode is off.");
                None
            }
        };
        Self { pad, held: Vec::new(), buttons: 0, media: 0 }
    }

    fn key(&self, usage: u8, down: bool) {
        let Some((_, sc, _)) = keys::lookup(usage) else { return };
        let mut flags = KEYEVENTF_SCANCODE;
        if sc & 0xE000 == 0xE000 {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        send(&[kbd(0, sc & 0xFF, flags)]);
    }
}

impl Output for Win {
    fn caps(&self) -> u8 {
        CAP_KEYBOARD | CAP_MOUSE | if self.pad.is_some() { CAP_GAMEPAD } else { 0 }
    }

    fn pad(&mut self, p: &Pad) {
        let Some(t) = self.pad.as_mut() else { return };
        let mut raw = 0u16;
        let map = [
            (b::A, XButtons::A), (b::B, XButtons::B), (b::X, XButtons::X), (b::Y, XButtons::Y),
            (b::LB, XButtons::LB), (b::RB, XButtons::RB), (b::BACK, XButtons::BACK), (b::START, XButtons::START),
            (b::GUIDE, XButtons::GUIDE), (b::LS, XButtons::LTHUMB), (b::RS, XButtons::RTHUMB),
        ];
        for (from, to) in map {
            if p.buttons & from != 0 {
                raw |= to;
            }
        }
        // Hat: 0 up, clockwise; 8 centred.
        let (up, right, down, left) = match p.hat {
            0 => (1, 0, 0, 0), 1 => (1, 1, 0, 0), 2 => (0, 1, 0, 0), 3 => (0, 1, 1, 0),
            4 => (0, 0, 1, 0), 5 => (0, 0, 1, 1), 6 => (0, 0, 0, 1), 7 => (1, 0, 0, 1), _ => (0, 0, 0, 0),
        };
        if up == 1 { raw |= XButtons::UP; }
        if right == 1 { raw |= XButtons::RIGHT; }
        if down == 1 { raw |= XButtons::DOWN; }
        if left == 1 { raw |= XButtons::LEFT; }
        // XInput Y axes point up; the protocol's point down.
        let g = XGamepad {
            buttons: XButtons { raw },
            left_trigger: p.lt,
            right_trigger: p.rt,
            thumb_lx: p.lx,
            thumb_ly: p.ly.saturating_neg(),
            thumb_rx: p.rx,
            thumb_ry: p.ry.saturating_neg(),
        };
        let _ = t.update(&g);
    }

    fn keys(&mut self, report: &[u8; 8]) {
        let now = keys::held(report);
        let (up, down) = keys::diff(&self.held, &now);
        for u in up {
            self.key(u, false);
        }
        for u in down {
            self.key(u, true);
        }
        self.held = now;
    }

    fn mouse(&mut self, m: &MouseIn) {
        let mut ins = Vec::new();
        if m.dx != 0 || m.dy != 0 {
            ins.push(mouse(m.dx as i32, m.dy as i32, 0, MOUSEEVENTF_MOVE));
        }
        let changes = [
            (1u8, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            (2, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            (4, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        ];
        for (bit, down, up) in changes {
            let (was, is) = (self.buttons & bit != 0, m.buttons & bit != 0);
            if was != is {
                ins.push(mouse(0, 0, 0, if is { down } else { up }));
            }
        }
        if m.wheel != 0 {
            ins.push(mouse(0, 0, m.wheel as i32 * 120, MOUSEEVENTF_WHEEL));
        }
        if m.pan != 0 {
            ins.push(mouse(0, 0, m.pan as i32 * 120, MOUSEEVENTF_HWHEEL));
        }
        self.buttons = m.buttons;
        send(&ins);
    }

    fn media(&mut self, usage: u16) {
        let vk = |u: u16| match u {
            0xCD => VK_MEDIA_PLAY_PAUSE, 0xB5 => VK_MEDIA_NEXT_TRACK, 0xB6 => VK_MEDIA_PREV_TRACK,
            0xB7 => VK_MEDIA_STOP, 0xE2 => VK_VOLUME_MUTE, 0xE9 => VK_VOLUME_UP, 0xEA => VK_VOLUME_DOWN,
            0x223 => VK_BROWSER_HOME, 0x224 => VK_BROWSER_BACK, _ => 0,
        };
        if usage == self.media {
            return;
        }
        if self.media != 0 && vk(self.media) != 0 {
            send(&[kbd(vk(self.media), 0, KEYEVENTF_KEYUP)]);
        }
        if usage != 0 && vk(usage) != 0 {
            send(&[kbd(vk(usage), 0, 0)]);
        }
        self.media = usage;
    }
}
