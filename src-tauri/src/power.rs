use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;

enum PowerCommand {
    Acquire(String),
    Release,
}

static POWER_TX: OnceLock<Sender<PowerCommand>> = OnceLock::new();

pub fn init() -> Result<(), String> {
    if POWER_TX.get().is_some() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel::<PowerCommand>();
    std::thread::Builder::new()
        .name("power-keepawake".into())
        .spawn(move || {
            let mut held: Option<PlatformGuard> = None;
            while let Ok(command) = rx.recv() {
                match command {
                    PowerCommand::Acquire(reason) => {
                        if held.is_none() {
                            match PlatformGuard::acquire(&reason) {
                                Ok(guard) => {
                                    tracing::info!(reason = %reason, "blocked system idle sleep");
                                    held = Some(guard);
                                }
                                Err(e) => {
                                    tracing::warn!("failed to acquire keep-awake assertion: {e}")
                                }
                            }
                        }
                    }
                    PowerCommand::Release => {
                        if held.take().is_some() {
                            tracing::info!("released keep-awake assertion");
                        }
                    }
                }
            }
        })
        .map_err(|e| format!("failed to start keep-awake thread: {e}"))?;
    let _ = POWER_TX.set(tx);
    Ok(())
}

pub fn acquire(reason: &str) {
    if let Some(tx) = POWER_TX.get() {
        let _ = tx.send(PowerCommand::Acquire(reason.to_owned()));
    }
}

pub fn release() {
    if let Some(tx) = POWER_TX.get() {
        let _ = tx.send(PowerCommand::Release);
    }
}

#[cfg(target_os = "macos")]
struct PlatformGuard {
    assertion_id: u32,
}

#[cfg(target_os = "macos")]
#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: core_foundation::string::CFStringRef,
        assertion_level: u32,
        assertion_name: core_foundation::string::CFStringRef,
        assertion_id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(assertion_id: u32) -> i32;
}

#[cfg(target_os = "macos")]
impl PlatformGuard {
    fn acquire(reason: &str) -> Result<Self, String> {
        use core_foundation::base::TCFType;
        use core_foundation::string::CFString;
        let assertion_type = CFString::new("PreventUserIdleSystemSleep");
        let assertion_name = CFString::new(reason);
        let mut assertion_id = 0u32;
        let status = unsafe {
            IOPMAssertionCreateWithName(
                assertion_type.as_concrete_TypeRef(),
                255,
                assertion_name.as_concrete_TypeRef(),
                &mut assertion_id,
            )
        };
        if status != 0 {
            return Err(format!("IOPMAssertionCreateWithName returned {status}"));
        }
        Ok(Self { assertion_id })
    }
}

#[cfg(target_os = "macos")]
impl Drop for PlatformGuard {
    fn drop(&mut self) {
        unsafe {
            IOPMAssertionRelease(self.assertion_id);
        }
    }
}

#[cfg(target_os = "windows")]
struct PlatformGuard;

#[cfg(target_os = "windows")]
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

#[cfg(target_os = "windows")]
impl PlatformGuard {
    fn acquire(_reason: &str) -> Result<Self, String> {
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
        let previous = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        if previous == 0 {
            return Err("SetThreadExecutionState returned 0".into());
        }
        Ok(Self)
    }
}

#[cfg(target_os = "windows")]
impl Drop for PlatformGuard {
    fn drop(&mut self) {
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

#[cfg(target_os = "linux")]
struct PlatformGuard {
    child: std::process::Child,
}

#[cfg(target_os = "linux")]
impl PlatformGuard {
    fn acquire(reason: &str) -> Result<Self, String> {
        let child = std::process::Command::new("systemd-inhibit")
            .arg("--what=idle")
            .arg("--mode=block")
            .arg("--who=AudioScript")
            .arg(format!("--why={reason}"))
            .arg("sleep")
            .arg("infinity")
            .spawn()
            .map_err(|e| format!("failed to start systemd-inhibit: {e}"))?;
        Ok(Self { child })
    }
}

#[cfg(target_os = "linux")]
impl Drop for PlatformGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
struct PlatformGuard;

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
impl PlatformGuard {
    fn acquire(_reason: &str) -> Result<Self, String> {
        Ok(Self)
    }
}
