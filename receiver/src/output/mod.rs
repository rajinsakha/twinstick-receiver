//! Where decoded input goes: a virtual gamepad, keyboard and mouse on this computer.

use crate::proto::{MouseIn, Pad};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod windows;

pub trait Output {
    /// CAP_* bits this output supports.
    fn caps(&self) -> u8;
    fn pad(&mut self, pad: &Pad);
    /// Boot keyboard report (modifiers, 0, six usages).
    fn keys(&mut self, report: &[u8; 8]);
    fn mouse(&mut self, m: &MouseIn);
    /// Consumer usage, 0 = release.
    fn media(&mut self, usage: u16);
    /// Release everything.
    fn neutral(&mut self) {
        self.pad(&Pad::NEUTRAL);
        self.keys(&[0; 8]);
        self.mouse(&MouseIn::default());
        self.media(0);
    }
}

/// Prints what it gets; used with --dry-run and on unsupported systems.
pub struct Log {
    last_pad: Pad,
    last_keys: [u8; 8],
}

impl Default for Log {
    fn default() -> Self {
        Self::new()
    }
}

impl Log {
    pub fn new() -> Self {
        Self { last_pad: Pad::NEUTRAL, last_keys: [0; 8] }
    }
}

impl Output for Log {
    fn caps(&self) -> u8 {
        crate::proto::CAP_GAMEPAD | crate::proto::CAP_KEYBOARD | crate::proto::CAP_MOUSE
    }
    fn pad(&mut self, pad: &Pad) {
        if *pad != self.last_pad {
            println!("pad   {pad:?}");
            self.last_pad = *pad;
        }
    }
    fn keys(&mut self, r: &[u8; 8]) {
        if *r != self.last_keys {
            println!("keys  {:?}", crate::keys::held(r));
            self.last_keys = *r;
        }
    }
    fn mouse(&mut self, m: &MouseIn) {
        if m.dx != 0 || m.dy != 0 || m.wheel != 0 || m.pan != 0 || m.buttons != 0 {
            println!("mouse {m:?}");
        }
    }
    fn media(&mut self, usage: u16) {
        if usage != 0 {
            println!("media 0x{usage:03x}");
        }
    }
}

pub fn system() -> anyhow::Result<Box<dyn Output>> {
    #[allow(unused_imports)]
    use anyhow::Context as _;
    #[cfg(target_os = "macos")]
    return Ok(Box::new(mac::Mac::new()?));
    #[cfg(target_os = "windows")]
    return Ok(Box::new(windows::Win::new()));
    #[cfg(target_os = "linux")]
    return Ok(Box::new(linux::Linux::new()?));
    #[allow(unreachable_code)]
    Ok(Box::new(Log::new()))
}
