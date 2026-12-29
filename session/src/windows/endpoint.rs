use crate::{
    Client, Error, Identity, Result, Source, TIMEOUT,
    local::{self, Listener},
};
use isds_device::CaptureOwner;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Instant,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub struct Reservation {
    device: Option<CaptureOwner>,
    _lock: Option<File>,
}
impl Reservation {
    pub fn device(&mut self) -> Option<&mut CaptureOwner> {
        self.device.as_mut()
    }
}
pub struct Directory {
    source: Source,
    root: PathBuf,
    user: String,
}
pub struct Endpoint {
    directory: Directory,
    id: Identity,
    published: bool,
}

fn checked(path: &Path, directory: bool) -> Result<()> {
    let info = path.symlink_metadata()?;
    if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || if directory {
            !info.is_dir()
        } else {
            !info.is_file()
        }
    {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

impl Directory {
    pub fn open(source: Source, create: bool) -> Result<Self> {
        let home = std::env::home_dir()
            .filter(|p| p.is_absolute())
            .ok_or(Error::UnsafePath)?;
        checked(&home, true)?;
        let root = home.join(".isds");
        if create
            && let Err(e) = fs::create_dir(&root)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        checked(&root, true)?;
        Ok(Self {
            source,
            root,
            user: local::sid(std::process::id())?,
        })
    }
    pub fn reserve(&self) -> Result<Reservation> {
        if self.source == Source::Device {
            let device = CaptureOwner::acquire().map_err(|e| {
                if matches!(e, isds_device::Error::Busy) {
                    Error::Busy
                } else {
                    Error::UnsafePath
                }
            })?;
            return Ok(Reservation {
                device: Some(device),
                _lock: None,
            });
        }
        let path = self.root.join("simulator.lock");
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        checked(&path, false)?;
        file.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => Error::Busy,
            _ => Error::Io,
        })?;
        Ok(Reservation {
            device: None,
            _lock: Some(file),
        })
    }
    fn record(&self) -> PathBuf {
        self.root.join(match self.source {
            Source::Device => "device.pipe",
            Source::Simulator => "simulator.pipe",
        })
    }
    fn pipe(&self, instance: u64) -> String {
        format!(
            r"\\.\pipe\isds-v1-{}-{:?}-{instance:016x}",
            self.user, self.source
        )
    }
    fn read(&self) -> Result<u64> {
        let path = self.record();
        checked(&path, false)?;
        let mut bytes = vec![];
        OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?
            .take(9)
            .read_to_end(&mut bytes)?;
        Ok(u64::from_le_bytes(
            bytes.try_into().map_err(|_| Error::Conflict)?,
        ))
    }
    fn join(&self, instance: u64, until: Instant) -> Result<Client> {
        // Another client can connect just before the listener replaces its
        // pending instance. Retry that pipe only, within the original deadline.
        let pipe = self.pipe(instance);
        let stream = loop {
            match local::connect(&pipe) {
                Err(e)
                    if e.raw_os_error()
                        == Some(windows_sys::Win32::Foundation::ERROR_PIPE_BUSY as i32) =>
                {
                    if Instant::now() >= until {
                        return Err(Error::Timeout);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                result => break result?,
            }
        };
        local::verify(&stream)?;
        Client::hello(
            stream,
            Identity {
                source: self.source,
                instance,
            },
            until,
        )
    }
    pub fn connect(&self, until: Instant) -> Result<Client> {
        self.join(self.read()?, until)
    }
    pub fn recover(&self) -> Result<()> {
        let instance = match self.read() {
            Err(Error::Unavailable) => return Ok(()),
            result => result?,
        };
        match local::connect(&self.pipe(instance)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.read()? == instance => {
                fs::remove_file(self.record()).map_err(Into::into)
            }
            _ => Err(Error::Conflict),
        }
    }
    pub fn bind(self) -> Result<(Endpoint, Listener)> {
        self.recover()?;
        let id = Identity {
            source: self.source,
            instance: getrandom::u64().map_err(|_| Error::Io)?,
        };
        let listener = Listener::bind(self.pipe(id.instance))?;
        Ok((
            Endpoint {
                directory: self,
                id,
                published: false,
            },
            listener,
        ))
    }
}
impl Endpoint {
    pub fn identity(&self) -> Identity {
        self.id
    }
    pub fn local_client(&self) -> Result<Client> {
        self.directory
            .join(self.id.instance, Instant::now() + TIMEOUT)
    }
    pub fn publish(&mut self) -> Result<()> {
        let pending = self
            .directory
            .root
            .join(format!("{:016x}.pending", self.id.instance));
        let mut file = File::create_new(&pending)?;
        file.write_all(&self.id.instance.to_le_bytes())?;
        drop(file);
        fs::hard_link(&pending, self.directory.record())?;
        self.published = true;
        fs::remove_file(pending)?;
        Ok(())
    }
    pub fn retire(&mut self) -> Result<()> {
        if self.published {
            if self.directory.read()? != self.id.instance {
                return Err(Error::Conflict);
            }
            fs::remove_file(self.directory.record())?;
            self.published = false;
        }
        Ok(())
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = self.retire();
    }
}
