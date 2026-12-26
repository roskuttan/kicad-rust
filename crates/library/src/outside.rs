//! Packs of libraries that are not part of the program, at an address or in a file.
//!
//! So the program stays small, however many parts there are. Of a pack only the beginning is loaded,
//! which has all that a search needs. The piece with a part comes when somebody takes that part, and
//! stays on this computer. Nothing is sent but which part of the file is wanted.
//!
//! Each pack has a folder in [`Outside::of_user`]: `address`, `head` (the beginning of the file), and
//! the pieces that are here already, by their numbers.

use crate::own_folder;
use crate::pack::{Head, Pack, broken};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Read at first. It is enough for all but large packs.
const FIRST: usize = 1 << 16;
/// A wrong address must not fill the memory.
const LONGEST: usize = 1 << 28;

/// The packs that somebody added on this computer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Outside {
    folder: PathBuf,
}

/// A pack that was added.
#[derive(Clone, Debug)]
pub struct Added {
    pub address: String,
    pub pack: Arc<Pack>,
    far: Arc<Far>,
}

/// What a pack needs to load its pieces.
pub(crate) struct Far {
    address: String,
    folder: PathBuf,
    pub(crate) head: Head,
}

impl std::fmt::Debug for Far {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Far({})", self.address)
    }
}

/// So long, an address that could not be reached is not asked again by itself.
const LET_BE: Duration = Duration::from_secs(60);

/// The addresses that could not be reached, when and why. Otherwise each of many parts would take
/// the time that it needs to give up.
fn failures<T>(what: impl FnOnce(&mut HashMap<String, (Instant, String)>) -> T) -> T {
    static ALL: Mutex<Option<HashMap<String, (Instant, String)>>> = Mutex::new(None);
    let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
    what(all.get_or_insert_default())
}

/// Asks all addresses again, as somebody wants a part now.
pub fn try_again() {
    failures(HashMap::clear);
}

impl Far {
    /// Whether a piece is on this computer.
    pub(crate) fn has(&self, i: usize) -> bool {
        self.folder.join(i.to_string()).is_file()
    }

    /// A piece, from this computer or from where the pack is.
    pub(crate) fn piece(&self, i: usize) -> Result<Vec<u8>> {
        let own = self.folder.join(i.to_string());
        if let Ok(bytes) = fs::read(&own)
            && self.head.fits(i + 1, &bytes)
        {
            return Ok(bytes);
        }
        let (from, to) = self.head.place(i);
        let is_new = |f: &&(Instant, String)| f.0.elapsed() < LET_BE;
        let known =
            |all: &mut HashMap<_, _>| Some(all.get(&self.address).filter(is_new)?.1.clone());
        if let Some(why) = failures(known) {
            return Err(Error::other(why));
        }
        let bytes = read(&self.address, from, to - from).inspect_err(|e| {
            let failed = (Instant::now(), e.to_string());
            failures(|all| all.insert(self.address.clone(), failed));
        })?;
        if !self.head.fits(i + 1, &bytes) {
            let why = format!("{} is not the same any more, please load it again", self.address);
            return Err(Error::new(ErrorKind::InvalidData, why));
        }
        // Without a place to keep it, the part is there all the same.
        let _ = keep(&own, &bytes);
        Ok(bytes)
    }
}

impl Added {
    /// How many bytes all of it has, and how many of them are on this computer.
    pub fn size(&self) -> (usize, usize) {
        let head = &self.far.head;
        let is_here = |i: &usize| self.far.has(*i);
        let here = (0..head.count()).filter(is_here).map(|i| head.place(i)).map(|(a, b)| b - a);
        (head.length(), head.end() + here.sum::<usize>())
    }

    /// Which pack it is, the same on every computer that has it from the same address. It names no
    /// file of this computer.
    pub(crate) fn origin(&self) -> String {
        let folder = self.far.folder.file_name().unwrap_or_default();
        format!("pack {}", folder.to_string_lossy())
    }

    /// Loads all that is not here yet, to work without a network.
    pub fn load_all(&self) -> Result<()> {
        try_again();
        (0..self.far.head.count()).try_for_each(|i| self.far.piece(i).map(|_| ()))
    }
}

impl Outside {
    /// The place for the user who runs this.
    pub fn of_user() -> Option<Outside> {
        own_folder().map(|own| Outside::in_own(&own))
    }

    /// The place beside the parts that the user added.
    pub fn in_own(own: &Path) -> Outside {
        Outside { folder: own.join("packs") }
    }

    /// The folder of a pack.
    fn of(&self, address: &str) -> PathBuf {
        let sum = Sha256::digest(address.as_bytes());
        self.folder.join(sum[..8].iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    /// Adds a pack, or loads it again when there is a newer one at its address. An address begins
    /// with `https://`. Everything else is a file.
    pub fn add(&self, address: &str) -> Result<Added> {
        let address = match is_web(address) {
            true => address.to_owned(),
            false => std::path::absolute(address)?.to_string_lossy().into_owned(),
        };
        let here = ["http://127.0.0.1", "http://localhost"];
        if address.starts_with("http://") && !here.iter().any(|h| address.starts_with(h)) {
            let why = "others could change the pack on its way: use an address with https://";
            return Err(Error::new(ErrorKind::InvalidInput, why));
        }
        let (mut bytes, mut wanted) = (Vec::new(), FIRST);
        let head = loop {
            let more = read(&address, bytes.len(), wanted - bytes.len())?;
            let is_end = more.len() < wanted - bytes.len();
            bytes.extend(more);
            let head = Head::read(&bytes)?;
            let needed = head.as_ref().map_or(bytes.len() * 2, Head::end);
            match head {
                Some(head) if needed <= bytes.len() => break head,
                _ if is_end || needed > LONGEST => return Err(broken()),
                _ => wanted = needed,
            }
        };
        if !head.is_checked() {
            let why = "this pack is of an old form without check sums";
            return Err(Error::new(ErrorKind::InvalidData, why));
        }
        bytes.truncate(head.end());
        let folder = self.of(&address);
        // Only a whole one may take the place of one that is there.
        let far = |head| Arc::new(Far { address: address.clone(), folder: folder.clone(), head });
        Pack::open_far(far(head), &bytes)?;
        if fs::read(folder.join("head")).is_ok_and(|old| old != bytes) {
            fs::remove_dir_all(&folder)?;
        }
        fs::create_dir_all(&folder)?;
        keep(&folder.join("address"), address.as_bytes())?;
        keep(&folder.join("head"), &bytes)?;
        open(&folder)
    }

    /// Forgets a pack and what is here of it.
    pub fn remove(&self, address: &str) -> Result<()> {
        let folder = self.of(address);
        if !folder.join("address").is_file() {
            let why = format!("there is no pack from {address}");
            return Err(Error::new(ErrorKind::NotFound, why));
        }
        fs::remove_dir_all(folder)
    }

    /// The packs in the order of their names, and what is wrong with others.
    pub fn all(&self) -> (Vec<Added>, Vec<String>) {
        let folders = self.folder.read_dir().into_iter().flatten();
        let folders = folders.filter_map(|f| Some(f.ok()?.path()));
        let (mut all, mut wrong) = (Vec::new(), Vec::new());
        for folder in folders.filter(|f| f.join("address").is_file()) {
            match open(&folder) {
                Ok(added) => all.push(added),
                Err(e) => wrong.push(format!("{}: {e}", folder.display())),
            }
        }
        let key = |a: &Added| (a.pack.about.name.to_lowercase(), a.address.clone());
        all.sort_by_key(key);
        (all, wrong)
    }
}

/// Opens a pack that was added. It is only read again after a change.
fn open(folder: &Path) -> Result<Added> {
    type Open = HashMap<PathBuf, (SystemTime, u64, Added)>;
    static OPEN: Mutex<Option<Open>> = Mutex::new(None);
    let path = folder.join("head");
    let about = fs::metadata(&path)?;
    let now = (about.modified()?, about.len());
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let open = open.get_or_insert_default();
    if let Some((time, length, added)) = open.get(folder)
        && (*time, *length) == now
    {
        return Ok(added.clone());
    }
    let address = fs::read_to_string(folder.join("address"))?;
    let bytes = fs::read(&path)?;
    let head = Head::read(&bytes)?.ok_or_else(broken)?;
    let far = Arc::new(Far { address: address.clone(), folder: folder.to_owned(), head });
    let pack = Arc::new(Pack::open_far(far.clone(), &bytes)?);
    let added = Added { address, pack, far };
    open.insert(folder.to_owned(), (now.0, now.1, added.clone()));
    Ok(added)
}

/// Writes a file so that nobody ever sees half of it.
pub(crate) fn keep(path: &Path, bytes: &[u8]) -> Result<()> {
    let half = path.with_extension(format!("{}-new", std::process::id()));
    fs::write(&half, bytes)?;
    fs::rename(&half, path)
}

fn is_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

/// This part of a file. There is less of it where the file ends.
pub(crate) fn read(address: &str, from: usize, length: usize) -> Result<Vec<u8>> {
    if is_web(address) {
        return web(address, from, length);
    }
    let mut file = fs::File::open(address)?;
    file.seek(SeekFrom::Start(from as u64))?;
    let mut out = Vec::new();
    file.take(length as u64).read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(not(feature = "net"))]
fn web(address: &str, _: usize, _: usize) -> Result<Vec<u8>> {
    let why = format!("this program cannot load {address}");
    Err(Error::new(ErrorKind::Unsupported, why))
}

#[cfg(feature = "net")]
fn web(address: &str, from: usize, length: usize) -> Result<Vec<u8>> {
    use std::sync::LazyLock;
    use ureq::tls::{RootCerts, TlsConfig};
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        let seconds = |s| Some(Duration::from_secs(s));
        let agent = ureq::Agent::config_builder().tls_config(tls).user_agent("ecad");
        agent.timeout_connect(seconds(8)).timeout_global(seconds(120)).build().into()
    });
    if length == 0 {
        return Ok(Vec::new());
    }
    let failed = |e: ureq::Error| {
        let host = address.split('/').nth(2).unwrap_or(address);
        Error::other(match e {
            ureq::Error::StatusCode(404 | 410) => format!("{host} has no such file"),
            ureq::Error::StatusCode(code) => format!("{host} refuses it (code {code})"),
            ureq::Error::Tls(_) | ureq::Error::Rustls(_) => {
                format!("{host} cannot be trusted ({e})")
            }
            _ => format!("{host} cannot be reached. Are you online?"),
        })
    };
    let range = format!("bytes={from}-{}", from + length - 1);
    let mut answer = AGENT.get(address).header("Range", range).call().map_err(failed)?;
    // A server that knows no parts sends all of it.
    let skipped = if answer.status() == 206 { 0 } else { from };
    let mut body = answer.body_mut().as_reader();
    std::io::copy(&mut body.by_ref().take(skipped as u64), &mut std::io::sink())?;
    let mut out = Vec::new();
    body.take(length as u64).read_to_end(&mut out)?;
    Ok(out)
}
