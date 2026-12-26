//! Reads the streams of a board file into records.

use crate::props::Props;
use crate::reader::{Reader, wide};
use crate::records::*;
use ecad_import::Compound;
use std::collections::HashMap;

/// Everything in a board file.
#[derive(Clone, Debug, Default)]
pub struct Document {
    pub board: Props,
    pub components: Vec<Props>,
    pub nets: Vec<Props>,
    pub classes: Vec<Props>,
    pub rules: Vec<Props>,
    pub dimensions: Vec<Props>,
    pub polygons: Vec<Props>,
    pub unions: Vec<Props>,
    pub pairs: Vec<Props>,
    /// Parameters of the parts: records with a `PRIMITIVEID`, each before its `NAME` and `VALUE`.
    pub parameters: Vec<Props>,
    /// Openings of the paste stencil with a shape of their own.
    pub masks: Vec<Props>,
    pub arcs: Vec<Arc>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub pads: Vec<Pad>,
    pub fills: Vec<FillRect>,
    pub texts: Vec<Text>,
    /// Corners are exact here, but curves are broken into lines.
    pub regions: Vec<Region>,
    /// The same with curves. Old files do not have these.
    pub shape_regions: Vec<Region>,
    pub bodies: Vec<Body>,
    /// Description and content. The content is not there for models that are only linked.
    pub models: Vec<(Props, Option<Vec<u8>>)>,
    /// More about a primitive, by the name of its kind and its number.
    pub extended: HashMap<(String, usize), Props>,
    /// Streams that could not be read to their end: their name, what was read, and what there is.
    pub damaged: Vec<(&'static str, usize, usize)>,
    /// The components are the footprints of a library, all at the same place.
    pub library: bool,
}

/// The programs that write such files. They differ in the names of the streams.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialect {
    Designer,
    CircuitMaker,
    CircuitStudio,
    SolidWorks,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Designer => "Altium Designer",
            Dialect::CircuitMaker => "Altium CircuitMaker",
            Dialect::CircuitStudio => "Altium CircuitStudio",
            Dialect::SolidWorks => "SOLIDWORKS PCB",
        }
    }
}

/// Each row: the plain name, then those of CircuitMaker, CircuitStudio and SOLIDWORKS PCB.
#[rustfmt::skip]
const FOLDERS: [[&str; 4]; 24] = [
    ["Arcs6", "1CEEB63FB33847F8AFC4485F64735E", "00C595EB90524FFC8C3BD9670020A2", "D2864697BB2D411B857EBD69D74447"],
    ["Board6", "96B09F5C6CEE434FBCE0DEB3E88E70", "88857D7F1DF64F7BBB61848C965636", "21CE7E3D9BFF41679BACA1184CAF54"],
    ["BoardRegions", "E3A544335C30403A991912052C936F", "8957CF30F167408D9D263D23FE7C89", "67075A4119214CE4AB174F9B1A9A41"],
    ["Classes6", "4F71DD45B09143988210841EA1C28D", "847EFBF87A5149B1AA326A52AD6357", "1122D4F14A924F9CA5C2060AF370E0"],
    ["Components6", "F9D060ACC7DD4A85BC73CB785BAC81", "465416896A15486999A39C643935D2", "208CAE8E44BD43D5B3CCA426D9331B"],
    ["ComponentBodies6", "44D9487C98CE4F0EB46AB6E9CDAF40", "1849D9B5512D452A93EABF4E40B122", "6DDF94E6CB364893BED31C189F9AF3"],
    ["Dimensions6", "068B9422DBB241258BA2DE9A6BA1A6", "16C81DBC13C447FF8B42A426677F3C", "6148AE8C77B042798B46830E96BB24"],
    ["Fills6", "6FFE038462A940E9B422EFC8F5D85E", "4E83BDC3253747F08E9006D7F57020", "5944DE0E258C41E2B0B382AC964048"],
    ["Models", "0DB009C021D946C88F1B3A32DAE94B", "C0F7599ECC6A4D648DF5BB557679AF", "874F98A7E25A48EDAD394EB891E503"],
    ["Nets6", "35D7CF51BB9B4875B3A138B32D80DC", "D95A0DA2FE9047779A5194C127F30B", "0201837ACD434D55B34BBC68B75BAB"],
    ["Pads6", "4F501041A9BC4A06BDBDAB67D3820E", "47D69BC5107A4B8DB8DAA23E39C238", "E4D0C33E25824886ABC7FEEAE7B521"],
    ["Polygons6", "A1931C8B0B084A61AA45146575FDD3", "D7038392280E4E229B9D9B5426B295", "7ABD4252549749DD8DB16804819AC3"],
    ["Regions6", "F513A5885418472886D3EF18A09E46", "FFDDC21382BB42FE8A7D0C328D272C", "6B3892541AB94CD999291D590B5C86"],
    ["Rules6", "C27718A40C94421388FAE5BD7785D7", "48B2FA96DB7546818752B34373D6C6", "7009830ADF65423FA6CCB73A77E710"],
    ["ShapeBasedRegions6", "BDAA2C70289849078C8EBEEC7F0848", "D5F54B536E124FB89E2D51B1121508", "91241C66300E4490965070BA56F6F7"],
    ["SmartUnions", "", "", ""],
    ["DifferentialPairs6", "", "", ""],
    ["PrimitiveParameters", "", "", ""],
    ["CustomMaskShapes", "", "", ""],
    ["Texts6", "A34BC67C2A5F408D8F377378C5C5E2", "349ABBB211DB4F5B8AE41B1B49555A", "4AF3D139533041489C2A57BBF9890D"],
    ["Tracks6", "412A754DBB864645BF01CD6A80C358", "530C20C225354B858B2578CAB8C08D", "5D0C6E18E16A4BBFAA256C24B79EAE"],
    ["ExtendedPrimitiveInformation", "", "", ""],
    ["Vias6", "C87A685A0EFA4A90BEEFD666198B56", "CA5F5989BCDB404DA70A9D1D3D5758", "2AF5387F097242D3A1095B6FAC3397"],
    ["WideStrings6", "C1C6540EA23C48D3BF8F9A4ABB9D6D", "87FBF0C5BC194B909FF42199450A76", "9B378679AF85466C8673A41EE46393"],
];

struct Streams<'a> {
    file: &'a Compound,
    dialect: Dialect,
}

impl<'a> Streams<'a> {
    fn find(file: &'a Compound) -> Option<Streams<'a>> {
        let board = &FOLDERS[1];
        let dialects =
            [Dialect::Designer, Dialect::CircuitMaker, Dialect::CircuitStudio, Dialect::SolidWorks];
        let dialect = (0..4).find(|i| file.stream(&format!("{}/Data", board[*i])).is_some())?;
        Some(Streams { file, dialect: dialects[dialect] })
    }

    fn stream(&self, folder: &str, name: &str) -> Option<&'a [u8]> {
        let row = FOLDERS.iter().find(|r| r[0] == folder)?;
        self.file.stream(&format!("{}/{name}", row[self.dialect as usize]))
    }

    fn data(&self, folder: &str) -> Reader<'a> {
        Reader::new(self.stream(folder, "Data").unwrap_or(&[]))
    }

    /// How many records there should be.
    fn count(&self, folder: &str) -> Option<usize> {
        Some(Reader::new(self.stream(folder, "Header")?).u32() as usize)
    }
}

impl Document {
    /// Only the parts of a board. `None` if the file is not one.
    pub fn components(file: &Compound) -> Option<Vec<Props>> {
        let mut r = Streams::find(file)?.data("Components6");
        let mut out = Vec::new();
        while r.left() >= 4 {
            let part = Props::parse(r.part().bytes_left());
            if r.failed {
                break;
            }
            out.push(part);
        }
        Some(out)
    }

    pub fn read(file: &Compound) -> Option<(Document, Dialect)> {
        let streams = Streams::find(file)?;
        let mut d = Document::default();
        let mut damaged = Vec::new();

        let mut props = |folder: &'static str, skip: usize| {
            let mut r = streams.data(folder);
            let mut out = Vec::new();
            while r.left() >= 4 {
                r.skip(skip);
                let p = Props::parse(r.part().bytes_left());
                if r.failed {
                    break;
                }
                out.push(p);
            }
            check(&streams, folder, out.len(), &r, &mut damaged);
            out
        };
        d.board = props("Board6", 0).into_iter().next()?;
        d.components = props("Components6", 0);
        d.nets = props("Nets6", 0);
        d.classes = props("Classes6", 0);
        d.rules = props("Rules6", 2);
        d.dimensions = props("Dimensions6", 2);
        d.polygons = props("Polygons6", 0);
        d.unions = props("SmartUnions", 0);
        d.pairs = props("DifferentialPairs6", 0);
        d.parameters = props("PrimitiveParameters", 0);
        d.masks = props("CustomMaskShapes", 0);
        for p in props("ExtendedPrimitiveInformation", 0) {
            let index = p.int("PRIMITIVEINDEX").and_then(|i| usize::try_from(i).ok());
            if let Some(i) = index {
                d.extended.insert((p.text("PRIMITIVEOBJECTID").to_ascii_uppercase(), i), p);
            }
        }
        props("Models", 0);
        d.models = models(|name| streams.stream("Models", name));

        let strings = wide_strings(streams.data("WideStrings6").bytes_left());
        let mut all = Records { streams, damaged };
        d.arcs = all.read("Arcs6", kind::ARC, Arc::read);
        d.tracks = all.read("Tracks6", kind::TRACK, Track::read);
        d.vias = all.read("Vias6", kind::VIA, Via::read);
        d.pads = all.read("Pads6", kind::PAD, Pad::read);
        d.fills = all.read("Fills6", kind::FILL, FillRect::read);
        d.texts = all.read("Texts6", kind::TEXT, |r| Text::read(r, &|i| strings.get(&i).cloned()));
        d.regions = all.read("Regions6", kind::REGION, |r| Region::read(r, true));
        d.shape_regions = all.read("ShapeBasedRegions6", kind::REGION, |r| Region::read(r, false));
        d.bodies = all.read("ComponentBodies6", kind::BODY, Body::read);
        d.damaged = all.damaged;
        Some((d, all.streams.dialect))
    }
}

/// The 3D models in a folder with a list of them and a packed file for each.
pub fn models<'a>(stream: impl Fn(&str) -> Option<&'a [u8]>) -> Vec<(Props, Option<Vec<u8>>)> {
    let mut list = Reader::new(stream("Data").unwrap_or_default());
    let mut all = Vec::new();
    while !list.is_empty() {
        let p = Props::parse(list.part().bytes_left());
        if list.failed {
            break;
        }
        let content = stream(&all.len().to_string()).and_then(inflate);
        all.push((p, content));
    }
    all
}

fn check(
    s: &Streams,
    folder: &'static str,
    read: usize,
    r: &Reader,
    damaged: &mut Vec<(&'static str, usize, usize)>,
) {
    // The parameters of a part count as one there.
    let there = s.count(folder).filter(|_| folder != "PrimitiveParameters").unwrap_or(read);
    if read != there || !r.is_empty() || r.failed {
        damaged.push((folder, read, there));
    }
}

struct Records<'a> {
    streams: Streams<'a>,
    damaged: Vec<(&'static str, usize, usize)>,
}

impl Records<'_> {
    fn read<T>(
        &mut self,
        folder: &'static str,
        kind: u8,
        one: impl Fn(&mut Reader) -> Option<T>,
    ) -> Vec<T> {
        let mut r = self.streams.data(folder);
        let mut out = Vec::new();
        // Records are found by their length, so one that is odd does not hide the others.
        while r.left() >= 4 && r.u8() == kind {
            out.extend(one(&mut r));
        }
        check(&self.streams, folder, out.len(), &r, &mut self.damaged);
        out
    }
}

/// Texts by their number.
pub fn wide_strings(data: &[u8]) -> HashMap<u32, String> {
    let mut r = Reader::new(data);
    let mut out = HashMap::new();
    while r.left() >= 4 {
        let (index, length) = (r.u32(), r.u32());
        let text = wide(r.bytes(length as usize));
        if !r.failed {
            out.insert(index, text);
        }
    }
    out
}

pub fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut r = flate2::read::ZlibDecoder::new(data);
    std::io::Read::read_to_end(&mut r, &mut out).ok()?;
    Some(out)
}
