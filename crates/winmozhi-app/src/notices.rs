//! Release notifications run off the keyboard and UI threads.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_OK, MB_YESNO,
};
use winmozhi_core::app_data_dir;

pub const SUPPORT_URL: &str = "https://winmozhi.com/support.html";
const RELEASES_URL: &str = "https://github.com/anandhuvasudev/Winmozhi/releases/latest";
const API_URL: &str = "https://api.github.com/repos/anandhuvasudev/Winmozhi/releases/latest";
const DOWNLOAD_URL: &str = "https://winmozhi.com/#download";
static CHECKING: AtomicBool = AtomicBool::new(false);
static SUPPORT_SHOWING: AtomicBool = AtomicBool::new(false);

pub fn show_support() {
    if SUPPORT_SHOWING.swap(true, Ordering::AcqRel) { return; }
    if std::thread::Builder::new().name("winmozhi-support".into()).spawn(|| {
        let text = wide("Winmozhi is free and open source. Maintaining it takes time and money.\n\nPlease consider a voluntary contribution from ₹10 to help cover hosting, domain renewals and future updates.\n\nOpen the support page?");
        let title = wide("Support Winmozhi");
        let result = unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_YESNO | MB_ICONINFORMATION | MB_DEFBUTTON2) };
        SUPPORT_SHOWING.store(false, Ordering::Release);
        if result == IDYES { super::system::open_url(SUPPORT_URL); }
    }).is_err() { SUPPORT_SHOWING.store(false, Ordering::Release); }
}

/// Manual checks always report the result. Startup checks only report a new version,
/// once per release, and never show network errors.
pub fn check_for_updates(manual: bool) {
    if CHECKING.swap(true, Ordering::AcqRel) {
        return;
    }
    if std::thread::Builder::new().name("winmozhi-updates".into()).spawn(move || {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) { CHECKING.store(false, Ordering::Release); }
        }
        let _reset = Reset;
        if !manual { std::thread::sleep(Duration::from_secs(3)); }
        let current = env!("CARGO_PKG_VERSION");
        match latest_release() {
            Some((latest, notes)) if version(&latest) > version(current) => {
                let marker = app_data_dir().join("last-update-notice.txt");
                if !manual && std::fs::read_to_string(&marker).ok().as_deref() == Some(latest.as_str()) {
                    return;
                }
                let _ = std::fs::write(marker, &latest);
                let message = format!(
                    "Winmozhi {latest} is available!\nYou are using {current}.\n\n{notes}\n\nVisit the download page to get the latest version.\nWinmozhi is free; donations help maintain the project.\n\nOpen the download page?"
                );
                let text = wide(&message);
                let title = wide("Winmozhi • New update");
                let result = unsafe {
                    MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()),
                        MB_YESNO | MB_ICONINFORMATION | MB_DEFBUTTON2)
                };
                if result == IDYES { super::system::open_url(DOWNLOAD_URL); }
            }
            Some(_) if manual => {
                show_info(&format!("You are using Winmozhi {current}. No newer stable release was found.\n\nSee the latest release notes?"), true);
            }
            None if manual => {
                show_info("Unable to check for updates. Check your internet connection or view releases in your browser.\n\nOpen releases?", true);
            }
            _ => {}
        }
    }).is_err() {
        CHECKING.store(false, Ordering::Release);
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn show_info(message: &str, open_releases: bool) {
    let text = wide(message);
    let title = wide("Winmozhi • Updates");
    let flags = if open_releases { MB_YESNO | MB_DEFBUTTON2 } else { MB_OK };
    let result = unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), flags | MB_ICONINFORMATION) };
    if open_releases && result == IDYES { super::system::open_url(RELEASES_URL); }
}

fn latest_release() -> Option<(String, String)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8))).build().into();
    let mut response = agent.get(API_URL)
        .header("User-Agent", concat!("Winmozhi/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call().ok()?;
    let body = response.body_mut().read_to_string().ok()?;
    let json: serde_json::Value = serde_json::from_str(&body).ok()?;
    if json["prerelease"].as_bool() == Some(true) || json["draft"].as_bool() == Some(true) {
        return None;
    }
    let tag = json["tag_name"].as_str()?;
    version(tag)?;
    let body = json["body"].as_str().unwrap_or_default().trim();
    let mut notes: String = body.chars().filter(|c| !c.is_control() || *c == '\n').take(350).collect();
    if body.chars().count() > 350 { notes.push_str("…"); }
    if notes.is_empty() { notes = "See the full release notes on GitHub.".into(); }
    Some((tag.to_owned(), notes))
}

fn version(tag: &str) -> Option<(u64, u64, u64)> {
    let mut parts = tag.trim().trim_start_matches(['v', 'V']).split('.');
    let result = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    if parts.next().is_some() { return None; }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::version;
    #[test]
    fn versions_compare_numerically() {
        assert!(version("v2.10.0") > version("2.9.9"));
        assert_eq!(version("V2.0.0"), version("2.0.0"));
        assert_eq!(version("v2.0.0-beta"), None);
        assert_eq!(version("malformed"), None);
        assert_eq!(version("1.2.3.4"), None);
    }
}
