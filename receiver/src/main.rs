//! Command-line Twinstick receiver. The tray app (tray/) uses the same core.

use anyhow::Context;
use twinstick_receiver::output;
use twinstick_receiver::proto::{format_code, CAP_GAMEPAD, CAP_KEYBOARD, CAP_MOUSE, DEFAULT_PORT};
use twinstick_receiver::server::{self, Event};
use twinstick_receiver::system;

fn print_qr(text: &str) {
    match qrcode::QrCode::new(text.as_bytes()) {
        Ok(code) => println!("{}", code.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build()),
        Err(e) => eprintln!("Could not draw the QR code: {e}"),
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("twinstick-receiver [--dry-run] [--new-code] [--port N]\n\n  --dry-run   print input instead of sending it to this computer\n  --new-code  make a new pairing code (phones must pair again)\n  --port N    UDP port (default {DEFAULT_PORT})");
        return Ok(());
    }
    let dry = args.iter().any(|a| a == "--dry-run");
    let port = args.iter().position(|a| a == "--port").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok());
    let cfg = server::load_config(args.iter().any(|a| a == "--new-code"), port)?;
    let name = system::computer_name();
    let url = server::pair_url(&cfg, &name);
    let code = cfg.code.clone();

    let _handle = server::start(
        cfg,
        move || if dry { Ok(Box::new(output::Log::new()) as Box<dyn output::Output>) } else { output::system().context("starting the virtual devices") },
        move |e| match e {
            Event::Listening { name, ip, port, caps } => {
                println!("\nTwinstick receiver on {name} ({ip}:{port})");
                println!("In the app: Play > Computer over Wi-Fi, then scan this code or pick \"{name}\" and type the pairing code.\n");
                print_qr(&url);
                println!("Pairing code: {}\n", format_code(&code));
                println!(
                    "Offers: {}{}{}{}",
                    if caps & CAP_GAMEPAD != 0 { "gamepad " } else { "" },
                    if caps & CAP_KEYBOARD != 0 { "keyboard " } else { "" },
                    if caps & CAP_MOUSE != 0 { "mouse" } else { "" },
                    if dry { " (dry run)" } else { "" }
                );
                if !dry && !system::input_allowed() {
                    println!("Mac: allow this terminal in System Settings > Privacy & Security > Accessibility, or keys and mouse do nothing.");
                }
            }
            Event::Connected { phone, from } => println!("Connected: {phone} ({from})"),
            Event::Disconnected => println!("Disconnected"),
            Event::Quiet => println!("Phone went quiet: released all input"),
        },
    )?;
    loop {
        std::thread::park();
    }
}
