//! Small platform checks shown in the UI.

/// macOS: true if this app may send keyboard and mouse events (Accessibility permission).
/// Always true elsewhere.
pub fn input_allowed() -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "ApplicationServices", kind = "framework")]
        extern "C" {
            fn AXIsProcessTrusted() -> bool;
        }
        unsafe { AXIsProcessTrusted() }
    }
    #[cfg(not(target_os = "macos"))]
    true
}

/// Where the user grants that permission.
pub const MAC_ACCESSIBILITY_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
pub const VIGEMBUS_URL: &str = "https://github.com/nefarius/ViGEmBus/releases/latest";

pub fn computer_name() -> String {
    // Mac: the name people see in Sharing settings ("Rajin's MacBook Pro"), not the network host name.
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() {
        let n = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !n.is_empty() {
            return n;
        }
    }
    hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .map(|h| h.trim_end_matches(".local").to_string())
        .unwrap_or_else(|| "Computer".into())
}
