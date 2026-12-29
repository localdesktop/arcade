//! Shortcuts of Windows (`.lnk`), which installers leave to what is worth starting.

#[derive(Debug, PartialEq)]
pub struct Shortcut {
    /// As `C:\...`.
    pub program: String,
    pub arguments: String,
}

fn number(data: &[u8], at: usize, size: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(size)?)?;
    Some(bytes.iter().rev().fold(0, |all, it| all << 8 | *it as usize))
}

/// Of code page 1252, in which Wine writes paths. What it doesn't have is a `?` there.
fn letter(byte: u8) -> char {
    const REST: &str = "€?‚ƒ„…†‡ˆ‰Š‹Œ?Ž??‘’“”•–—˜™š›œ?žŸ";
    match byte {
        0x80..=0x9f => REST.chars().nth(byte as usize - 0x80).unwrap_or('?'),
        _ => byte as char,
    }
}

/// The arguments one by one, as Windows programs do it: quotes keep blanks, and a backslash is
/// only special before a quote.
pub fn split(arguments: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut now = None;
    let mut is_quoted = false;
    let mut slashes = 0;
    for letter in arguments.chars() {
        if letter == '\\' {
            slashes += 1;
            continue;
        }
        let is_quote = letter == '"';
        let kept = if is_quote { slashes / 2 } else { slashes };
        if kept > 0 {
            now.get_or_insert_with(String::new).extend(std::iter::repeat_n('\\', kept));
        }
        let is_plain = std::mem::take(&mut slashes) % 2 == 1;
        if is_quote && !is_plain {
            is_quoted = !is_quoted;
            now.get_or_insert_with(String::new);
        } else if letter.is_whitespace() && !is_quoted {
            all.extend(now.take());
        } else {
            now.get_or_insert_with(String::new).push(letter);
        }
    }
    if slashes > 0 {
        now.get_or_insert_with(String::new).extend(std::iter::repeat_n('\\', slashes));
    }
    all.extend(now);
    all
}

pub fn read(data: &[u8]) -> Option<Shortcut> {
    const HAS_ITEMS: usize = 1;
    const HAS_PLACE: usize = 2;
    const HAS_ARGUMENTS: usize = 1 << 5;
    const IS_UNICODE: usize = 1 << 7;
    if number(data, 0, 4)? != 0x4c {
        return None;
    }
    let flags = number(data, 20, 4)?;
    let mut at = 0x4c;
    if flags & HAS_ITEMS != 0 {
        at += 2 + number(data, at, 2)?;
    }
    if flags & HAS_PLACE == 0 {
        return None;
    }
    let place = data.get(at..at.checked_add(number(data, at, 4)?)?)?;
    let from = number(place, 16, 4)?;
    let text = place.get(from..)?.split(|it| *it == 0).next()?;
    let program: String = text.iter().map(|it| letter(*it)).collect();
    if from == 0 || program.is_empty() {
        return None;
    }
    at += place.len();
    let mut arguments = String::new();
    // The description, the relative path and the folder come first.
    for flag in [1 << 2, 1 << 3, 1 << 4, HAS_ARGUMENTS] {
        if flags & flag == 0 {
            continue;
        }
        let width = if flags & IS_UNICODE != 0 { 2 } else { 1 };
        let length = number(data, at, 2)? * width;
        let text = data.get(at + 2..at + 2 + length)?;
        if flag == HAS_ARGUMENTS {
            let letters = text.chunks_exact(width).map(|it| number(it, 0, width).unwrap_or(0) as u16);
            let letters: Vec<_> = letters.take_while(|it| *it != 0).collect();
            arguments = String::from_utf16_lossy(&letters);
        }
        at += 2 + length;
    }
    Some(Shortcut { program, arguments })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut() -> Vec<u8> {
        let mut data = vec![0; 0x4c];
        data[0] = 0x4c;
        data[20] = 0b1011_0011;
        data.extend([3, 0, 1, 2, 3]);
        let program = b"C:\\Game\\game.exe\0";
        data.extend((28 + program.len() as u32).to_le_bytes());
        data.extend([28, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 28, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        data.extend(program);
        for text in ["C:\\Game", "-window\0"] {
            data.extend((text.len() as u16).to_le_bytes());
            data.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        }
        data
    }

    #[test]
    fn reads_a_shortcut() {
        let (program, arguments) = ("C:\\Game\\game.exe".into(), "-window".into());
        assert_eq!(read(&shortcut()), Some(Shortcut { program, arguments }));
    }

    #[test]
    fn splits_arguments() {
        let split = |it: &str| split(it).join("|");
        assert_eq!(split(r#"-conf "..\my game.conf"  -exit"#), r"-conf|..\my game.conf|-exit");
        assert_eq!(split(r#""C:\a b\\" \"x\" """#), r#"C:\a b\|"x"|"#);
        assert_eq!(split(r"C:\Game\ "), r"C:\Game\");
        assert_eq!(split(""), "");
    }

    #[test]
    fn reads_accents() {
        assert_eq!([0xe9, 0x92, 0x9f, b'A'].map(letter), ['é', '’', 'Ÿ', 'A']);
    }

    #[test]
    fn survives_cut_files() {
        let data = shortcut();
        for end in 0..data.len() {
            read(&data[..end]);
        }
    }
}
