//! Local byte pipes. Both ends authenticate the peer before exchanging session data.
use crate::{Error, Result};
use std::{
    cell::RefCell,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Pipes::*, Threading::*},
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn sid(pid: u32) -> io::Result<String> {
    // SAFETY: handles are checked and owned until token queries finish. TOKEN_USER
    // needs pointer alignment and owns a SID inside the returned storage.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(handle);
        let mut token = null_mut();
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut bytes = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            storage.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*storage.as_ptr().cast::<TOKEN_USER>();
        let mut text = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1
        }
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(result)
    }
}

fn pipe(name: &str, first: bool) -> io::Result<File> {
    let acl = wide(&format!("D:P(A;;GA;;;{})", sid(std::process::id())?));
    let flags = PIPE_ACCESS_DUPLEX
        | if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    // SAFETY: the descriptor is valid for the duration of CreateNamedPipeW.
    // The kernel copies it and the resulting non-inheritable handle has one owner.
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let raw = CreateNamedPipeW(
            wide(name).as_ptr(),
            flags,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            16,
            131072,
            65536,
            0,
            &attributes,
        );
        let result = if raw == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(File::from_raw_handle(raw))
        };
        LocalFree(descriptor);
        result
    }
}

pub struct Listener {
    name: String,
    pending: RefCell<File>,
}
impl Listener {
    pub fn bind(name: String) -> io::Result<Self> {
        Ok(Self {
            pending: RefCell::new(pipe(&name, true)?),
            name,
        })
    }
    pub fn set_nonblocking(&self, enabled: bool) -> io::Result<()> {
        nonblocking(enabled)
    }
    pub fn accept(&self) -> io::Result<(Stream, ())> {
        let mut file = self.pending.borrow_mut();
        // SAFETY: this is a synchronous PIPE_NOWAIT server instance.
        if unsafe { ConnectNamedPipe(file.as_raw_handle(), null_mut()) } == 0 {
            let e = io::Error::last_os_error();
            match e.raw_os_error().map(|n| n as u32) {
                Some(ERROR_PIPE_CONNECTED) => {}
                Some(ERROR_PIPE_LISTENING) => return Err(io::ErrorKind::WouldBlock.into()),
                Some(ERROR_NO_DATA) => {
                    *file = pipe(&self.name, false)?;
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
                _ => return Err(e),
            }
        }
        let connected = std::mem::replace(&mut *file, pipe(&self.name, false)?);
        Ok((Stream(connected, true), ()))
    }
}
fn nonblocking(enabled: bool) -> io::Result<()> {
    if enabled {
        Ok(())
    } else {
        Err(io::ErrorKind::Unsupported.into())
    }
}
pub struct Stream(File, bool);
impl Stream {
    pub fn pair() -> io::Result<(Self, Self)> {
        let num = getrandom::u64().map_err(|_| io::ErrorKind::Other)?;
        let server = Listener::bind(format!(r"\\.\pipe\isds-stop-{num:016x}"))?;
        let client = connect(&server.name)?;
        Ok((client, server.accept()?.0))
    }
    pub fn set_nonblocking(&self, enabled: bool) -> io::Result<()> {
        nonblocking(enabled)
    }
    pub fn closed(&self) -> bool {
        self.available().is_err()
    }
    fn available(&self) -> io::Result<u32> {
        let mut count = 0;
        // SAFETY: only the byte count output is requested for a borrowed pipe.
        if unsafe {
            PeekNamedPipe(
                self.0.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut count,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(count)
    }
}
impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.available()? == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.0.read(buf)
    }
}
impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.0.write(buf) {
            Ok(0) if !buf.is_empty() => Err(io::ErrorKind::WouldBlock.into()),
            other => other,
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub fn verify(stream: &Stream) -> Result<()> {
    let mut pid = 0;
    // SAFETY: the pipe handle remains live through the process identity check.
    let ok = unsafe {
        if stream.1 {
            GetNamedPipeClientProcessId(stream.0.as_raw_handle(), &mut pid)
        } else {
            GetNamedPipeServerProcessId(stream.0.as_raw_handle(), &mut pid)
        }
    };
    if ok == 0 || sid(pid)? != sid(std::process::id())? {
        return Err(Error::Access);
    }
    Ok(())
}
pub fn connect(name: &str) -> io::Result<Stream> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
        .open(name)?;
    // SAFETY: the local pipe is open for write and the mode pointer lives through the call.
    if unsafe { SetNamedPipeHandleState(file.as_raw_handle(), &PIPE_NOWAIT, null(), null()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Stream(file, false))
}
#[derive(PartialEq)]
pub enum PollFlags {
    IN,
    OUT,
}
pub fn readable(stream: &Stream, end: Option<Instant>) -> Result<bool> {
    while stream.available()? == 0 {
        if end.is_some_and(|t| Instant::now() >= t) {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(true)
}
pub fn ready(stream: &Stream, flags: PollFlags, end: Instant) -> Result<()> {
    if flags == PollFlags::OUT {
        std::thread::yield_now();
    } else if !readable(stream, Some(end))? {
        return Err(Error::Timeout);
    }
    if Instant::now() >= end {
        Err(Error::Timeout)
    } else {
        Ok(())
    }

    #[test]
    fn private_pipe_verifies_both_ends_and_observes_disconnect() {
        let (mut client, mut server) = Stream::pair().unwrap();
        verify(&client).unwrap();
        verify(&server).unwrap();
        assert!(!readable(&server, Some(Instant::now())).unwrap());
        assert_eq!(
            ready(&server, PollFlags::IN, Instant::now()),
            Err(Error::Timeout)
        );
        client.write_all(b"session").unwrap();
        ready(
            &server,
            PollFlags::IN,
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap();
        let mut data = [0; 7];
        server.read_exact(&mut data).unwrap();
        assert_eq!(&data, b"session");
        drop(client);
        assert!(server.closed());
    }
}
