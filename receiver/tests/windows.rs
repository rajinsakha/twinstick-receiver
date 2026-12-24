//! End-to-end check on a real Windows machine: a pretend phone sends encrypted packets to the receiver,
//! and the result is read back the way games read it (XInput for the pad, Win32 for keys and mouse).
//!
//! It moves the mouse and presses keys, so it only runs when asked:
//!   cargo test --test windows -- --ignored --nocapture
//! Needs ViGEmBus. CI: .github/workflows/windows-test.yml
#![cfg(target_os = "windows")]

use std::net::UdpSocket;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use twinstick_receiver::output;
use twinstick_receiver::proto::{button as b, *};
use twinstick_receiver::server::{self, Config, Event};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::Input::XboxController::{XINPUT_GAMEPAD, XINPUT_STATE};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

const PORT: u16 = 47399;
const REPEAT: Duration = Duration::from_millis(20); // the phone repeats its state this often
const PATIENCE: Duration = Duration::from_millis(1000);

type GetState = unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32;

/// XInputGetStateEx (ordinal 100): like XInputGetState, but also reports the Guide button.
fn xinput() -> GetState {
    unsafe {
        let dll = LoadLibraryA(c"xinput1_4.dll".as_ptr().cast());
        assert!(!dll.is_null(), "xinput1_4.dll not found");
        std::mem::transmute(GetProcAddress(dll, 100 as *const u8).expect("XInputGetStateEx"))
    }
}

fn read(get: GetState, slot: u32) -> Option<XINPUT_GAMEPAD> {
    let mut s: XINPUT_STATE = unsafe { std::mem::zeroed() };
    (unsafe { get(slot, &mut s) } == 0).then_some(s.Gamepad)
}

fn key_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

fn wait(mut ok: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

struct Phone {
    crypto: Crypto,
    sock: UdpSocket,
    session: u32,
    counter: u64,
}

impl Phone {
    fn new(code: &str, session: u32) -> Self {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.connect(("127.0.0.1", PORT)).unwrap();
        sock.set_read_timeout(Some(PATIENCE)).unwrap();
        Self { crypto: Crypto::new(&derive_key(code)), sock, session, counter: 0 }
    }

    fn send(&mut self, kind: u8, payload: &[u8]) {
        self.counter += 1;
        self.sock.send(&self.crypto.seal(kind, self.session, self.counter, payload)).unwrap();
    }

    /// The receiver's capabilities, or None if it does not answer.
    fn hello(&mut self) -> Option<u8> {
        self.send(T_HELLO, b"test phone");
        let mut buf = [0u8; 256];
        let n = self.sock.recv(&mut buf).ok()?;
        self.crypto.open(&buf[..n]).filter(|p| p.kind == T_WELCOME).map(|p| p.payload[0])
    }

    /// Repeats a state like the app does until `ok`, or gives up.
    fn hold(&mut self, kind: u8, payload: &[u8], mut ok: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            self.send(kind, payload);
            let sent = Instant::now();
            while sent.elapsed() < REPEAT {
                if ok() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        false
    }
}

fn pad(p: Pad) -> Vec<u8> {
    let mut v = p.buttons.to_le_bytes().to_vec();
    v.push(p.hat);
    for axis in [p.lx, p.ly, p.rx, p.ry] {
        v.extend(axis.to_le_bytes());
    }
    v.extend([p.lt, p.rt]);
    v
}

fn neutral(g: &XINPUT_GAMEPAD) -> bool {
    (g.wButtons, g.bLeftTrigger, g.bRightTrigger, g.sThumbLX, g.sThumbLY, g.sThumbRX, g.sThumbRY) == (0, 0, 0, 0, 0, 0, 0)
}

#[test]
#[ignore = "moves the mouse and presses keys on this computer"]
fn phone_input_reaches_windows() {
    let code = new_code();
    let (tx, events) = mpsc::channel();
    let mut server = server::start(Config { code: code.clone(), port: PORT }, output::system, move |e| {
        let _ = tx.send(e);
    })
    .unwrap();

    let mut failed: Vec<String> = Vec::new();
    let mut check = |name: &str, ok: bool| {
        println!("{} {name}", if ok { "ok    " } else { "FAILED" });
        if !ok {
            failed.push(name.into());
        }
    };

    check("a phone with the wrong code gets no answer", Phone::new(&new_code(), 1).hello().is_none());
    let mut phone = Phone::new(&code, 2);
    let caps = phone.hello();
    check("a phone with the right code is welcomed", caps.is_some());
    check("gamepad, keyboard and mouse are offered", caps == Some(CAP_GAMEPAD | CAP_KEYBOARD | CAP_MOUSE));

    // --- gamepad ---
    let get = xinput();
    let mut slot = None;
    wait(|| {
        slot = (0..4).find(|i| read(get, *i).is_some());
        slot.is_some()
    });
    check("Windows sees an Xbox controller", slot.is_some());
    if let Some(slot) = slot {
        let state = || read(get, slot).unwrap_or(unsafe { std::mem::zeroed() });
        let none = pad(Pad::NEUTRAL);

        let buttons = [
            ("A", b::A, 0x1000), ("B", b::B, 0x2000), ("X", b::X, 0x4000), ("Y", b::Y, 0x8000),
            ("LB", b::LB, 0x0100), ("RB", b::RB, 0x0200), ("Back", b::BACK, 0x0020), ("Start", b::START, 0x0010),
            ("Guide", b::GUIDE, 0x0400), ("left stick click", b::LS, 0x0040), ("right stick click", b::RS, 0x0080),
        ];
        for (name, ours, theirs) in buttons {
            let down = phone.hold(T_PAD, &pad(Pad { buttons: ours, ..Pad::NEUTRAL }), || state().wButtons == theirs);
            let up = phone.hold(T_PAD, &none, || neutral(&state()));
            check(&format!("button {name}"), down && up);
        }
        // Up 1, down 2, left 4, right 8; the hat goes clockwise from up.
        for (hat, theirs) in [1u16, 9, 8, 10, 2, 6, 4, 5].into_iter().enumerate() {
            let ok = phone.hold(T_PAD, &pad(Pad { hat: hat as u8, ..Pad::NEUTRAL }), || state().wButtons == theirs);
            check(&format!("D-pad direction {hat}"), ok);
        }
        let ok = phone.hold(T_PAD, &pad(Pad { lt: 255, rt: 100, ..Pad::NEUTRAL }), || {
            let g = state();
            (g.bLeftTrigger, g.bRightTrigger) == (255, 100)
        });
        check("triggers", ok);
        // Our Y axis points down, XInput's points up.
        let sticks = Pad { lx: 32767, ly: 32767, rx: -32767, ry: -12000, ..Pad::NEUTRAL };
        let ok = phone.hold(T_PAD, &pad(sticks), || {
            let g = state();
            (g.sThumbLX, g.sThumbLY, g.sThumbRX, g.sThumbRY) == (32767, -32767, -32767, 12000)
        });
        check("both sticks, with up and down the right way round", ok);
        let ok = phone.hold(T_PAD, &pad(Pad { ly: i16::MIN, ..Pad::NEUTRAL }), || state().sThumbLY == 32767);
        check("stick at its far end does not wrap around", ok);

        let held = pad(Pad { buttons: b::A, rt: 255, ..Pad::NEUTRAL });
        phone.hold(T_PAD, &held, || state().bRightTrigger == 255);
        let quiet = Instant::now();
        check("everything is released when the phone goes quiet", wait(|| neutral(&state())));
        println!("       after {} ms", quiet.elapsed().as_millis());

        phone.hold(T_PAD, &held, || state().bRightTrigger == 255);
        let mut second = Phone::new(&code, 3);
        second.hello();
        check("a second phone taking over releases the first one's buttons", wait(|| neutral(&state())));
        phone.hold(T_PAD, &held, || state().bRightTrigger == 255);
        phone.send(T_BYE, &[]);
        let bye = Instant::now();
        check("everything is released on disconnect", wait(|| neutral(&state())) && bye.elapsed() < Duration::from_millis(200));

        let mut delays = Vec::new();
        for i in 0..200 {
            let down = i % 2 == 0;
            phone.send(T_PAD, &pad(Pad { buttons: if down { b::A } else { 0 }, ..Pad::NEUTRAL }));
            let sent = Instant::now();
            while (state().wButtons != 0) != down && sent.elapsed() < PATIENCE {
                std::hint::spin_loop();
            }
            delays.push(sent.elapsed());
            std::thread::sleep(Duration::from_millis(5));
        }
        delays.sort();
        println!("       packet to controller: middle {:?}, slowest {:?}", delays[100], delays[199]);
        check("no press is lost or late (200 presses and releases, each under 50 ms)", delays[199] < Duration::from_millis(50));
    }

    // --- keyboard and mouse ---
    let keys = [
        ("W", 0u8, 0x1Au8, 0x57), ("Space", 0, 0x2C, 0x20), ("arrow up", 0, 0x52, 0x26), ("arrow left", 0, 0x50, 0x25),
        ("left Shift", 0x02, 0, 0xA0), ("right Ctrl", 0x10, 0, 0xA3),
    ];
    for (name, mods, usage, vk) in keys {
        let down = phone.hold(T_KEYS, &[mods, 0, usage, 0, 0, 0, 0, 0], || key_down(vk));
        let up = phone.hold(T_KEYS, &[0; 8], || !key_down(vk));
        check(&format!("key {name}"), down && up);
    }
    let down = phone.hold(T_MEDIA, &0xE9u16.to_le_bytes(), || key_down(0xAF));
    let up = phone.hold(T_MEDIA, &[0, 0], || !key_down(0xAF));
    check("media key volume up", down && up);

    unsafe { SetCursorPos(300, 300) };
    let from = cursor();
    let mut mv = vec![0u8];
    mv.extend(60i16.to_le_bytes());
    mv.extend((-40i16).to_le_bytes());
    mv.extend([0, 0]);
    phone.send(T_MOUSE, &mv); // movement is relative, so it is sent once
    check("mouse moves right and up", wait(|| cursor().0 > from.0 && cursor().1 < from.1));
    println!("       from {from:?} to {:?}", cursor());
    let down = phone.hold(T_MOUSE, &[4, 0, 0, 0, 0, 0, 0], || key_down(0x04));
    let up = phone.hold(T_MOUSE, &[0; 7], || !key_down(0x04));
    check("mouse middle button", down && up);

    phone.send(T_BYE, &[]);
    server.stop();
    let connected = events.try_iter().any(|e| matches!(e, Event::Connected { phone, .. } if phone == "test phone"));
    check("the phone's name is reported", connected);
    assert!(failed.is_empty(), "failed: {failed:#?}");
}
