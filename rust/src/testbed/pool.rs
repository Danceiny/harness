//! Exclusive, one-request-at-a-time leases for trusted local JSON-lines providers.
//! The scheduler owns admission. The pool never queues or retries a sent request.
use std::{
    collections::VecDeque,
    fs,
    io::{self, ErrorKind, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt},
        io::{AsRawFd, FromRawFd},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const LIMIT: usize = 16;
const MAX_LINE: usize = 256 * 1024;
const IDLE: Duration = Duration::from_secs(30);

#[derive(PartialEq)]
struct Key {
    path: PathBuf,
    scope: String,
    device: u64,
    inode: u64,
}

struct Pool {
    active: usize,
    idle: VecDeque<(Key, UnixStream, Instant)>,
}

impl Pool {
    const fn new() -> Self {
        Self {
            active: 0,
            idle: VecDeque::new(),
        }
    }

    fn checkout(&mut self, key: &Key) -> io::Result<Option<UnixStream>> {
        if self.active >= LIMIT {
            return Err(ErrorKind::WouldBlock.into());
        }
        self.idle.retain(|(_, _, since)| since.elapsed() < IDLE);
        let stream = self
            .idle
            .iter()
            .rposition(|(k, _, _)| k == key)
            .and_then(|i| self.idle.remove(i))
            .map(|(_, stream, _)| stream);
        if self.active + self.idle.len() == LIMIT {
            self.idle.pop_front();
        }
        self.active += 1;
        Ok(stream)
    }
}

static POOL: Mutex<Pool> = Mutex::new(Pool::new());

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ErrorKind::TimedOut.into());
    }
    Ok(left)
}

// No data may be pending on an idle connection. This also catches a closed peer.
fn quiet(stream: &UnixStream) -> bool {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll sees exactly one live descriptor and one writable pollfd.
    unsafe { libc::poll(&mut fd, 1, 0) == 0 }
}

// UnixStream::connect can block indefinitely on a full listener backlog.
// Use nonblocking connect, then one absolute deadline for the entire exchange.
fn connect(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
    // SAFETY: sockaddr_un is a plain C struct of integer fields.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(ErrorKind::InvalidInput.into());
    }
    addr.sun_family = libc::AF_UNIX as _;
    let len = std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1;
    #[cfg(target_vendor = "apple")]
    {
        addr.sun_len = len as _;
    }
    for (dst, byte) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = *byte as _;
    }
    // SAFETY: socket has no pointer arguments and creates a fresh descriptor.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: stream takes sole ownership of this new Unix stream descriptor.
    let stream = unsafe { UnixStream::from_raw_fd(raw) };
    // SAFETY: raw stays open for the lifetime of stream.
    if unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    stream.set_nonblocking(true)?;
    // SAFETY: addr is initialized, including a trailing NUL, and len fits its storage.
    if unsafe { libc::connect(raw, std::ptr::from_ref(&addr).cast(), len as _) } < 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINPROGRESS) {
            return Err(error);
        }
        let mut fd = libc::pollfd {
            fd: raw,
            events: libc::POLLOUT,
            revents: 0,
        };
        let ms = remaining(deadline)?.as_millis().clamp(1, i32::MAX as u128);
        // SAFETY: fd contains the live socket and is writable for one result.
        match unsafe { libc::poll(&mut fd, 1, ms as _) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => return Err(ErrorKind::TimedOut.into()),
            _ => {
                if let Some(error) = stream.take_error()? {
                    return Err(error);
                }
            }
        }
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}

fn json_object(line: &str) -> bool {
    matches!(
        serde_json::from_str::<serde_json::Value>(line),
        Ok(serde_json::Value::Object(_))
    )
}

fn round_trip(stream: &mut UnixStream, request: &str, deadline: Instant) -> io::Result<String> {
    let line = format!("{request}\n");
    let mut bytes = line.as_bytes();
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        let n = stream.write(bytes)?;
        if n == 0 {
            return Err(ErrorKind::WriteZero.into());
        }
        bytes = &bytes[n..];
    }
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    loop {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let chunk = &buf[..n];
        let body = chunk.strip_suffix(b"\n").unwrap_or(chunk);
        if data.len() + body.len() > MAX_LINE || body.contains(&b'\n') {
            return Err(ErrorKind::InvalidData.into());
        }
        data.extend_from_slice(body);
        if body.len() < n {
            remaining(deadline)?;
            let text = String::from_utf8(data).map_err(|_| ErrorKind::InvalidData)?;
            if !json_object(&text) {
                return Err(ErrorKind::InvalidData.into());
            }
            return Ok(text);
        }
    }
}

/// A socket replacement invalidates previous connections even at the same path.
/// The caller verifies provider ownership and includes authorization in scope.
pub fn exchange(path: &Path, scope: &str, request: &str, timeout: Duration) -> io::Result<String> {
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or(ErrorKind::InvalidInput)?;
    if !path.is_absolute()
        || scope.is_empty()
        || scope.len() > MAX_LINE
        || request.len() > MAX_LINE
        || request.contains(['\n', '\r'])
        || !json_object(request)
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_socket() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let key = Key {
        path: path.to_owned(),
        scope: scope.to_owned(),
        device: meta.dev(),
        inode: meta.ino(),
    };
    remaining(deadline)?;
    let candidate = POOL.lock().map_err(|_| ErrorKind::Other)?.checkout(&key)?;
    let result: io::Result<_> = (|| {
        let mut stream = match candidate.filter(quiet) {
            Some(stream) => stream,
            None => connect(path, deadline)?,
        };
        let reply = round_trip(&mut stream, request, deadline)?;
        Ok((stream, reply))
    })();
    let mut pool = POOL.lock().map_err(|_| ErrorKind::Other)?;
    pool.active -= 1;
    let (stream, reply) = result?;
    pool.idle.push_back((key, stream, Instant::now()));
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixListener,
        thread,
    };

    #[test]
    fn reuse_is_exclusive_to_the_scoped_endpoint() {
        // The shard's own TMPDIR can be longer than Darwin's sockaddr_un.
        let home = crate::testutil::Home::new("/tmp/tb-pool-");
        let path = home.dir.path().join("provider");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let timeout = Duration::from_secs(10);
        let serve = thread::spawn(move || {
            // Hold the first connection open so switching scope must select a new one.
            let mut held = Vec::new();
            for requests in [2, 1] {
                let end = Instant::now() + timeout;
                let mut peer = loop {
                    match listener.accept() {
                        Ok((peer, _)) => break BufReader::new(peer),
                        Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < end => {
                            thread::sleep(Duration::from_millis(1))
                        }
                        Err(e) => panic!("expected provider connection: {e}"),
                    }
                };
                peer.get_ref().set_nonblocking(false).unwrap();
                peer.get_ref().set_read_timeout(Some(timeout)).unwrap();
                for _ in 0..requests {
                    let mut line = String::new();
                    peer.read_line(&mut line).unwrap();
                    assert_eq!(line, "{}\n");
                    writeln!(peer.get_mut(), "{{\"count\":{requests}}}").unwrap();
                }
                held.push(peer);
            }
        });
        for (scope, expected) in [("a", 2), ("a", 2), ("b", 1)] {
            assert_eq!(
                exchange(&path, scope, "{}", timeout).unwrap(),
                format!("{{\"count\":{expected}}}")
            );
        }
        serve.join().unwrap();
    }

    #[test]
    fn incomplete_corrupt_and_oversize_replies_are_discarded() {
        for bytes in [
            b"{}".to_vec(),
            b"bad\n".to_vec(),
            b"{}\n{}\n".to_vec(),
            vec![b'x'; MAX_LINE + 1],
        ] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let responder = thread::spawn(move || {
                let mut request = [0; 3];
                server.read_exact(&mut request).unwrap();
                let _ = server.write_all(&bytes);
            });
            let result = round_trip(&mut client, "{}", Instant::now() + Duration::from_secs(10));
            drop(client);
            responder.join().unwrap();
            assert!(result.is_err());
        }
        let (mut client, _silent) = UnixStream::pair().unwrap();
        let error = round_trip(
            &mut client,
            "{}",
            Instant::now() + Duration::from_millis(20),
        )
        .unwrap_err();
        assert!(matches!(
            error.kind(),
            ErrorKind::WouldBlock | ErrorKind::TimedOut
        ));
    }

    #[test]
    fn admission_is_bounded_and_invalid_requests_never_connect() {
        let key = Key {
            path: PathBuf::from("/missing"),
            scope: "a".into(),
            device: 0,
            inode: 0,
        };
        let mut pool = Pool::new();
        for _ in 0..LIMIT {
            assert!(pool.checkout(&key).unwrap().is_none());
        }
        assert_eq!(
            pool.checkout(&key).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        for request in ["{}\n{}", "[]", ""] {
            assert_eq!(
                exchange(&key.path, "a", request, Duration::from_secs(1))
                    .unwrap_err()
                    .kind(),
                ErrorKind::InvalidInput
            );
        }
    }
}
