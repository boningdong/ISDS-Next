use crate::failure::Failure;
use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupt(_: libc::c_int) {
    #[cfg(isds_qualification)]
    crate::qualification::interrupt();
    STOP.store(true, Ordering::Relaxed);
}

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
