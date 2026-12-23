# Twinstick receiver

Small desktop helper for **Computer over Wi-Fi** in the Twinstick app. The phone sends its
controller state over encrypted UDP (protocol: `../protocol/README.md`); the receiver turns it into
input on this computer.

| System  | Gamepad | Keyboard and mouse | Notes |
| ------- | ------- | ------------------ | ----- |
| Windows | Virtual Xbox 360 pad, needs [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) | Yes (SendInput) | Without ViGEmBus the phone switches to keys and mouse |
| macOS   | No (Apple entitlement needed) | Yes (Quartz events) | Allow the terminal or app in Privacy & Security > Accessibility. Media keys not yet |
| Linux   | Virtual gamepad (uinput) | Yes (uinput) | Needs write access to `/dev/uinput` |

When the receiver has no gamepad (Mac), the phone automatically uses keyboard and mouse mode with
the key map from **Sends as** in the app. That is also the way to play in Mac Android emulators such
as Avo: map the keys once in the emulator.

## Apps

- **Tray app** (`tray/`, Tauri v2): what users install. Menu bar on Mac, system tray on Windows and
  Linux. Shows the QR code and pairing code, connection state, Mac Accessibility and Windows ViGEmBus
  hints, "Start when I log in", and "New pairing code". Closing the window keeps it running.
- **Command line** (`src/main.rs`): same core, for testing and servers.

```bash
cd receiver
cargo run --release                       # command line: prints a QR code and the pairing code
cargo run --release -- --help             # --dry-run, --new-code, --port N
cd tray && npx @tauri-apps/cli@2 dev      # tray app, development
cd tray && npx @tauri-apps/cli@2 build    # installer for this computer (target/release/bundle/)
```

## Releases

`.github/workflows/receiver.yml` builds Mac (universal .dmg), Windows (.exe, .msi) and Linux
(.AppImage, .deb) on a `receiver-v*` tag and attaches them to a draft GitHub Release. Signing
secrets are listed at the top of the workflow; without them the installers are unsigned (Mac
Gatekeeper and Windows SmartScreen will warn).

The pairing code is saved in the user config folder (`Twinstick/receiver.json`, readable only by this
user) and stays the same until `--new-code`. Firewalls must allow UDP port 47321 on the local network.

## Phone

Play > Computer over Wi-Fi, then scan the QR code, or pick the computer from the list and type the
pairing code. The phone's camera app can also scan the QR code (it opens `twinstick://pair?...`).

## Safety

- Every packet is encrypted and authenticated with a key derived from the pairing code; anything else is dropped.
- Replayed or old packets are dropped (per-session counter).
- 300 ms without packets releases every button, key and stick.

## Tests

`cargo test` (crypto, key codes). `cargo run --example vector` prints the protocol test vector;
`cargo run --example vector -- send 127.0.0.1:47321 <code>` sends a test sequence to a running receiver.

## Next

- Auto-updates (Tauri updater) once releases are hosted.
- Signed installers (Developer ID on Mac, code signing on Windows).
- Mac media keys; Mac virtual gamepad if Apple grants the entitlement.
