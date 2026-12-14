#[cfg(target_os = "macos")]
use std::sync::LazyLock;
#[cfg(target_os = "windows")]
use winapi::um::winbase::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};

#[cfg(target_os = "macos")]
use parking_lot::Mutex;
#[cfg(target_os = "macos")]
use std::process::Child;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::Command;

#[cfg(target_os = "macos")]
static CAFFEINATE_CHILD: LazyLock<Mutex<Option<Child>>> = LazyLock::new(|| Mutex::new(None));

pub fn prevent_sleep() {
    #[cfg(target_os = "windows")]
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }

    #[cfg(target_os = "macos")]
    {
        let mut guard = CAFFEINATE_CHILD.lock();
        if guard.is_none()
            && let Ok(child) = Command::new("caffeinate")
                .arg("-d") // prevent display sleep
                // Exit together with the app, even if it is killed or crashes
                // before `allow_sleep` runs.
                .arg("-w")
                .arg(std::process::id().to_string())
                .spawn()
        {
            *guard = Some(child);
        }
    }

    #[cfg(target_os = "linux")]
    {
        // Use systemd-inhibit or xdg-screensaver
        let _ = Command::new("xdg-screensaver").arg("reset").spawn();
    }
}

pub fn allow_sleep() {
    #[cfg(target_os = "windows")]
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS);
    }

    #[cfg(target_os = "macos")]
    {
        let mut guard = CAFFEINATE_CHILD.lock();
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
