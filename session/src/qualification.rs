//! Private, one invocation per process. The CLI owns the decision state.
use crate::{Error, Identity, Result};
use isds_acquisition::Frame;
use isds_device::{Error as DeviceError, RawCapture};
use std::os::unix::net::UnixStream;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering::SeqCst},
};

pub const FIXTURE: bool = cfg!(isds_offline_fixture);
pub trait Admission: Sync {
    fn reserved(&self, lock: (u64, u64)) -> bool;
    fn event(&self, name: &'static str);
    fn fail(&self, reason: &'static str);
    fn closing(&self);
    fn charge(
        &self,
        id: Identity,
        number: u64,
        ready: &mut dyn FnMut(&mut dyn FnMut() -> bool) -> bool,
    ) -> bool;
    fn dispatch(&self) -> bool;
    fn returned(&self, raw: &std::result::Result<RawCapture, DeviceError>) -> bool;
    fn verified(&self, frame: &Frame) -> bool;
}
static OWNER: OnceLock<&'static dyn Admission> = OnceLock::new();
static ARMED: AtomicBool = AtomicBool::new(false);
pub fn install(owner: &'static dyn Admission) -> bool {
    OWNER.set(owner).is_ok()
}
pub(crate) fn owner() -> &'static dyn Admission {
    *OWNER
        .get()
        .expect("private session requires a decision owner")
}
pub(crate) fn arm() {
    ARMED.store(true, SeqCst);
}

pub(crate) fn verify(stream: &UnixStream, accept: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let mut pid: libc::pid_t = 0;
        let mut size = size_of_val(&pid) as libc::socklen_t;
        // SAFETY: live connected socket, writable pid and its exact buffer size.
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&raw mut pid).cast(),
                &mut size,
            )
        };
        #[cfg(isds_offline_fixture)]
        if fault("credentials") {
            size = 0;
        }
        if rc == 0
            && size as usize == size_of_val(&pid)
            && pid > 0
            && pid as u32 == std::process::id()
            && (!accept || ARMED.swap(false, SeqCst))
        {
            return Ok(());
        }
    }
    Err(Error::Access)
}

pub(crate) struct OnPanic(pub &'static str);
impl Drop for OnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            owner().fail(self.0)
        }
    }
}
#[cfg(isds_offline_fixture)]
pub(crate) fn fault(name: &str) -> bool {
    std::env::var("ISDS_CASE").as_deref() == Ok(name)
}
