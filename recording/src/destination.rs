use crate::{Error, Frame, Writer};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

#[cfg(isds_qualification)]
pub const FIXTURE: bool = cfg!(isds_offline_fixture);

#[cfg(isds_qualification)]
pub trait Publication: Sync {
    fn created(&self, path: &Path, file: &File) -> io::Result<()>;
    fn synced(&self, file: &File) -> io::Result<()>;
    fn authorize(&self, path: &Path) -> io::Result<()>;
    fn linked(&self, committed: bool);
    fn verify_cleanup(&self, path: &Path, committed: bool) -> io::Result<()>;
    fn cleanup_result(&self, result: &io::Result<()>);
}

#[derive(Debug)]
pub enum FileError {
    InvalidPath(&'static str),
    Exists,
    Write(Error),
    /// A failed unlink leaves a staging path. The destination may already be committed.
    Cleanup {
        primary: Option<Box<FileError>>,
        staging: PathBuf,
        committed: Option<PathBuf>,
        error: io::Error,
    },
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Write(Error::Io(error))
    }
}

/// Single-use recording in a trusted directory. Call `abort` to observe cleanup errors.
pub struct Destination {
    writer: Writer<File>,
    paths: Paths,
}

struct Paths {
    #[cfg(isds_qualification)]
    check: Option<&'static dyn Publication>,
    staging: PathBuf,
    destination: PathBuf,
    remove_on_drop: bool,
}

impl Drop for Paths {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = self.unlink(false, |path| fs::remove_file(path));
        }
    }
}

impl Paths {
    fn unlink(
        &self,
        _committed: bool,
        remove: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        #[cfg(isds_qualification)]
        if let Some(check) = self.check {
            // Never retry by name after a failed identity check, even on unwind.
            let result = check
                .verify_cleanup(&self.staging, _committed)
                .and_then(|()| remove(&self.staging));
            check.cleanup_result(&result);
            return result;
        }
        remove(&self.staging)
    }

    fn cleanup<T>(
        mut self,
        result: Result<T, FileError>,
        committed: bool,
        unlink: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<T, FileError> {
        self.remove_on_drop = false;
        match self.unlink(committed, unlink) {
            Ok(()) => result,
            Err(error) => Err(FileError::Cleanup {
                primary: result.err().map(Box::new),
                staging: self.staging.clone(),
                committed: committed.then(|| self.destination.clone()),
                error,
            }),
        }
    }

    fn publish(
        &self,
        file: File,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<(), FileError> {
        sync(&file)?;
        #[cfg(isds_qualification)]
        if let Some(check) = self.check {
            check.synced(&file)?;
        }
        drop(file);
        #[cfg(isds_qualification)]
        if let Some(check) = self.check {
            check.authorize(&self.staging)?;
        }
        let result = fs::hard_link(&self.staging, &self.destination);
        #[cfg(isds_qualification)]
        if let Some(check) = self.check {
            check.linked(result.is_ok());
        }
        result.map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                FileError::Exists
            } else {
                error.into()
            }
        })
    }
}

const STAGING_PREFIX: &str = ".isds-";
const STAGING_SUFFIX: &str = ".partial";

/// Check a literal recording operand without accessing the filesystem.
pub fn validate_filename(path: &Path) -> Result<(), FileError> {
    // Path components and absolute() can erase a final slash or "/.".
    // Check the original spelling before deriving any sibling path.
    let name = path
        .file_name()
        .filter(|name| {
            path.as_os_str()
                .as_encoded_bytes()
                .ends_with(name.as_encoded_bytes())
        })
        .ok_or(FileError::InvalidPath("path must end with a filename"))?;
    if let Some(name) = name.to_str() {
        let lower = name.to_ascii_lowercase();
        if lower
            .strip_prefix(STAGING_PREFIX)
            .and_then(|s| s.strip_suffix(STAGING_SUFFIX))
            .is_some_and(|nonce| nonce.len() == 16 && nonce.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(FileError::InvalidPath(
                "filename is reserved for recording staging",
            ));
        }
    }
    Ok(())
}

fn destination_path(path: &Path) -> Result<PathBuf, FileError> {
    validate_filename(path)?;
    // Anchor relative paths without rewriting the caller's path components.
    Ok(if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    })
}

impl Destination {
    pub fn begin(path: impl AsRef<Path>) -> Result<Self, FileError> {
        Self::create(
            path.as_ref(),
            #[cfg(isds_qualification)]
            None,
        )
    }

    #[cfg(isds_qualification)]
    pub fn checked(path: &Path, check: &'static dyn Publication) -> Result<Self, FileError> {
        Self::create(path, Some(check))
    }

    fn create(
        path: &Path,
        #[cfg(isds_qualification)] check: Option<&'static dyn Publication>,
    ) -> Result<Self, FileError> {
        let destination = destination_path(path)?;
        match destination.symlink_metadata() {
            Ok(_) => return Err(FileError::Exists),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let nonce =
            getrandom::u64().map_err(|_| io::Error::other("cannot allocate staging name"))?;
        let staging =
            destination.with_file_name(format!("{STAGING_PREFIX}{nonce:016x}{STAGING_SUFFIX}"));
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.create_new(true).write(true).open(&staging)?;
        let paths = Paths {
            #[cfg(isds_qualification)]
            check,
            staging,
            destination,
            remove_on_drop: true,
        };
        #[cfg(isds_qualification)]
        if let Some(check) = check
            && let Err(e) = check.created(&paths.staging, &file)
        {
            return paths.cleanup(Err(e.into()), false, |p| fs::remove_file(p));
        }
        match Writer::begin(file) {
            Ok(writer) => Ok(Self { writer, paths }),
            Err(e) => paths.cleanup(Err(FileError::Write(e)), false, |p| fs::remove_file(p)),
        }
    }

    pub fn append(&mut self, frame: &Frame) -> Result<(), Error> {
        #[cfg(isds_offline_fixture)]
        fs::write(format!("append-{}", frame.metadata().id.number), [])?;
        self.writer.append(frame)
    }

    pub fn abort(self) -> Result<(), FileError> {
        drop(self.writer);
        self.paths.cleanup(Ok(()), false, |p| fs::remove_file(p))
    }

    /// The hard link is the commit point. A later cleanup error reports the committed path.
    pub fn finish(self) -> Result<u64, FileError> {
        #[cfg(isds_offline_fixture)]
        if std::env::var("ISDS_CASE").as_deref() == Ok("sync") {
            return self.finalize(
                |_| Err(io::Error::other("injected sync error")),
                |p| fs::remove_file(p),
            );
        }
        self.finalize(File::sync_all, |p| fs::remove_file(p))
    }

    fn finalize(
        self,
        sync: impl FnOnce(&File) -> io::Result<()>,
        unlink: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<u64, FileError> {
        let result = self
            .writer
            .finish()
            .map_err(FileError::Write)
            .and_then(|(file, count)| {
                self.paths.publish(file, sync)?;
                Ok(count)
            });
        let committed = result.is_ok();
        self.paths.cleanup(result, committed, unlink)
    }
}

#[cfg(test)]
mod tests;
