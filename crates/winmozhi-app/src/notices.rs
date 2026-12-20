//! Microsoft Store update notices and voluntary support.
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::ApplicationModel::Package;
use windows::Services::Store::StoreContext;
use windows::core::{PCWSTR, init_mta};
use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_YESNO,
};
use winmozhi_core::app_data_dir;

pub const SUPPORT_URL: &str = "https://winmozhi.com/support.html";
// Product ID already present in the original Winmozhi website.
const STORE_URL: &str = "ms-windows-store://pdp/?ProductId=9PDWMRDZ3PB0";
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

/// A tray click always opens the official listing, even for unpackaged builds.
pub fn open_store() {
    super::system::open_url(STORE_URL);
}

pub const UPDATE_WORKER_ARG: &str = "--store-update-worker";

/// Use native identity detection rather than initializing COM/WinRT for EXE installs.
fn definitely_unpacked() -> bool {
    let mut length = 0;
    (unsafe { GetCurrentPackageFullName(&mut length, None) }) == APPMODEL_ERROR_NO_PACKAGE
}

/// The child uses the same executable. Retain a parent-side fallback if the
/// package identity cannot be carried over or the helper cannot be launched.
#[derive(Default)]
pub struct StartupUpdateCheck {
    child: Arc<Mutex<Option<Child>>>,
    cancelled: Arc<AtomicBool>,
}

impl StartupUpdateCheck {
    pub fn start() -> Self {
        let check = Self::default();
        if definitely_unpacked() {
            return check;
        }
        match std::env::current_exe().and_then(|exe| {
            Command::new(exe).arg(UPDATE_WORKER_ARG).spawn()
        }) {
            Ok(child) => {
                *check.child.lock().unwrap() = Some(child);
                let child_slot = Arc::clone(&check.child);
                let cancelled = Arc::clone(&check.cancelled);
                let _ = std::thread::Builder::new()
                    .name("winmozhi-store-helper-watch".into())
                    .spawn(move || {
                        loop {
                            let fallback = {
                                let mut slot = child_slot.lock().unwrap();
                                let Some(child) = slot.as_mut() else { return; };
                                match child.try_wait() {
                                    Ok(Some(status)) => {
                                        slot.take();
                                        Some(!status.success())
                                    }
                                    Ok(None) => None,
                                    Err(_) => return,
                                }
                            };
                            if let Some(fallback) = fallback {
                                if fallback && !cancelled.load(Ordering::Acquire) {
                                    run_update_worker();
                                }
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(250));
                        }
                    });
            }
            Err(_) => {
                let _ = std::thread::Builder::new()
                    .name("winmozhi-store-updates".into())
                    .spawn(run_update_worker);
            }
        }
        check
    }
}

impl Drop for StartupUpdateCheck {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut slot) = self.child.lock() {
            if let Some(mut child) = slot.take() {
                if matches!(child.try_wait(), Ok(None)) && child.kill().is_ok() {
                    let _ = child.wait();
                }
            }
        }
    }
}

/// A nonzero exit tells the parent to use the previous in-process path if the
/// helper did not inherit package identity, instead of silently missing updates.
pub fn run_helper_entry() {
    if definitely_unpacked() {
        std::process::exit(2);
    }
    run_update_worker();
}

/// Best-effort startup notification for MSIX installations. Unpackaged builds
/// retain the manual Store link. This entry point never initializes the IME or Settings.
pub fn run_update_worker() {
    std::thread::sleep(Duration::from_secs(3));
    let Ok(Some(installed_package)) = available_store_update() else {
        return;
    };

    let marker = app_data_dir().join("last-store-update-notice.txt");
    if std::fs::read_to_string(&marker).ok().as_deref()
        == Some(installed_package.as_str())
    {
        return;
    }

    let text = wide(
        "A Winmozhi update is available from Microsoft Store!\n\nOpen the Store to see what's new and install the update?\n\nWinmozhi is free. Optional donations help maintain the project.",
    );
    let title = wide("Winmozhi • Microsoft Store update");
    let result = unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONINFORMATION | MB_DEFBUTTON2,
        )
    };
    let _ = std::fs::write(marker, installed_package);
    if result == IDYES {
        open_store();
    }
}

/// Returns the installed package identity when the Store reports pending updates.
/// Calling from a worker permits waiting without blocking the UI or keyboard hook.
fn available_store_update() -> windows::core::Result<Option<String>> {
    init_mta()?;
    // Package::Current fails on ordinary unpackaged EXE installations.
    let package = Package::Current()?;
    let installed_package = package.Id()?.FullName()?.to_string_lossy();
    let context = StoreContext::GetDefault()?;
    let updates = context.GetAppAndOptionalStorePackageUpdatesAsync()?.join()?;
    if updates.Size()? > 0 {
        Ok(Some(installed_package))
    } else {
        Ok(None)
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
