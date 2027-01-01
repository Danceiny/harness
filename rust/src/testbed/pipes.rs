//! Drive a one-shot provider without three per-call threads. A pipe is read
//! by this caller alone. Poll each ready stream once per round to prevent a
//! busy stderr from starving stdin or stdout.
use std::{
    io::{self, Read},
    os::fd::AsRawFd,
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

use std::path::Path;
use std::process::{Command, Stdio};

/// Start the provider. A file just written may be "text file busy" for a moment (another thread of
/// this process forked while it was open); it is tried again for a little while.
pub(super) fn spawn(program: &Path, args: &[String]) -> std::io::Result<std::process::Child> {
    let mut attempts = 0;
    loop {
        let started = Command::new(program)
            .args(args)
            .env_remove("HARNESS_HUMAN_CHANNEL")
            .env_remove(crate::snapshot::accept::SHOWN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match started {
            Err(error)
                if attempts < 20 && error.kind() == std::io::ErrorKind::ExecutableFileBusy =>
            {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

pub(super) fn transfer(
    child: &mut Child,
    mut input: &[u8],
    budget: Duration,
) -> io::Result<(ExitStatus, String, String)> {
    let start = Instant::now();
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut output = [Vec::new(), Vec::new()];
    let mut pipes = [
        libc::pollfd {
            fd: stdout.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: stderr.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: stdin.as_ref().expect("piped stdin").as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        },
    ];
    let mut buffer = [0u8; 8192];
    loop {
        let left = budget
            .checked_sub(start.elapsed())
            .ok_or(io::ErrorKind::TimedOut)?;
        if pipes[0].fd < 0 && pipes[1].fd < 0 {
            if let Some(status) = child.try_wait()? {
                let [out, err] = output;
                return Ok((
                    status,
                    String::from_utf8(out).unwrap_or_default(),
                    String::from_utf8_lossy(&err).into_owned(),
                ));
            }
        }
        let timeout = if pipes[0].fd < 0 && pipes[1].fd < 0 {
            1
        } else {
            left.as_millis().clamp(1, i32::MAX as u128) as i32
        };
        // SAFETY: the array contains three live or disabled descriptors.
        if unsafe { libc::poll(pipes.as_mut_ptr(), 3, timeout) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if pipes[2].revents != 0 {
            // 512 is POSIX's minimum PIPE_BUF. Never block on a long request
            // when a provider writes a large response before reading input.
            let n = input.len().min(512);
            if pipes[2].revents & libc::POLLOUT == 0
                || crate::util::feed(stdin.as_mut().unwrap(), &input[..n]).is_err()
            {
                input = &[];
            } else {
                input = &input[n..];
            }
            if input.is_empty() {
                stdin.take();
                pipes[2].fd = -1;
            }
        }
        for (i, reader) in [&mut stdout as &mut dyn Read, &mut stderr as &mut dyn Read]
            .into_iter()
            .enumerate()
        {
            if pipes[i].revents == 0 {
                continue;
            }
            match reader.read(&mut buffer) {
                Ok(0) => pipes[i].fd = -1,
                Ok(n) => output[i].extend_from_slice(&buffer[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn drains_both_outputs_before_provider_consumes_a_large_request() {
        let _home = crate::testutil::Home::new("pipes");
        let mut child=Command::new("sh").args(["-c","dd if=/dev/zero bs=1024 count=256 2>/dev/null; dd if=/dev/zero bs=1024 count=256 >&2 2>/dev/null; cat"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (status, out, err) =
            transfer(&mut child, &vec![b'a'; 262144], Duration::from_secs(30)).unwrap();
        assert!(status.success());
        assert_eq!(out.len(), 524288);
        assert_eq!(err.len(), 262144);
    }
}
