use super::*;
use std::{
    fs::{Metadata, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub(super) fn identity(m: Metadata) -> io::Result<(u64, u64)> {
    private_file(m, 1)
}

fn private_file(m: Metadata, links: u64) -> io::Result<(u64, u64)> {
    // SAFETY: geteuid has no preconditions.
    if !m.is_file()
        || m.nlink() != links
        || m.mode() & 0o7777 != 0o600
        || m.uid() != unsafe { libc::geteuid() }
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok((m.dev(), m.ino()))
}
fn checked(ok: bool) -> io::Result<()> {
    ok.then_some(())
        .ok_or_else(|| io::Error::other("publication denied"))
}
impl isds_recording::Publication for Run {
    fn created(&self, path: &Path, file: &File) -> io::Result<()> {
        let id = identity(file.metadata()?)?;
        self.log(json!({"created":id,"name":path.file_name(),"destination":"fresh.isds"}));
        checked(self.with(|s| {
            s.staging = Some(id);
            s.control.ask("created", json!(id), false)
        }))
    }
    fn synced(&self, file: &File) -> io::Result<()> {
        self.event("synced");
        let id = identity(file.metadata()?)?;
        checked(self.with(|s| s.staging == Some(id) && s.control.check_at("sync")))
    }
    fn authorize(&self, path: &Path) -> io::Result<()> {
        self.event("closed");
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let before = file.metadata()?;
        let size = before.len();
        let id = identity(before)?;
        checked(self.with(|s| s.staging == Some(id) || failure("staged", "identity changed")))?;
        checked(identity(path.symlink_metadata()?)? == id && size <= 128 * 1024)?;
        let mut bytes = vec![0; size as usize];
        std::io::Read::read_exact(&mut file, &mut bytes)?;
        checked(self.with(|s| {
            s.ledger.appended == 2
                && s.control
                    .ask("staged", json!({"id":id,"bytes":bytes}), false)
        }))?;
        for m in [file.metadata()?, path.symlink_metadata()?] {
            checked(m.len() == size && identity(m)? == id)?;
        }
        drop(file);
        checked(self.with(|s| {
            s.control.ask("link", json!(id), true)
                && s.control
                    .commit("link", FINISHED | CLOSED, LINKING | CLOSED, false)
        }))?;
        #[cfg(isds_offline_fixture)]
        fixture::pause("authorized");
        Ok(())
    }
    fn linked(&self, committed: bool) {
        self.log(json!({"committed":committed}));
        #[cfg(isds_offline_fixture)]
        fixture::pause("linked");
        if !committed {
            failure("link", "link failed");
        } else {
            self.with(|s| s.control.check_at("linked"));
        }
    }
    fn verify_cleanup(&self, path: &Path, committed: bool) -> io::Result<()> {
        // Cleanup must work even after cancellation or loss of the supervisor.
        let expected = self.state.lock().ok().and_then(|s| s.staging);
        let actual = private_file(path.symlink_metadata()?, if committed { 2 } else { 1 })?;
        if Some(actual) != expected {
            return Err(io::Error::other(
                "staging identity changed; cleanup unresolved",
            ));
        }
        Ok(())
    }
    fn cleanup_result(&self, result: &io::Result<()>) {
        if result.is_err() {
            self.fail("staging cleanup unresolved");
        } else {
            self.event("cleaned");
        }
    }
}
