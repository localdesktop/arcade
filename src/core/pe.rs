//! Files of Windows programs.

use std::{fs::File, io, ops::Range, path::Path};

use memchr::memmem;

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn u32_at(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// A file as it is on the disk, as games can be bigger than the memory.
pub fn open(file: &Path) -> io::Result<memmap2::Mmap> {
    unsafe { memmap2::Mmap::map(&File::open(file)?) }
}

/// Where the headers are: the one of the file, the optional one, and those of the sections.
struct Headers {
    file: usize,
    optional: usize,
    sections: Range<usize>,
}

const SECTION: usize = 40;

fn headers(data: &[u8]) -> Option<Headers> {
    let start = u32_at(data, 60)?;
    if data.get(..2)? != b"MZ" || data.get(start..start.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let file = start + 4;
    let optional = file + 20;
    let sections = optional + u16_at(data, file + 16)?;
    let end = sections + SECTION * u16_at(data, file + 2)?;
    (end <= data.len()).then_some(Headers { file, optional, sections: sections..end })
}

/// Cuts off what is only for debuggers, more than half of Wine. It is always at the end.
pub fn strip(data: &mut Vec<u8>) {
    let Some(headers) = headers(data) else { return };
    let mut sections: Vec<_> = headers.sections.clone().step_by(SECTION).collect();
    let all = sections.len();
    // The name of a debug section is too long for its header, which has a / and a number instead.
    while sections.last().is_some_and(|at| data[*at] == b'/') {
        sections.pop();
    }
    if sections.len() == all || sections.iter().any(|at| data[*at] == b'/') {
        return;
    }
    let Some(last) = sections.last() else { return };
    let field = |at: usize| u32_at(data, at).unwrap_or(0);
    let alignment = field(headers.optional + 32).max(1);
    let image = (field(last + 12) + field(last + 8).max(field(last + 16))).next_multiple_of(alignment);
    let end = sections.iter().map(|at| field(at + 20) + field(at + 16)).max().unwrap_or(0);
    if end == 0 || end > data.len() {
        return;
    }
    let count = sections.len() as u16;
    data[headers.file + 2..headers.file + 4].copy_from_slice(&count.to_le_bytes());
    // The symbols, which come after the sections, and their number.
    data[headers.file + 8..headers.file + 16].fill(0);
    data[headers.optional + 56..headers.optional + 60].copy_from_slice(&(image as u32).to_le_bytes());
    data[headers.sections.start + sections.len() * SECTION..headers.sections.end].fill(0);
    data.truncate(end);
}

/// The resources with this type, by the name or number of each.
struct Resources<'a> {
    data: &'a [u8],
    /// Where they start in the file, and in memory.
    start: usize,
    address: usize,
}

const ICON: usize = 3;
const ICON_GROUP: usize = 14;

impl<'a> Resources<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        let headers = headers(data)?;
        // The directories come after more fields in 64-bit programs.
        let directories = headers.optional + if u16_at(data, headers.optional)? == 0x20b { 112 } else { 96 };
        let address = u32_at(data, directories + 16)?;
        let mut sections = headers.sections.step_by(SECTION);
        let start = sections.find_map(|at| {
            let from = u32_at(data, at + 12)?;
            let size = u32_at(data, at + 8)?.max(u32_at(data, at + 16)?);
            (address != 0 && (from..from + size).contains(&address))
                .then_some(address - from + u32_at(data, at + 20)?)
        })?;
        Some(Self { data, start, address })
    }

    /// What is in a folder: the number, or the place of the name, and the place of what is there.
    fn folder(&self, at: usize) -> Vec<(usize, usize)> {
        let at = self.start + at;
        let count = |at| u16_at(self.data, at).unwrap_or(0);
        let entries = (0..count(at + 12) + count(at + 14)).map(|index| at + 16 + index * 8);
        entries
            .filter_map(|at| Some((u32_at(self.data, at)?, u32_at(self.data, at + 4)?)))
            .collect()
    }

    /// The first file in a folder or in those inside of it: there is one for each language.
    fn file(&self, mut at: usize) -> Option<&'a [u8]> {
        for _ in 0..4 {
            if at & FOLDER == 0 {
                let place = u32_at(self.data, self.start + at)?.checked_sub(self.address)?;
                let from = self.start + place;
                let size = u32_at(self.data, self.start + at + 4)?;
                return self.data.get(from..from.checked_add(size)?);
            }
            at = self.folder(at & !FOLDER).first()?.1;
        }
        None
    }

    fn all(&self, kind: usize) -> Vec<(usize, usize)> {
        let found = self.folder(0).into_iter().find(|it| it.0 == kind);
        found.map_or(Vec::new(), |it| self.folder(it.1 & !FOLDER))
    }
}

/// In the place of what is a folder.
const FOLDER: usize = 1 << 31;

/// The icon of a program as an `.ico` file with only its best picture.
pub fn icon(data: &[u8]) -> Option<Vec<u8>> {
    let resources = Resources::new(data)?;
    // Windows shows the first one.
    let group = resources.file(resources.all(ICON_GROUP).first()?.1)?;
    let count = u16_at(group, 4)?;
    let pictures = (0..count).filter_map(|index| group.get(6 + index * 14..20 + index * 14));
    let size = |it: &&[u8]| {
        // 0 stands for 256.
        let width = it[0].wrapping_sub(1) as usize;
        (width, u16_at(it, 6).unwrap_or(0))
    };
    let best = pictures.max_by_key(size)?;
    let number = u16_at(best, 12)?;
    let picture = resources.all(ICON).into_iter().find(|it| it.0 == number)?;
    let picture = resources.file(picture.1)?;
    let mut file = vec![0, 0, 1, 0, 1, 0];
    file.extend(&best[..8]);
    file.extend((picture.len() as u32).to_le_bytes());
    file.extend(22u32.to_le_bytes());
    file.extend(picture);
    Some(file)
}

/// What the program says that it is called.
pub fn product(data: &[u8]) -> Option<String> {
    const VERSION: usize = 16;
    let resources = Resources::new(data)?;
    let version = resources.file(resources.all(VERSION).first()?.1)?;
    let key: Vec<u8> = "ProductName\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let at = memmem::find(version, &key)? + key.len();
    // How long the text is, before the kind of the field and its name. Some count the zero.
    if u16_at(version, (at - key.len()).checked_sub(4)?)? < 2 {
        return None;
    }
    let letters = version[at..].chunks_exact(2).map(|it| u16::from_le_bytes([it[0], it[1]]));
    // Zeros fill up to where the text starts.
    let letters = letters.skip_while(|it| *it == 0).take_while(|it| *it != 0);
    let name = String::from_utf16(&letters.take(64).collect::<Vec<_>>()).ok()?;
    let name = name.trim();
    name.chars().any(char::is_alphanumeric).then(|| name.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Not one that runs here: not of Windows, or for another processor, or a library.
    Other,
    /// Installs by itself with these arguments.
    Installer(&'static [&'static str]),
    /// For the installer of Windows itself.
    Package,
    /// Asks the user while it installs.
    Setup,
    Program,
}

const INNO: &[&str] = &["/VERYSILENT", "/SP-", "/SUPPRESSMSGBOXES", "/NORESTART"];
const NSIS: &[&str] = &["/S"];

pub fn kind(file: &str, data: &[u8]) -> Kind {
    let name = file.rsplit('/').next().unwrap_or(file).to_lowercase();
    if name.ends_with(".msi") && data.starts_with(b"\xd0\xcf\x11\xe0") {
        return Kind::Package;
    }
    let Some(headers) = headers(data) else { return Kind::Other };
    let machine = u16_at(data, headers.file).unwrap_or(0);
    let is_library = u16_at(data, headers.file + 18).unwrap_or(0) & 0x2000 != 0;
    // Such as its Internet Explorer.
    let is_of_wine = data[64..].starts_with(b"Wine builtin DLL");
    if ![0x14c, 0x8664, 0xaa64].contains(&machine) || is_library || is_of_wine {
        return Kind::Other;
    }
    let has = |text: &[u8]| memmem::find(data, text).is_some();
    if has(b"Inno Setup Setup Data") {
        Kind::Installer(INNO)
    } else if has(b"NullsoftInst") {
        Kind::Installer(NSIS)
    } else if ["setup", "install"].iter().any(|it| name.contains(it)) {
        Kind::Setup
    } else {
        Kind::Program
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with these sections, each with one page.
    pub fn file(names: &[&[u8]]) -> Vec<u8> {
        let mut data = vec![0; 0x1000 * (names.len() + 1)];
        data[..2].copy_from_slice(b"MZ");
        data[60] = 64;
        data[64..68].copy_from_slice(b"PE\0\0");
        data[70] = names.len() as u8;
        data[84] = 224;
        data[88 + 32..88 + 36].copy_from_slice(&0x1000u32.to_le_bytes());
        for (index, name) in names.iter().enumerate() {
            let at = 88 + 224 + index * SECTION;
            data[at..at + name.len()].copy_from_slice(name);
            let place = (0x1000 * (index as u32 + 1)).to_le_bytes();
            data[at + 8..at + 12].copy_from_slice(&0x10u32.to_le_bytes());
            data[at + 12..at + 16].copy_from_slice(&place);
            data[at + 16..at + 20].copy_from_slice(&0x1000u32.to_le_bytes());
            data[at + 20..at + 24].copy_from_slice(&place);
        }
        data
    }

    #[test]
    fn strips_debug_sections() {
        let mut data = file(&[b".text", b".reloc", b"/4", b"/19"]);
        data.extend([1; 100]);
        strip(&mut data);
        assert_eq!(data.len(), 0x3000);
        let headers = headers(&data).unwrap();
        assert_eq!(headers.sections.len() / SECTION, 2);
        assert_eq!(u32_at(&data, headers.optional + 56), Some(0x3000));
    }

    #[test]
    fn tells_kinds_apart() {
        let mut game = file(&[b".text"]);
        game[68..70].copy_from_slice(&0x14cu16.to_le_bytes());
        assert_eq!(kind("games/Game.exe", &game), Kind::Program);
        assert_eq!(kind("games/Setup.exe", &game), Kind::Setup);
        assert_eq!(kind("Game.msi", b"\xd0\xcf\x11\xe0"), Kind::Package);
        assert_eq!(kind("Game.msi", &game[..64]), Kind::Other);
        let mut wine = game[..64].to_vec();
        wine[60] = 80;
        wine.extend(b"Wine builtin DLL");
        wine.extend(&game[64..]);
        assert_eq!(kind("iexplore.exe", &wine), Kind::Other);
    }

    #[test]
    fn odd_files_have_no_icon() {
        let mut data = file(&[b".rsrc"]);
        // The resources start at their section, and every field in there points somewhere wrong.
        data[88 + 96 + 16..88 + 96 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        data[0x1000..].fill(0xff);
        assert_eq!(icon(&data), None);
        for end in [0, 2, 64, 70, 90, 200, 330, 0x1008] {
            assert_eq!(icon(&data[..end]), None);
            assert_eq!(product(&data[..end]), None);
        }
    }

    #[test]
    fn leaves_other_files_alone() {
        for data in [vec![], b"MZ".to_vec(), file(&[b".text"]), file(&[b"/4", b".text"])] {
            let mut stripped = data.clone();
            strip(&mut stripped);
            assert_eq!(stripped, data);
        }
    }

    /// Resources with one version, which has this product name.
    fn with_product(name: &str) -> Vec<u8> {
        let mut data = file(&[b".rsrc"]);
        data[88] = 0x0b;
        data[89] = 1;
        data[88 + 96 + 16..88 + 96 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        let mut put = |at: usize, value: u32| data[0x1000 + at..0x1004 + at].copy_from_slice(&value.to_le_bytes());
        // Three folders with one entry each, and then the place and the size.
        for (at, id, to) in [(0, 16, FOLDER as u32 | 24), (24, 1, FOLDER as u32 | 48), (48, 0, 72)] {
            put(at + 12, 1 << 16);
            put(at + 16, id);
            put(at + 20, to);
        }
        put(72, 0x1000 + 100);
        put(76, 200);
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let length = if name.is_empty() { 0 } else { name.len() as u16 + 1 };
        let mut field = [[0, 0], length.to_le_bytes(), [1, 0]].concat();
        field.extend(wide("ProductName\0"));
        field.extend(wide(name));
        field.extend([0; 4]);
        field.extend(wide("\u{2c}\u{4}\u{1}ProductVersion\0"));
        data[0x1000 + 100..0x1000 + 100 + field.len()].copy_from_slice(&field);
        data
    }

    #[test]
    fn reads_the_product() {
        assert_eq!(product(&with_product("My Game")).as_deref(), Some("My Game"));
        assert_eq!(product(&with_product("")), None);
    }
}
