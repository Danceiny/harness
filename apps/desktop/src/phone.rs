//! The paired phones. A phone talks straight to this app over TLS; there is no server between them and no
//! account. Nothing listens until the human starts a pairing in the window, and nothing is left listening
//! once the last phone is removed.
//!
//! One connection carries one question: a line of JSON each way. Pairing takes two lines each way, and both
//! sides prove that they know the code on the screen, over the certificate they see. So a machine in between,
//! which would have to show its own certificate, is found out, and the code itself is never sent.
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aws_lc_rs::rand::SecureRandom;
use aws_lc_rs::{digest, hmac};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::harness::{failed, Problem};

/// harness refuses an agent's writes to this name in the engineer's directory: a line in it is authority.
const FILE: &str = "phones.json";
const PORT: u16 = 47600;
/// Without 0, 1, I and O. 16 of 32 letters are 80 bits: not to be guessed from a proof in five minutes.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LENGTH: usize = 16;
const PAIRING: Duration = Duration::from_secs(300);
const LONGEST_LINE: usize = 64 * 1024;
const PATIENCE: Duration = Duration::from_secs(10);
const AT_ONCE: usize = 8;

#[derive(Clone, Serialize, Deserialize)]
struct Phone {
    id: String,
    name: String,
    /// The digest of its token: the token itself is only on the phone.
    token: String,
    /// Seconds since 1970.
    added: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Store {
    port: u16,
    certificate: String,
    key: String,
    phones: Vec<Phone>,
}

struct Pairing {
    code: String,
    until: Instant,
}

#[derive(Default)]
struct Inner {
    /// The engineer's directory, once a board has said it.
    home: Option<PathBuf>,
    store: Option<Store>,
    pairing: Option<Pairing>,
    listening: bool,
    trouble: String,
}

type Answer = dyn Fn(&str, &Value) -> Result<Value, Problem> + Send + Sync;

/// What the phones may ask is `answer`'s to say; who may ask is decided here.
#[derive(Clone)]
pub struct Phones {
    inner: Arc<Mutex<Inner>>,
    answer: Arc<Answer>,
    changed: Arc<dyn Fn() + Send + Sync>,
}

impl Phones {
    pub fn new(
        answer: impl Fn(&str, &Value) -> Result<Value, Problem> + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Phones {
        Phones {
            inner: Arc::default(),
            answer: Arc::new(answer),
            changed: Arc::new(changed),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whose phones these are. Reads them the first time, and when the engineer changes.
    pub fn belong_to(&self, home: &Path) {
        self.load_home(home, true);
    }

    /// Orca can inspect paired devices without competing with a running Mac app for its port.
    pub fn inspect(&self, home: &Path) {
        self.load_home(home, false);
    }

    fn load_home(&self, home: &Path, listen: bool) {
        let mut inner = self.lock();
        let same = inner.home.as_deref() == Some(home);
        if !same {
            inner.home = Some(home.to_path_buf());
            inner.pairing = None;
            inner.trouble.clear();
        }
        Self::refresh(&mut inner);
        if listen && !same {
            self.listen(&mut inner);
        }
    }

    // Both windows may be open. A device removed in either must stop being
    // accepted by the process holding the listener, even before its next board read.
    fn refresh(inner: &mut Inner) {
        let Some(home) = &inner.home else { return };
        match load(&home.join(FILE)) {
            // The first pairing has an in-memory certificate until the phone joins.
            Ok(None)
                if inner.pairing.is_some()
                    && inner.store.as_ref().is_some_and(|s| s.phones.is_empty()) => {}
            Ok(store) => inner.store = store,
            Err(problem) => {
                inner.trouble = problem;
                inner.store = None;
            }
        }
    }

    /// What the window shows.
    pub fn show(&self) -> Value {
        let mut inner = self.lock();
        Self::refresh(&mut inner);
        let phones = inner.store.iter().flat_map(|store| &store.phones);
        let pairing = inner
            .pairing
            .as_ref()
            .filter(|pairing| pairing.until > Instant::now())
            .map(|pairing| {
                let port = inner.store.as_ref().map_or(PORT, |store| store.port);
                let address = format!("{}:{port}", own_address());
                json!({
                    "address": address,
                    "code": spaced(&pairing.code),
                    "qr": qr(&format!("harness-phone:{address}/{}", pairing.code)),
                })
            });
        json!({
            "phones": phones.map(|phone| json!({"id": phone.id, "name": phone.name, "added": phone.added})).collect::<Vec<_>>(),
            "pairing": pairing,
            "trouble": inner.trouble,
        })
    }

    /// A new code, good for one phone and five minutes.
    pub fn pair(&self) -> Result<(), Problem> {
        let mut inner = self.lock();
        Self::refresh(&mut inner);
        let Some(home) = inner.home.clone() else {
            return Err(failed(
                "this needs a harness CLI that says where the engineer's directory is",
            ));
        };
        if inner.store.is_none() {
            // A file that could not be read is not written over: it may hold phones.
            if !inner.trouble.is_empty() && home.join(FILE).exists() {
                return Err(failed(inner.trouble.clone()));
            }
            inner.store = Some(new_store()?);
        }
        inner.pairing = Some(Pairing {
            code: random::<CODE_LENGTH>()?
                .iter()
                .map(|byte| LETTERS[usize::from(byte % 32)] as char)
                .collect(),
            until: Instant::now() + PAIRING,
        });
        inner.trouble.clear();
        self.listen(&mut inner);
        match inner.trouble.is_empty() {
            true => Ok(()),
            false => {
                inner.pairing = None;
                Err(failed(inner.trouble.clone()))
            }
        }
    }

    pub fn stop_pairing(&self) {
        self.lock().pairing = None;
    }

    pub fn remove(&self, id: &str) -> Result<(), Problem> {
        let mut inner = self.lock();
        let Some(home) = &inner.home else {
            return Ok(());
        };
        let _update = super::exclusive(home, "desktop-phones.lock")?;
        Self::refresh(&mut inner);
        let Some(mut store) = inner.store.clone() else {
            return Ok(());
        };
        store.phones.retain(|phone| phone.id != id);
        keep(&mut inner, store)
    }

    fn listen(&self, inner: &mut Inner) {
        if inner.listening || !wanted(inner) {
            return;
        }
        let port = inner.store.as_ref().map_or(PORT, |store| store.port);
        let opened = TcpListener::bind(("0.0.0.0", port)).and_then(|listener| {
            listener.set_nonblocking(true)?;
            Ok(listener)
        });
        match opened {
            Ok(listener) => {
                inner.listening = true;
                let phones = self.clone();
                std::thread::spawn(move || phones.serve(&listener));
            }
            Err(error) => inner.trouble = format!("port {port}: {error}"),
        }
    }

    fn serve(&self, listener: &TcpListener) {
        let busy = Arc::new(AtomicUsize::new(0));
        loop {
            {
                let mut inner = self.lock();
                if !wanted(&inner) {
                    inner.listening = false;
                    return;
                }
            }
            let Ok((stream, peer)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let here = stream.local_addr().map(|address| address.ip()).ok();
            if from_here(peer, here) || busy.load(Ordering::SeqCst) >= AT_ONCE {
                continue;
            }
            busy.fetch_add(1, Ordering::SeqCst);
            let (phones, busy) = (self.clone(), busy.clone());
            std::thread::spawn(move || {
                // A stranger on the network gets no explanation, and neither does the window.
                let _ = phones.talk(stream);
                busy.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    fn talk(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let Some(store) = self.lock().store.clone() else {
            return Ok(());
        };
        let certificate = unhex(&store.certificate);
        let mut tls = StreamOwned::new(
            ServerConnection::new(config(&store).map_err(std::io::Error::other)?)
                .map_err(std::io::Error::other)?,
            stream,
        );
        let first = line(&mut tls)?;
        let reply = match first.get("pair") {
            Some(hello) => match self.meet(&mut tls, hello, &certificate)? {
                Some(reply) => reply,
                None => return Ok(()),
            },
            None => self.reply(&first),
        };
        say(&mut tls, &reply)?;
        tls.conn.send_close_notify();
        tls.flush()
    }

    /// One question of a paired phone.
    fn reply(&self, asked: &Value) -> Value {
        let token = hash(asked["token"].as_str().unwrap_or_default().as_bytes());
        let known = {
            let mut inner = self.lock();
            Self::refresh(&mut inner);
            inner
                .store
                .iter()
                .flat_map(|s| &s.phones)
                .find(|phone| phone.token == token)
                .map(|phone| phone.id.clone())
        };
        let Some(id) = known else {
            return json!({"unpaired": true});
        };
        let ask = asked["ask"].as_str().unwrap_or_default();
        let answer = match ask {
            "leave" => self.remove(&id).map(|()| {
                (self.changed)();
                Value::Null
            }),
            _ => (self.answer)(ask, &asked["with"]),
        };
        match answer {
            Ok(value) => json!({"ok": value}),
            Err(problem) => json!({"problem": problem}),
        }
    }

    /// Pairing. None: there is no pairing now, or the other side does not know the code.
    fn meet(
        &self,
        tls: &mut (impl Read + Write),
        hello: &Value,
        certificate: &[u8],
    ) -> std::io::Result<Option<Value>> {
        let code = self
            .lock()
            .pairing
            .as_ref()
            .filter(|pairing| pairing.until > Instant::now())
            .map(|pairing| pairing.code.clone());
        let Some(code) = code else {
            return Ok(Some(json!({"unpaired": true})));
        };
        let theirs = hello["nonce"].as_str().unwrap_or_default();
        let ours = hex(&random::<32>().map_err(|problem| std::io::Error::other(problem.text))?);
        let print = hash(certificate);
        let proof = prove(&code, "computer", theirs, &ours, &print);
        say(tls, &json!({"nonce": ours, "proof": proof}))?;
        let answer = line(tls)?;
        let expected = message("phone", theirs, &ours, &print);
        let given = unhex(answer["proof"].as_str().unwrap_or_default());
        if hmac::verify(&key(&code), expected.as_bytes(), &given).is_err() {
            return Ok(None);
        }
        let token = hex(&random::<32>().map_err(|problem| std::io::Error::other(problem.text))?);
        let name: String = hello["name"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|character| !character.is_control())
            .take(40)
            .collect();
        let phone = Phone {
            id: hash(token.as_bytes())[..12].to_string(),
            name,
            token: hash(token.as_bytes()),
            added: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |passed| passed.as_secs()),
        };
        {
            let mut inner = self.lock();
            // One code, one phone, even when two answer at once.
            if inner.pairing.as_ref().map(|pairing| &pairing.code) != Some(&code) {
                return Ok(None);
            }
            let Some(home) = &inner.home else {
                return Ok(None);
            };
            let _update = match super::exclusive(home, "desktop-phones.lock") {
                Ok(lock) => lock,
                Err(problem) => return Ok(Some(json!({"problem": problem}))),
            };
            Self::refresh(&mut inner);
            let Some(mut store) = inner.store.clone() else {
                return Ok(None);
            };
            store.phones.push(phone);
            if let Err(problem) = keep(&mut inner, store) {
                return Ok(Some(json!({"problem": problem})));
            }
            inner.pairing = None;
        }
        (self.changed)();
        Ok(Some(json!({"ok": {"token": token}})))
    }
}

fn wanted(inner: &Inner) -> bool {
    let phones = inner
        .store
        .as_ref()
        .is_some_and(|store| !store.phones.is_empty());
    let pairing = inner
        .pairing
        .as_ref()
        .is_some_and(|pairing| pairing.until > Instant::now());
    phones || pairing
}

/// A phone is another machine. What runs on this one, an agent for example, is not let in even with a token.
fn from_here(peer: SocketAddr, here: Option<IpAddr>) -> bool {
    peer.ip().is_loopback() || Some(peer.ip()) == here
}

/// The address other machines on the network reach this one by. Nothing is sent to find it.
fn own_address() -> IpAddr {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("192.0.2.1:9")?;
            socket.local_addr()
        })
        .map_or(IpAddr::from([127, 0, 0, 1]), |address| address.ip())
}

// --- the file ------------------------------------------------------------------------------

fn load(path: &Path) -> Result<Option<Store>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let store: Store =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    config(&store).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Some(store))
}

/// On disk first, then in memory: a phone is never let in, or left out, only until the next start.
fn keep(inner: &mut Inner, store: Store) -> Result<(), Problem> {
    let Some(home) = &inner.home else {
        return Err(failed("no engineer"));
    };
    write(&home.join(FILE), &store).map_err(|error| failed(format!("{FILE}: {error}")))?;
    inner.store = Some(store);
    Ok(())
}

fn write(path: &Path, store: &Store) -> std::io::Result<()> {
    let beside = path.with_extension(format!("{}.new", std::process::id()));
    let _ = std::fs::remove_file(&beside);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&beside)?;
    file.write_all(&serde_json::to_vec_pretty(store)?)?;
    file.sync_all()?;
    std::fs::rename(&beside, path)
}

fn new_store() -> Result<Store, Problem> {
    let made = rcgen::generate_simple_self_signed(vec!["harness".to_string()])
        .map_err(|error| failed(error.to_string()))?;
    Ok(Store {
        port: PORT,
        certificate: hex(made.cert.der()),
        key: hex(&made.key_pair.serialize_der()),
        phones: Vec::new(),
    })
}

// --- the wire ------------------------------------------------------------------------------

fn config(store: &Store) -> Result<Arc<ServerConfig>, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(unhex(&store.certificate))],
            PrivatePkcs8KeyDer::from(unhex(&store.key)).into(),
        )?;
    Ok(Arc::new(config))
}

fn say(stream: &mut impl Write, value: &Value) -> std::io::Result<()> {
    stream.write_all(format!("{value}\n").as_bytes())?;
    stream.flush()
}

/// One line, of a bounded length and within a bounded time.
fn line(stream: &mut impl Read) -> std::io::Result<Value> {
    let started = Instant::now();
    let (mut bytes, mut part) = (Vec::new(), [0; 4096]);
    while !bytes.ends_with(b"\n") {
        let read = stream.read(&mut part)?;
        if read == 0 || bytes.len() + read > LONGEST_LINE || started.elapsed() > PATIENCE {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        bytes.extend_from_slice(&part[..read]);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn key(code: &str) -> hmac::Key {
    hmac::Key::new(hmac::HMAC_SHA256, code.as_bytes())
}

fn message(side: &str, phone: &str, computer: &str, certificate: &str) -> String {
    format!("harness {side}\n{phone}\n{computer}\n{certificate}")
}

fn prove(code: &str, side: &str, phone: &str, computer: &str, certificate: &str) -> String {
    let said = message(side, phone, computer, certificate);
    hex(hmac::sign(&key(code), said.as_bytes()).as_ref())
}

fn random<const N: usize>() -> Result<[u8; N], Problem> {
    let mut bytes = [0; N];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| failed("no random numbers"))?;
    Ok(bytes)
}

fn hash(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What is not hex is no bytes: nothing matches that.
fn unhex(text: &str) -> Vec<u8> {
    let digits: Option<Vec<u32>> = text.chars().map(|digit| digit.to_digit(16)).collect();
    match digits {
        Some(digits) if digits.len() % 2 == 0 => digits
            .chunks(2)
            .map(|pair| (pair[0] * 16 + pair[1]) as u8)
            .collect(),
        _ => Vec::new(),
    }
}

fn spaced(code: &str) -> String {
    let parts: Vec<String> = code
        .as_bytes()
        .chunks(4)
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    parts.join("-")
}

/// The picture, a row of `1` and `0` at a time.
fn qr(text: &str) -> Vec<String> {
    let Ok(code) = qrcode::QrCode::new(text) else {
        return Vec::new();
    };
    code.to_colors()
        .chunks(code.width())
        .map(|row| {
            row.iter()
                .map(|dot| dot.select('1', '0'))
                .collect::<String>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::ServerName;
    use rustls::{ClientConfig, ClientConnection};
    use std::os::unix::fs::PermissionsExt;

    fn home(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("harness-phones-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn desk(home: &Path) -> Phones {
        let phones = Phones::new(
            |ask, with| match ask {
                "echo" => Ok(with.clone()),
                _ => Err(failed("no")),
            },
            || {},
        );
        phones.belong_to(home);
        // As `pair` does, without the port.
        let mut inner = phones.lock();
        if inner.store.is_none() {
            inner.store = Some(new_store().unwrap());
        }
        drop(inner);
        phones
    }

    fn offer(phones: &Phones, code: &str) {
        phones.lock().pairing = Some(Pairing {
            code: code.into(),
            until: Instant::now() + PAIRING,
        });
    }

    #[derive(Debug)]
    struct Anyone(Arc<rustls::crypto::CryptoProvider>);
    impl rustls::client::danger::ServerCertVerifier for Anyone {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            unreachable!("only TLS 1.3 is offered")
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            certificate: &CertificateDer<'_>,
            signed: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            let known = &self.0.signature_verification_algorithms;
            rustls::crypto::verify_tls13_signature(message, certificate, signed, known)
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    /// A phone on a connection of its own; the loopback guard is `serve`'s and is tested apart.
    fn call(phones: &Phones) -> StreamOwned<ClientConnection, TcpStream> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let phones = phones.clone();
        std::thread::spawn(move || phones.talk(listener.accept().unwrap().0));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Anyone(provider)))
            .with_no_client_auth();
        let name = ServerName::try_from("harness").unwrap();
        let client = ClientConnection::new(Arc::new(config), name).unwrap();
        StreamOwned::new(client, TcpStream::connect(address).unwrap())
    }

    fn ask(phones: &Phones, question: &Value) -> Value {
        let mut tls = call(phones);
        say(&mut tls, question).unwrap();
        line(&mut tls).unwrap()
    }

    /// Pairs as a phone that knows `code` and sees `certificate`, or the real one.
    fn pair(phones: &Phones, code: &str, certificate: Option<&str>) -> std::io::Result<Value> {
        let mut tls = call(phones);
        say(
            &mut tls,
            &json!({"pair": {"nonce": "aa", "name": "Pixel\n8"}}),
        )?;
        let hello = line(&mut tls)?;
        let Some(theirs) = hello["nonce"].as_str() else {
            return Ok(hello);
        };
        let print = hash(&tls.conn.peer_certificates().unwrap()[0]);
        let print = certificate.unwrap_or(&print);
        if certificate.is_none() && code == "GOODGOODGOODGOOD" {
            assert_eq!(hello["proof"], prove(code, "computer", "aa", theirs, print));
        }
        let proof = prove(code, "phone", "aa", theirs, print);
        say(&mut tls, &json!({ "proof": proof }))?;
        line(&mut tls)
    }

    #[test]
    fn a_phone_is_let_in_by_the_code_on_the_screen_once() {
        let home = home("pair");
        let phones = desk(&home);
        assert_eq!(
            pair(&phones, "GOODGOODGOODGOOD", None).unwrap()["unpaired"],
            true
        );
        offer(&phones, "GOODGOODGOODGOOD");
        assert!(pair(&phones, "BADBADBADBADBADB", None).is_err());
        assert!(
            pair(&phones, "GOODGOODGOODGOOD", Some("another")).is_err(),
            "a machine in between shows another certificate"
        );
        let token = pair(&phones, "GOODGOODGOODGOOD", None).unwrap()["ok"]["token"].clone();
        assert_eq!(
            pair(&phones, "GOODGOODGOODGOOD", None).unwrap()["unpaired"],
            true,
            "one code, one phone"
        );
        let question = json!({"token": token, "ask": "echo", "with": {"id": "R-1"}});
        assert_eq!(ask(&phones, &question)["ok"]["id"], "R-1");
        assert_eq!(
            ask(&phones, &json!({"token": token, "ask": "rm"}))["problem"]["text"],
            "no"
        );
        for stranger in [
            json!({"ask": "echo"}),
            json!({"token": "", "ask": "echo"}),
            json!({"token": phones.lock().store.as_ref().unwrap().phones[0].token, "ask": "echo"}),
        ] {
            assert_eq!(ask(&phones, &stranger), json!({"unpaired": true}));
        }

        // Kept for the next start, readable by nobody else, and without the token.
        let file = home.join(FILE);
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let kept = std::fs::read_to_string(&file).unwrap();
        assert!(!kept.contains(token.as_str().unwrap()));
        // An Orca panel can display saved pairings alongside the Mac app without
        // taking over its port or generating a pairing code.
        let panel = Phones::new(|_, _| Ok(Value::Null), || {});
        panel.inspect(&home);
        assert_eq!(panel.show()["phones"][0]["name"], "Pixel8");
        assert_eq!(panel.show()["pairing"], Value::Null);
        assert!(!panel.lock().listening);
        let later = desk(&home);
        assert_eq!(later.show()["phones"][0]["name"], "Pixel8");
        assert_eq!(ask(&later, &question)["ok"]["id"], "R-1");

        assert_eq!(
            ask(&later, &json!({"token": token, "ask": "leave"}))["ok"],
            Value::Null
        );
        assert_eq!(ask(&later, &question), json!({"unpaired": true}));
        assert!(!wanted(&later.lock()), "nothing listens for nobody");
    }

    #[test]
    fn another_window_can_revoke_a_phone_while_the_first_is_open() {
        let home = home("revoke");
        let first = desk(&home);
        offer(&first, "GOODGOODGOODGOOD");
        let paired = pair(&first, "GOODGOODGOODGOOD", None).unwrap();
        let request = json!({"token":paired["ok"]["token"],"ask":"echo","with":{"id":"R-1"}});
        assert_eq!(first.reply(&request)["ok"]["id"], "R-1");
        let panel = Phones::new(|_, _| Ok(Value::Null), || {});
        panel.inspect(&home);
        assert!(!panel.lock().listening);
        let devices = panel.show();
        panel
            .remove(devices["phones"][0]["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(first.reply(&request), json!({"unpaired":true}));
        assert!(!wanted(&first.lock()));
    }

    #[test]
    fn a_code_runs_out() {
        let phones = desk(&home("late"));
        offer(&phones, "GOODGOODGOODGOOD");
        assert!(wanted(&phones.lock()));
        phones.lock().pairing.as_mut().unwrap().until = Instant::now();
        assert!(!wanted(&phones.lock()));
        assert_eq!(phones.show()["pairing"], Value::Null);
        assert_eq!(
            pair(&phones, "GOODGOODGOODGOOD", None).unwrap()["unpaired"],
            true
        );
    }

    #[test]
    fn a_damaged_list_is_said_and_not_written_over() {
        let home = home("damaged");
        std::fs::write(home.join(FILE), "{").unwrap();
        let phones = Phones::new(|_, _| Ok(Value::Null), || {});
        phones.belong_to(&home);
        assert!(phones.show()["trouble"].as_str().unwrap().contains(FILE));
        assert!(phones.pair().is_err());
        assert_eq!(std::fs::read_to_string(home.join(FILE)).unwrap(), "{");
    }

    #[test]
    fn what_runs_on_this_machine_is_no_phone() {
        let peer = |text: &str| -> SocketAddr { text.parse().unwrap() };
        let here = Some("192.168.1.20".parse().unwrap());
        assert!(from_here(peer("127.0.0.1:5000"), here));
        assert!(from_here(peer("192.168.1.20:5000"), here));
        assert!(!from_here(peer("192.168.1.31:5000"), here));
    }

    /// The same values are in the phone's `LinkTest`.
    #[test]
    fn both_sides_compute_the_same_proof() {
        assert_eq!(
            prove("GOODGOODGOODGOOD", "phone", "aa", "bb", "cc"),
            "fa26c5597e528c9062c164201a89f99908ce91b04db424cb253ff6b54a86d595"
        );
    }

    /// Not a test: the computer for `apps/android/device-test.mjs`. It serves the example's board on the real
    /// port with a code that is known, and prints every answer it is given. An emulator's connections come
    /// from this machine, so the guard of `serve` is left out.
    #[test]
    #[ignore = "serves until it is stopped"]
    fn a_desk_for_the_device_test() {
        let demo: Value = serde_json::from_str(include_str!("../ui/demo.json")).unwrap();
        let mut board = demo["frames"][0]["board"].clone();
        board["channels"] = json!(["phone"]);
        let first = board["requests"][0].clone();
        // After an answer nothing waits, and a while later the next request comes: while the app is closed.
        let waiting = Mutex::new((first, Instant::now()));
        let phones = Phones::new(
            move |ask, with| {
                let (request, from) = &mut *waiting.lock().unwrap();
                match ask {
                    "board" => {
                        let mut board = board.clone();
                        if Instant::now() < *from {
                            board["requests"] = json!([]);
                        } else {
                            board["requests"] = json!([request]);
                        }
                        Ok(json!({"board": board, "problem": null}))
                    }
                    "decide" => {
                        println!("DECIDED {with}");
                        *from = Instant::now() + Duration::from_secs(20);
                        request["what"] = json!("Publish shop 1.0");
                        request["digest"] = json!("next");
                        Ok(Value::Null)
                    }
                    _ => Err(failed("not in this test")),
                }
            },
            || println!("CHANGED"),
        );
        phones.belong_to(&home("device"));
        phones.lock().store = Some(new_store().unwrap());
        phones.lock().pairing = Some(Pairing {
            code: "GOODGOODGOODGOOD".into(),
            until: Instant::now() + 6 * PAIRING,
        });
        let listener = TcpListener::bind(("127.0.0.1", PORT)).unwrap();
        println!("READY");
        for stream in listener.incoming().flatten() {
            let phones = phones.clone();
            std::thread::spawn(move || phones.talk(stream));
        }
    }

    #[test]
    fn a_line_has_a_longest_length() {
        let long = vec![b' '; LONGEST_LINE + 1];
        assert!(line(&mut long.as_slice()).is_err());
        assert!(line(&mut b"{}".as_slice()).is_err(), "cut off");
    }
}
