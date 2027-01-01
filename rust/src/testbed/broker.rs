//! Per-user transient broker for conditional reads and explicitly enabled socket providers.
//! The caller owns scoping and revalidation. Missing, busy or incompatible brokers mean a miss.
//! The worker never executes provider binaries or inherits the caller environment.
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        io::AsRawFd,
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const ARG: &str = "--internal-testbed-cache-v2";
const SOCKET: &str = "v2.sock";
const IDLE: Duration = Duration::from_secs(30);
const IO: Duration = Duration::from_millis(150);
const MAX_VALUE: usize = 256 * 1024;
const MAX_ENTRIES: usize = 64; // At most 16 MiB plus keys and bounded I/O buffers.
const MAX_CLIENTS: usize = 80;

pub(super) fn directory() -> io::Result<PathBuf> {
    let home = crate::machine::machine_home();
    let dir = home.join("tb-cache");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    for (path, forbidden) in [(&home, 0o022), (&dir, 0o077)] {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & forbidden != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(dir)
}

// Darwin has 104 bytes for sun_path including the terminator. Gate workers and
// managed installations can have much longer machine homes. Keep ownership
// locks in the original directory, shortening only the rendezvous address.
fn socket_path(dir: &Path) -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let canonical = dir.canonicalize()?;
    let path = canonical.join(SOCKET);
    if path.as_os_str().len() < 104 {
        return Ok(path);
    }
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let short = PathBuf::from(format!("/tmp/harness-tb-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&short) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = fs::symlink_metadata(&short)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    Ok(short.join(format!("v2-{digest:x}")))
}

fn exclusive(dir: &Path) -> io::Result<File> {
    let file = File::open(dir)?;
    // SAFETY: the directory descriptor remains open for the lock's lifetime.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

fn connect(dir: &Path, start: bool) -> io::Result<UnixStream> {
    connect_with_timeout(dir, start, IO)
}
fn connect_with_timeout(dir: &Path, start: bool, wait: Duration) -> io::Result<UnixStream> {
    let socket = socket_path(dir)?;
    match UnixStream::connect(&socket) {
        Ok(stream) => return Ok(stream),
        Err(e)
            if !start
                || !matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
        {
            return Err(e)
        }
        Err(_) => {}
    }
    // A separate startup lock suppresses simultaneous spawns. The worker keeps the
    // directory lock for its entire lifetime, including socket cleanup.
    let launch = dir.join("launch");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&launch)?;
    let launch_guard = exclusive(&launch).ok();
    if launch_guard.is_some() {
        if let Ok(stream) = UnixStream::connect(&socket) {
            return Ok(stream);
        }
        let mut child = Command::new(std::env::current_exe()?)
            .arg(ARG)
            .env_clear()
            .env(
                "HARNESS_HOME",
                dir.canonicalize()?
                    .parent()
                    .ok_or(io::ErrorKind::InvalidInput)?,
            )
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        thread::Builder::new().spawn(move || {
            let _ = child.wait();
        })?;
    }
    let deadline = Instant::now() + wait;
    loop {
        match UnixStream::connect(&socket) {
            Ok(stream) => return Ok(stream),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => thread::sleep(Duration::from_millis(2)),
        }
    }
}

// A v1 request is a 64-byte SHA256 hex key, then a big-endian length and UTF-8
// payload. u32::MAX means GET on input and MISS on output. PUT replies with 0.
fn valid(key: &[u8]) -> bool {
    key.len() == 64 && key.iter().all(u8::is_ascii_hexdigit)
}

fn receive(stream: &mut UnixStream) -> io::Result<Option<String>> {
    let mut bytes = [0; 4];
    stream.read_exact(&mut bytes)?;
    match u32::from_be_bytes(bytes) {
        u32::MAX => Ok(None),
        len if len as usize <= MAX_VALUE => {
            let mut data = vec![0; len as usize];
            stream.read_exact(&mut data)?;
            Ok(Some(
                String::from_utf8(data).map_err(|_| io::ErrorKind::InvalidData)?,
            ))
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn send(stream: &mut UnixStream, value: Option<&str>) -> io::Result<()> {
    let size = value.map_or(u32::MAX, |s| s.len() as u32);
    stream.write_all(&size.to_be_bytes())?;
    if let Some(s) = value {
        stream.write_all(s.as_bytes())?;
    }
    Ok(())
}

fn exchange(key: &str, value: Option<&str>) -> io::Result<Option<String>> {
    if !valid(key.as_bytes()) || value.is_some_and(|s| s.len() > MAX_VALUE) {
        return Ok(None);
    }
    let mut stream = connect(&directory()?, value.is_some())?;
    stream.set_read_timeout(Some(IO))?;
    stream.set_write_timeout(Some(IO))?;
    stream.write_all(key.as_bytes())?;
    send(&mut stream, value)?;
    receive(&mut stream)
}

pub fn get(key: &str) -> Option<String> {
    exchange(key, None).ok().flatten()
}

pub fn put(key: &str, value: &str) {
    let _ = exchange(key, Some(value));
}

// Non-hex opcode keeps reads separate from opaque cache entries.
const READ: [u8; 64] = [b'!'; 64];
pub(super) fn request(dir: &Path, data: &str, timeout: Duration) -> io::Result<String> {
    if data.len() > MAX_VALUE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut stream = connect_with_timeout(dir, true, timeout.min(Duration::from_secs(5)))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(IO))?;
    stream.write_all(&READ)?;
    send(&mut stream, Some(data))?;
    receive(&mut stream)?.ok_or(io::ErrorKind::UnexpectedEof.into())
}

type Store = Mutex<VecDeque<([u8; 64], String)>>;

fn handle(mut stream: UnixStream, store: &Store) -> io::Result<()> {
    stream.set_read_timeout(Some(IO))?;
    stream.set_write_timeout(Some(IO))?;
    let mut key = [0; 64];
    stream.read_exact(&mut key)?;
    if key == READ {
        let data = receive(&mut stream)?.ok_or(io::ErrorKind::InvalidInput)?;
        let reply = super::shared::execute(&data).unwrap_or_else(|e| {
            serde_json::json!({
                "ok": false, "code": "unavailable", "error": format!("shared identify: {e}")
            })
            .to_string()
        });
        return send(&mut stream, Some(&reply));
    }
    if !valid(&key) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let value = receive(&mut stream)?;
    let reply = {
        let mut entries = store.lock().map_err(|_| io::ErrorKind::Other)?;
        if let Some(value) = value {
            entries.retain(|(k, _)| *k != key);
            if entries.len() == MAX_ENTRIES {
                entries.pop_front();
            }
            entries.push_back((key, value));
            Some(String::new())
        } else {
            entries
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
        }
    };
    send(&mut stream, reply.as_deref())
}

fn serve(dir: &Path, idle: Duration) -> io::Result<()> {
    let _lock = exclusive(dir)?;
    let socket = socket_path(dir)?;
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let store = Arc::new(Store::default());
    loop {
        // Sleep in the kernel until a client connects. Count each in-flight client
        // by its Arc, so idle shutdown cannot interrupt a response.
        let mut fd = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd is a valid, writable one-element poll array.
        match unsafe { libc::poll(&mut fd, 1, idle.as_millis() as i32) } {
            0 if Arc::strong_count(&store) == 1 => break,
            0 => continue,
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => continue,
            -1 => return Err(io::Error::last_os_error()),
            _ => {}
        }
        let (stream, _) = listener.accept()?;
        if Arc::strong_count(&store) <= MAX_CLIENTS {
            let shared = Arc::clone(&store);
            let _ = thread::Builder::new().spawn(move || {
                let _ = handle(stream, &shared);
            });
        }
    }
    fs::remove_file(socket)
}

pub fn worker() -> Option<i32> {
    if !std::env::args_os().skip(1).eq([ARG]) {
        return None;
    }
    // A client may exit before its reply, independently of other clients.
    // SAFETY: only this dedicated process changes its own signal disposition.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    Some(if directory().and_then(|dir| serve(&dir, IDLE)).is_ok() {
        0
    } else {
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_singleton_and_idle_shutdown() {
        let _home = crate::testutil::Home::new("tb");
        let dir = directory().unwrap();
        let key = "a".repeat(64);
        assert_eq!(get(&key), None);
        let guard = exclusive(&dir).unwrap();
        assert!(exclusive(&dir).is_err());
        drop(guard);
        let root = dir.clone();
        let worker = thread::spawn(move || serve(&root, Duration::from_millis(300)));
        let until = Instant::now() + Duration::from_secs(3);
        // Wait for listen(), not just the socket file created by bind(). Never
        // launch the test binary if the test server is unavailable.
        let mut stream = loop {
            if let Ok(stream) = connect(&dir, false) {
                break stream;
            }
            if worker.is_finished() {
                panic!("cache listener stopped before connect: {:?}", worker.join());
            }
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(2));
        };
        stream.write_all(key.as_bytes()).unwrap();
        send(&mut stream, Some("opaque")).unwrap();
        assert_eq!(receive(&mut stream).unwrap().as_deref(), Some(""));
        assert_eq!(get(&key).as_deref(), Some("opaque"));
        assert_eq!(get(&"b".repeat(64)), None);
        worker.join().unwrap().unwrap();
        assert!(!socket_path(&dir).unwrap().exists());
    }

    #[test]
    fn long_homes_keep_distinct_private_addresses() {
        let _home = crate::testutil::Home::new("long-tb");
        let root = directory().unwrap().join("x".repeat(115));
        let mut paths = Vec::new();
        for name in ["a", "b"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            let path = socket_path(&dir).unwrap();
            let listener = UnixListener::bind(&path).unwrap();
            let _client = connect(&dir, false).unwrap();
            drop(listener);
            fs::remove_file(&path).unwrap();
            paths.push(path);
        }
        assert_ne!(paths[0], paths[1]);
    }

    #[test]
    fn malformed_frames_are_not_cached() {
        let store = Store::default();
        let (mut a, b) = UnixStream::pair().unwrap();
        a.write_all(&[b'a'; 64]).unwrap();
        a.write_all(&(MAX_VALUE as u32 + 1).to_be_bytes()).unwrap();
        assert!(handle(b, &store).is_err());
        assert!(store.lock().unwrap().is_empty());
        assert!(!valid(b"not-a-digest"));
    }
}
