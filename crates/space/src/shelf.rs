//! Reads models in the background and keeps them, also on the disk for the next time.

use crate::made::Plan;
use crate::{Source, Space};
use ecad_board::Board;
use ecad_compute::Compute;
use ecad_solid::{Error, Fineness, Material, Piece, Solid};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

/// Goes up whenever the same file would give other triangles.
const VERSION: u32 = 3;
/// The most that is kept on the disk.
const MOST: u64 = 1 << 30;

type Found = Option<Arc<Solid>>;

pub struct Shelf {
    /// `None` while a model is being read, and `Some(None)` if it could not be.
    models: HashMap<Source, Option<Found>>,
    /// Where they are read.
    pub compute: Compute,
    /// Models whose turn has not come, with their bytes if they are in the board.
    queue: VecDeque<(Source, Option<Vec<u8>>)>,
    folder: Option<PathBuf>,
    sender: Sender<(Source, Result<Solid, Error>)>,
    done: Receiver<(Source, Result<Solid, Error>)>,
    wake: Arc<dyn Fn() + Send + Sync>,
    waiting: usize,
    /// Models that could not be read, or not entirely, and why.
    pub problems: Vec<(Source, String)>,
}

impl Shelf {
    /// `wake` is called from another thread whenever [`Shelf::update`] has something to do. In
    /// `folder` read models are kept.
    pub fn new(
        folder: Option<PathBuf>,
        compute: Compute,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Shelf {
        let (sender, done) = channel();
        if let Some(folder) = folder.clone() {
            compute.pool.spawn(move || tidy(&folder, MOST));
        }
        Shelf {
            models: HashMap::new(),
            compute,
            queue: VecDeque::new(),
            folder,
            sender,
            done,
            wake: Arc::new(wake),
            waiting: 0,
            problems: Vec::new(),
        }
    }

    /// Starts to read the models of a board that are not here yet.
    pub fn fetch(&mut self, board: &Board, space: &Space) {
        for source in space.parts.iter().filter_map(|p| p.source.as_ref()) {
            if self.models.contains_key(source) {
                continue;
            }
            self.models.insert(source.clone(), None);
            self.waiting += 1;
            if let Source::Made(footprint, _) = source {
                let f = board.footprints.get(*footprint as usize);
                let plan = f.and_then(|f| Plan::new(f, space.body.thickness));
                let (sender, wake, source) =
                    (self.sender.clone(), self.wake.clone(), source.clone());
                self.compute.pool.spawn(move || {
                    let solid = plan.map(|p| p.solid()).ok_or(Error::Empty);
                    // Nobody waits any more if this fails.
                    let _ = sender.send((source, solid));
                    wake();
                });
                continue;
            }
            let bytes = match source {
                Source::Embedded(name, sum) => ecad_project::embedded_model(&board.doc, name, sum),
                _ => None,
            };
            self.queue.push_back((source.clone(), bytes));
        }
        self.go_on();
    }

    /// Starts a few of those that wait. Some models take seconds, so other work on the same
    /// threads must not have to wait for all of them.
    fn go_on(&mut self) {
        let most = 4 * self.compute.pool.current_num_threads();
        while self.waiting - self.queue.len() < most {
            let Some((source, bytes)) = self.queue.pop_front() else { return };
            let sender = self.sender.clone();
            let (folder, wake) = (self.folder.clone(), self.wake.clone());
            self.compute.pool.spawn(move || {
                let solid = read(&source, bytes, folder.as_deref());
                // Nobody waits any more if this fails.
                let _ = sender.send((source, solid));
                wake();
            });
        }
    }

    /// Takes in what has been read since the last time. Tells whether there was anything.
    pub fn update(&mut self) -> bool {
        let mut any = false;
        while let Ok(done) = self.done.try_recv() {
            self.take(done);
            any = true;
        }
        self.go_on();
        any
    }

    /// Waits until everything has been read.
    pub fn finish(&mut self) {
        while self.waiting > 0 {
            let Ok(done) = self.done.recv() else { return };
            self.take(done);
            self.go_on();
        }
    }

    fn take(&mut self, (source, solid): (Source, Result<Solid, Error>)) {
        self.waiting -= 1;
        let solid = match solid {
            Ok(solid) => {
                for w in &solid.warnings {
                    self.problems.push((source.clone(), w.clone()));
                }
                Some(Arc::new(solid))
            }
            Err(e) => {
                self.problems.push((source.clone(), e.to_string()));
                None
            }
        };
        self.models.insert(source, Some(solid));
    }

    /// How many models are still being read.
    pub fn waiting(&self) -> usize {
        self.waiting
    }

    /// `None` while the model is being read, and `Some(None)` if it could not be.
    pub fn get(&self, source: &Source) -> Option<Option<&Arc<Solid>>> {
        self.models.get(source)?.as_ref().map(Option::as_ref)
    }
}

pub(crate) fn read(source: &Source, bytes: Option<Vec<u8>>, folder: Option<&Path>) -> Result<Solid, Error> {
    let damaged = |e: std::io::Error| Error::Damaged(e.to_string());
    let (name, stamp) = match source {
        Source::File(path) => {
            let about = path.metadata().map_err(damaged)?;
            let changed =
                about.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
            let changed = changed.map_or(0, |t| t.as_nanos());
            (path.to_string_lossy().into_owned(), format!("{} {changed}", about.len()))
        }
        Source::Embedded(name, sum) => (name.clone(), sum.clone()),
        // Quickly read, so there is nothing to keep.
        Source::Made(..) => return Err(Error::Empty),
        Source::BuiltIn(model) => return ecad_models::built_in().read(*model).map_err(damaged),
    };
    // Without a check sum nothing tells whether the content is the same.
    let kept = folder.filter(|_| !stamp.is_empty());
    let kept =
        kept.map(|f| f.join(format!("{:032x}", hash(&format!("{VERSION}\n{stamp}\n{name}")))));
    if let Some(solid) = kept.as_ref().and_then(|p| unpack(&std::fs::read(p).ok()?)) {
        return Ok(solid);
    }
    let bytes = match (bytes, source) {
        (Some(bytes), _) => bytes,
        (None, Source::File(path)) => std::fs::read(path).map_err(damaged)?,
        (None, _) => return Err(Error::Damaged("it is not in the board".to_owned())),
    };
    let solid = ecad_solid::read(&name, &bytes, Fineness::default())?;
    if let Some(path) = kept {
        // Another window may write the same file, so it only appears once it is whole.
        let new = path.with_extension(format!("new{}", std::process::id()));
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        if std::fs::write(&new, pack(&solid)).is_err() || std::fs::rename(&new, &path).is_err() {
            let _ = std::fs::remove_file(&new);
        }
    }
    Ok(solid)
}

/// FNV-1a, which stays the same from one version of Rust to the next.
fn hash(text: &str) -> u128 {
    text.bytes().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |h, b| {
        (h ^ b as u128).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
    })
}

/// Deletes the oldest files until what is left fits.
fn tidy(folder: &Path, most: u64) {
    let inside = std::fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok);
    let mut files: Vec<_> = inside
        .filter_map(|e| {
            let about = e.metadata().ok().filter(|m| m.is_file())?;
            // Only what this wrote itself.
            let name = e.file_name().into_string().ok()?;
            let is_own = name.len() >= 32 && name.bytes().take(32).all(|b| b.is_ascii_hexdigit());
            is_own.then_some((about.modified().ok()?, about.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut size: u64 = files.iter().map(|f| f.1).sum();
    for (_, length, path) in files {
        if size <= most {
            return;
        }
        if std::fs::remove_file(path).is_ok() {
            size -= length;
        }
    }
}

const MARK: [u8; 8] = *b"ecad3d\0\x01";

fn pack(solid: &Solid) -> Vec<u8> {
    let mut out = MARK.to_vec();
    let number = |out: &mut Vec<u8>, n: usize| out.extend((n as u32).to_le_bytes());
    number(&mut out, solid.warnings.len());
    for w in &solid.warnings {
        number(&mut out, w.len());
        out.extend(w.as_bytes());
        out.resize(out.len().next_multiple_of(4), 0);
    }
    number(&mut out, solid.pieces.len());
    for p in &solid.pieces {
        let m = p.material;
        let look =
            [m.color[0], m.color[1], m.color[2], m.opacity, m.metal as u8 as f32, m.roughness];
        out.extend(bytemuck::bytes_of(&look));
        number(&mut out, p.points.len());
        number(&mut out, p.triangles.len());
        out.extend(bytemuck::cast_slice::<_, u8>(&p.points));
        out.extend(bytemuck::cast_slice::<_, u8>(&p.normals));
        out.extend(bytemuck::cast_slice::<_, u8>(&p.triangles));
    }
    out
}

/// `None` if the file is not whole.
fn unpack(bytes: &[u8]) -> Option<Solid> {
    let mut rest = bytes.strip_prefix(&MARK)?;
    let mut take = |length: usize| {
        let (now, later) = rest.split_at_checked(length)?;
        rest = later;
        Some(now)
    };
    fn number(bytes: &[u8]) -> Option<usize> {
        Some(u32::from_le_bytes(bytes.try_into().ok()?) as usize)
    }
    fn list<T: bytemuck::AnyBitPattern + bytemuck::NoUninit>(bytes: &[u8]) -> Vec<T> {
        bytemuck::pod_collect_to_vec(bytes)
    }
    let mut solid = Solid::default();
    for _ in 0..number(take(4)?)? {
        let length = number(take(4)?)?;
        let text = &take(length.next_multiple_of(4))?[..length];
        solid.warnings.push(String::from_utf8(text.to_vec()).ok()?);
    }
    for _ in 0..number(take(4)?)? {
        let look: [f32; 6] = list(take(24)?).try_into().ok()?;
        let (points, triangles) = (number(take(4)?)?, number(take(4)?)?);
        let piece = Piece {
            material: Material {
                color: [look[0], look[1], look[2]],
                opacity: look[3],
                metal: look[4] != 0.0,
                roughness: look[5],
            },
            points: list(take(points.checked_mul(12)?)?),
            normals: list(take(points * 12)?),
            triangles: list(take(triangles.checked_mul(12)?)?),
        };
        if piece.triangles.iter().flatten().any(|i| *i as usize >= points) {
            return None;
        }
        solid.pieces.push(piece);
    }
    Some(solid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Finder, Part, Place, Room};
    use ecad_compute::Choice;

    const BOX: &str = "#VRML V2.0 utf8\nShape { appearance Appearance { material Material { \
        diffuseColor 1 0 0 } } geometry Box { size 1 2 3 } }";

    #[test]
    fn packs_and_unpacks() {
        let mut solid = ecad_solid::read("a.wrl", BOX.as_bytes(), Fineness::default()).unwrap();
        solid.warnings.push("é".to_owned());
        let bytes = pack(&solid);
        let again = unpack(&bytes).unwrap();
        assert_eq!(format!("{solid:?}"), format!("{again:?}"));
        for length in 0..bytes.len() {
            assert!(unpack(&bytes[..length]).is_none());
        }
    }

    #[test]
    fn reads_in_the_background_and_keeps() {
        let folder = std::env::temp_dir().join(format!("ecad-shelf-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.wrl");
        std::fs::write(&file, BOX).unwrap();
        let board = Board::parse("(kicad_pcb (version 20240108))").unwrap();
        let mut space = Space::new(&board, &mut Finder::default());
        let part = |path: PathBuf| Part {
            footprint: 0,
            source: Some(Source::File(path)),
            place: Place::default(),
            opacity: 1.0,
            room: Room { place: Place::default(), min: [0.0; 3], max: [1.0; 3] },
            is_left_out: false,
            is_guess: false,
        };
        space.parts = vec![part(file.clone()), part(file.clone()), part(folder.join("b.wrl"))];
        let kept = folder.join("kept");
        for _ in 0..2 {
            let mut shelf = Shelf::new(Some(kept.clone()), Compute::new(Choice::default()), || {});
            shelf.fetch(&board, &space);
            assert_eq!(shelf.waiting(), 2);
            shelf.finish();
            assert_eq!(shelf.problems.len(), 1);
            let solid = shelf.get(&Source::File(file.clone())).unwrap().unwrap();
            assert_eq!(solid.triangle_count(), 12);
            assert!(shelf.get(&Source::File(folder.join("b.wrl"))).unwrap().is_none());
            assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 1);
        }
        tidy(&kept, 0);
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
