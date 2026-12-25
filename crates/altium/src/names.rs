//! Names and texts in KiCad's way of writing them.

/// Altium puts a backslash behind each letter that has a bar over it.
pub fn overbars(s: &str) -> String {
    let mut out = String::new();
    let mut barred = String::new();
    let mut letters = s.chars().peekable();
    while let Some(c) = letters.next() {
        if c == '\\' {
            continue;
        }
        if letters.peek() == Some(&'\\') {
            barred.push(c);
            continue;
        }
        if !barred.is_empty() {
            out += &format!("~{{{barred}}}");
            barred.clear();
        }
        out.push(c);
    }
    if !barred.is_empty() {
        out += &format!("~{{{barred}}}");
    }
    out
}

/// The name of a net. A slash would start a new sheet in KiCad's names.
pub fn net(s: &str) -> String {
    let name = if s.contains('\\') { overbars(s) } else { s.to_owned() };
    name.trim().replace('/', "{slash}")
}

/// Text that must not be taken for one with variables.
pub fn plain(s: &str) -> String {
    s.replace("${", "\\${").replace("@{", "\\@{")
}

/// The last part of a path from Windows.
pub fn file_of(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Some names are lists of the numbers of their letters: `103,110,100` is `gnd`.
pub fn numbered_letters(s: &str) -> String {
    let units: Option<Vec<u16>> =
        s.split(',').map(|n| n.trim().parse().ok().filter(|n| *n >= 32)).collect();
    match units {
        Some(u) if !s.is_empty() => String::from_utf16_lossy(&u),
        _ => s.to_owned(),
    }
}

/// Turns Altium's special strings, such as `.Layer_Name`, into variables. `found` is told their
/// names as they are written.
pub fn special_strings(s: &str, in_part: bool, mut found: impl FnMut(&str)) -> String {
    let mut variable = |name: &str| {
        let written = name.trim();
        let name = written.to_uppercase();
        let ours = match name.as_str() {
            "DESIGNATOR" if in_part => "REFERENCE",
            "COMMENT" if in_part => "VALUE",
            "VALUE" if in_part => "ALTIUM_VALUE",
            "LAYER_NAME" => "LAYER",
            "PRINT_DATE" => "CURRENT_DATE",
            "PRINT_TIME" => "CURRENT_TIME_LOCALE",
            "PCB_FILE_NAME" | "PCB_FILE_NAME_NO_PATH" => "FILENAME",
            other => {
                found(written);
                other
            }
        };
        format!("${{{ours}}}")
    };
    if let Some(name) = s.strip_prefix('.')
        && !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '-' | '#'))
    {
        return variable(name);
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("'.") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('\'') else { break };
        out += &plain(&rest[..start]);
        out += &variable(&after[..end]);
        rest = &after[end + 1..];
    }
    out + &plain(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars() {
        assert_eq!(overbars("R\\E\\S\\_N"), "~{RES}_N");
        assert_eq!(overbars("CS\\"), "C~{S}");
        assert_eq!(overbars("A\\B"), "~{A}B");
        assert_eq!(overbars("\\"), "");
        assert_eq!(net("USB_D+/A"), "USB_D+{slash}A");
    }

    #[test]
    fn specials() {
        let mut found = Vec::new();
        let mut f = |s: &str| found.push(s.to_owned());
        assert_eq!(special_strings(".Designator", true, &mut f), "${REFERENCE}");
        assert_eq!(
            special_strings("Rev '.Revision' ${x}", false, &mut f),
            "Rev ${REVISION} \\${x}"
        );
        assert_eq!(special_strings(".5 mm", false, &mut f), "${5 MM}");
        assert_eq!(special_strings("...", false, &mut f), "...");
        assert_eq!(found[0], "Revision");
        assert_eq!(numbered_letters("103,110,100"), "gnd");
        assert_eq!(numbered_letters("GND_1"), "GND_1");
    }
}
