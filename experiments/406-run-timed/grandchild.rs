// Is the join on the timeout path merely slow, or unbounded? (issue #406)
//
// The drain threads hold the read ends of the pipes and `read_to_end` returns only at EOF, which arrives only
// once every holder of the write end has closed it. A grandchild that outlives the killed child is such a
// holder, so joining waits for the grandchild and not for the child.
//
//   rustc -O --edition 2021 grandchild.rs -o grandchild && ./grandchild join && ./grandchild nojoin
//
// Standalone, std only, offline; reads no harness home.
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
fn drain(mut s: Option<impl Read>) -> Vec<u8> {
    let mut b = Vec::new();
    if let Some(s) = s.as_mut() { let _ = s.read_to_end(&mut b); }
    b
}
fn main() {
    let join = std::env::args().nth(1).unwrap() == "join";
    let t0 = Instant::now();
    let mut child = Command::new("sh").arg("-c").arg("sleep 5 & exec sleep 30")
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (o, e) = (child.stdout.take(), child.stderr.take());
    let out = std::thread::spawn(move || drain(o));
    let err = std::thread::spawn(move || drain(e));
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let reaped = t0.elapsed();
                if join { let _ = out.join(); let _ = err.join(); }
                println!("join={} reaped at {:?}, returned at {:?}", join, reaped, t0.elapsed());
                return;
            }
            Err(_) => return,
        }
    }
}
