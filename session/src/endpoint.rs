use crate::{Client, Error, Identity, Result, Source, TIMEOUT, local};
use isds_device::CaptureOwner;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

pub enum Reservation {
    // Rust drops fields in declaration order. Observe release only after the
    // actual lock owner is gone, including early returns and the final Arc.
    Device(CaptureOwner, #[cfg(isds_qualification)] ReleaseNotice),
    Simulator { _lock: File },
}

#[cfg(isds_qualification)]
pub struct ReleaseNotice;
#[cfg(isds_qualification)]
impl Drop for ReleaseNotice {
    fn drop(&mut self) {
        crate::qualification::owner().event("released");
    }
}

impl Reservation {
    pub fn device(&mut self) -> Option<&mut CaptureOwner> {
        match self {
            Self::Device(owner, ..) => Some(owner),
            Self::Simulator { .. } => None,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct Inode {
    dev: u64,
    ino: u64,
}

impl From<Metadata> for Inode {
    fn from(m: Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(deserialize_with = "crate::json::string_enum")]
    format: RecordFormat,
    #[serde(deserialize_with = "crate::json::string_enum")]
    source: Source,
    instance: u64,
    #[serde(deserialize_with = "crate::json::object")]
    socket: Inode,
}

#[derive(Serialize, Deserialize, PartialEq)]
enum RecordFormat {
    #[serde(rename = "isds-session-v1")]
    V1,
}

pub struct Directory {
    root: PathBuf,
    source: Source,
}

fn validate_home(home: &Path) -> Result<()> {
    if !home.is_absolute() || home.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Error::UnsafePath);
    }
    for path in home.ancestors() {
        let m = path.symlink_metadata()?;
        let trusted_parent = path != home && m.uid() == 0;
        if !m.is_dir()
            || (!trusted_parent && m.uid() != local::uid())
            || (m.mode() & 0o022 != 0 && !(trusted_parent && m.mode() & 0o1000 != 0))
        {
            return Err(Error::UnsafePath);
        }
    }
    Ok(())
}

fn private(path: &Path, socket: bool) -> Result<Inode> {
    let m = path.symlink_metadata()?;
    let expected = if socket {
        m.file_type().is_socket()
    } else {
        m.is_file()
    };
    if !expected || m.uid() != local::uid() || m.mode() & 0o777 != 0o600 {
        return Err(Error::UnsafePath);
    }
    Ok(m.into())
}

impl Directory {
    pub fn open(source: Source, create: bool) -> Result<Self> {
        let home = std::env::home_dir().ok_or(Error::UnsafePath)?;
        validate_home(&home)?;
        let root = home.join(".isds");
        if create
            && let Err(e) = fs::DirBuilder::new().mode(0o700).create(&root)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        let m = root.symlink_metadata()?;
        if !m.is_dir() || m.uid() != local::uid() || m.mode() & 0o777 != 0o700 {
            return Err(Error::UnsafePath);
        }
        let dir = Self { root, source };
        local::address(&dir.socket(0))?;
        Ok(dir)
    }

    fn record(&self) -> PathBuf {
        self.root.join(match self.source {
            Source::Device => "device",
            Source::Simulator => "simulator",
        })
    }

    fn socket(&self, instance: u64) -> PathBuf {
        let prefix = match self.source {
            Source::Device => 'd',
            Source::Simulator => 's',
        };
        self.root.join(format!("{prefix}{instance:016x}"))
    }

    pub fn reserve(&self) -> Result<Reservation> {
        #[cfg(test)]
        crate::tests::event("election");
        if self.source == Source::Device {
            return CaptureOwner::acquire()
                .map(|owner| {
                    Reservation::Device(
                        owner,
                        #[cfg(isds_qualification)]
                        ReleaseNotice,
                    )
                })
                .map_err(|e| match e {
                    isds_device::Error::Busy => Error::Busy,
                    _ => Error::UnsafePath,
                });
        }
        let path = self.root.join("simulator.lock");
        match private(&path, false) {
            Ok(_) | Err(Error::Unavailable) => (),
            Err(error) => return Err(error),
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&path)?;
        let m = lock.metadata()?;
        if m.nlink() != 1 || private(&path, false)? != m.into() {
            return Err(Error::UnsafePath);
        }
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => Error::Busy,
            _ => Error::Io,
        })?;
        Ok(Reservation::Simulator { _lock: lock })
    }

    fn read(&self) -> Result<(Record, Inode)> {
        let path = self.record();
        let inode = private(&path, false)?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if inode != file.metadata()?.into() {
            return Err(Error::Conflict);
        }
        let mut bytes = Vec::new();
        file.take(513).read_to_end(&mut bytes)?;
        if bytes.len() > 512 || !bytes.trim_ascii_start().starts_with(b"{") {
            return Err(Error::Conflict);
        }
        let record: Record = serde_json::from_slice(&bytes).map_err(|_| Error::Conflict)?;
        if record.source != self.source {
            return Err(Error::Conflict);
        }
        Ok((record, inode))
    }

    pub fn connect(&self, until: Instant) -> Result<Client> {
        let (record, _) = self.read()?;
        let path = self.socket(record.instance);
        if private(&path, true)? != record.socket {
            return Err(Error::Conflict);
        }
        let stream = local::connect(&path, until)?;
        local::verify(&stream)?;
        Client::hello(
            stream,
            Identity {
                source: self.source,
                instance: record.instance,
            },
            until,
        )
    }

    // Called exclusively under the corresponding source reservation.
    pub(super) fn recover(&self) -> Result<()> {
        #[cfg(isds_qualification)]
        if !matches!(self.record().symlink_metadata(),Err(e) if e.kind()==ErrorKind::NotFound) {
            crate::qualification::owner().fail("unexpected discovery");
            return Err(Error::Conflict);
        }
        let (record, inode) = match self.read() {
            Err(Error::Unavailable) => return Ok(()),
            other => other?,
        };
        let path = self.socket(record.instance);
        match private(&path, true) {
            Err(Error::Unavailable) => (),
            Ok(actual) if actual == record.socket => {
                match local::connect(&path, Instant::now() + TIMEOUT) {
                    Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
                        remove(&path, actual, true)?
                    }
                    _ => return Err(Error::Conflict),
                }
            }
            _ => return Err(Error::Conflict),
        }
        remove(&self.record(), inode, false)
    }

    pub fn bind(self) -> Result<(Endpoint, UnixListener)> {
        self.recover()?;
        let instance = getrandom::u64().map_err(|_| Error::Io)?;
        let path = self.socket(instance);
        #[cfg(test)]
        crate::tests::event("bind");
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let socket = private(&path, true)?;
        let record = Record {
            format: RecordFormat::V1,
            source: self.source,
            instance,
            socket,
        };
        Ok((
            Endpoint {
                directory: self,
                record,
                published: None,
                retired: false,
            },
            listener,
        ))
    }
}

fn remove(path: &Path, inode: Inode, socket: bool) -> Result<()> {
    match private(path, socket) {
        Err(Error::Unavailable) => Ok(()),
        Ok(current) if current == inode => Ok(fs::remove_file(path)?),
        _ => Err(Error::Conflict),
    }
}

pub struct Endpoint {
    directory: Directory,
    record: Record,
    published: Option<Inode>,
    retired: bool,
}

impl Endpoint {
    pub fn local_client(&self) -> Result<Client> {
        let until = Instant::now() + TIMEOUT;
        let stream = local::connect(&self.directory.socket(self.record.instance), until)?;
        local::verify(&stream)?;
        #[cfg(isds_qualification)]
        crate::qualification::verify(&stream, false)?;
        Client::hello(stream, self.identity(), until)
    }

    pub fn identity(&self) -> Identity {
        Identity {
            source: self.record.source,
            instance: self.record.instance,
        }
    }

    pub fn publish(&mut self) -> Result<()> {
        let temp = self
            .directory
            .socket(self.record.instance)
            .with_extension("pending");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let inode = private(&temp, false)?;
        let result = (|| {
            file.write_all(&serde_json::to_vec(&self.record).map_err(|_| Error::Io)?)?;
            #[cfg(test)]
            crate::tests::event("publish");
            fs::hard_link(&temp, self.directory.record())?;
            self.published = Some(inode);
            Ok(())
        })();
        #[cfg(isds_qualification)]
        if result.is_err() {
            crate::qualification::owner().fail("publish");
        }
        remove(&temp, inode, false).inspect_err(|_| {
            #[cfg(isds_qualification)]
            crate::qualification::owner().fail("pending cleanup");
        })?;
        result
    }

    pub fn retire(&mut self) -> Result<()> {
        if self.retired {
            return Ok(());
        }
        self.retired = true;
        #[cfg(isds_qualification)]
        crate::qualification::owner().event("retire attempt");
        let result = self.remove_endpoint();
        #[cfg(isds_qualification)]
        if result.is_ok() {
            crate::qualification::owner().event("retired");
        } else {
            crate::qualification::owner().fail("retire error");
        }
        result
    }

    fn remove_endpoint(&self) -> Result<()> {
        let socket = self.directory.socket(self.record.instance);
        remove(&socket, self.record.socket, true)?;
        if let Some(inode) = self.published {
            match self.directory.read() {
                Err(Error::Unavailable) => (),
                Ok((record, current)) if current == inode && record == self.record => {
                    remove(&self.directory.record(), inode, false)?;
                }
                _ => return Err(Error::Conflict),
            }
        }
        Ok(())
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = self.retire();
    }
}
