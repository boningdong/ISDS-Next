use crate::failure::Failure;
use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn interrupt(_: libc::c_int) {
    #[cfg(isds_qualification)]
    crate::qualification::interrupt();
    STOP.store(true, Ordering::Relaxed);
}

#[cfg(unix)]
pub fn install() -> Result<&'static AtomicBool, Failure> {
    // SAFETY: this single-command process installs the handler once. Its C signature
    // matches SIGINT and its only action is a lock-free store to a static atomic.
    if unsafe { libc::signal(libc::SIGINT, interrupt as *const () as libc::sighandler_t) }
        == libc::SIG_ERR
    {
        return Err(Failure::new(
            "source_failed",
            "cannot install Ctrl-C handler",
        ));
    }
    Ok(&STOP)
}

#[cfg(windows)]
pub fn install() -> Result<&'static AtomicBool, Failure> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(callback: extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    extern "system" fn stop(event: u32) -> i32 {
        if event > 1 {
            return 0;
        }
        STOP.store(true, Ordering::Relaxed);
        1
    }
    // SAFETY: the static callback only changes a process-lifetime atomic flag.
    if unsafe { SetConsoleCtrlHandler(stop, 1) } == 0 {
        return Err(Failure::new(
            "source_failed",
            "cannot install console handler",
        ));
    }
    Ok(&STOP)
}
