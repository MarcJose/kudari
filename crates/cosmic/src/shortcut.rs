// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The shortcut that works from anywhere. COSMIC takes none from programs, but reads those of the
//! user from a file, which its settings write as well, and follows each change of it. Kudari has a
//! line there that starts it again. Everything else in the file stays as it is, and a file that
//! Kudari does not understand stays whole.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kudari_core::input::{Key, Modifiers};
use kudari_core::shortcuts;
use xkeysym::Keysym;

const FOLDER: &str = "cosmic/com.system76.CosmicSettings.Shortcuts/v1";

/// The files with the shortcuts, and the command that starts Kudari.
pub struct Keys {
    custom: PathBuf,
    /// Those that COSMIC brings, of which it reads the first.
    defaults: Vec<PathBuf>,
    command: String,
}

/// One of `name: value` in a list of them.
struct Pair<'a> {
    name: &'a str,
    value: &'a str,
    /// Where it is in the text, without the comma.
    place: Range<usize>,
    /// Where the comma after it ends, if it has one.
    comma: Option<usize>,
}

/// The length of what `text` starts with: a comment, a string or a character.
fn lexeme(text: &str) -> Option<usize> {
    if text.starts_with("//") {
        return Some(text.find('\n').unwrap_or(text.len()));
    }
    if text.starts_with("/*") {
        let (mut depth, mut at) = (0_usize, 0);
        loop {
            let rest = text.get(at..)?;
            if rest.starts_with("/*") {
                (depth, at) = (depth + 1, at + 2);
            } else if rest.starts_with("*/") {
                (depth, at) = (depth - 1, at + 2);
                if depth == 0 {
                    return Some(at);
                }
            } else {
                at += rest.chars().next()?.len_utf8();
            }
        }
    }
    if let Some(raw) = text.strip_prefix('r') {
        let marks = raw.len() - raw.trim_start_matches('#').len();
        if let Some(inside) = raw.get(marks..)?.strip_prefix('"') {
            let end = format!("\"{}", "#".repeat(marks));
            return Some(2 + marks + inside.find(&end)? + end.len());
        }
    }
    let first = text.chars().next()?;
    if first != '"' {
        return Some(first.len_utf8());
    }
    let mut escaped = true;
    for (at, character) in text.char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// The start of the next thing that is neither space nor a comment.
fn solid(text: &str, mut at: usize) -> Option<usize> {
    loop {
        let rest = text.get(at..)?;
        let space = rest.len() - rest.trim_start().len();
        if space > 0 {
            at += space;
        } else if rest.starts_with("//") || rest.starts_with("/*") {
            at += lexeme(rest)?;
        } else {
            return Some(at);
        }
    }
}

/// The pairs between two brackets around all of `text`, with the place of the last bracket.
fn pairs(text: &str, open: char, close: char) -> Option<(Vec<Pair<'_>>, usize)> {
    let start = solid(text, 0)?;
    text.get(start..)?.strip_prefix(open)?;
    let mut at = solid(text, start + 1)?;
    let mut pairs = Vec::new();
    while !text.get(at..)?.starts_with(close) {
        let (first, colon) = (at, until(text, at, &[':'])?);
        let end = until(text, colon + 1, &[',', close])?;
        let start = solid(text, colon + 1)?;
        let last = last(text, start, end)?;
        let comma = text.get(end..)?.starts_with(',').then_some(end + 1);
        pairs.push(Pair {
            name: text.get(first..colon)?.trim(),
            value: text.get(start..last)?,
            place: first..last,
            comma,
        });
        at = solid(text, comma.unwrap_or(end))?;
    }
    (solid(text, at + close.len_utf8())? == text.len()).then_some((pairs, at))
}

/// Where a value ends that starts at `at`, without the space and the comments before `end`.
fn last(text: &str, mut at: usize, end: usize) -> Option<usize> {
    let mut last = at;
    while at < end {
        last = at + lexeme(text.get(at..)?)?;
        at = solid(text, last)?;
    }
    Some(last)
}

/// Where one of `ends` comes first, outside of brackets and strings.
fn until(text: &str, mut at: usize, ends: &[char]) -> Option<usize> {
    let mut depth = 0_usize;
    loop {
        let rest = text.get(at..)?;
        let next = rest.chars().next()?;
        if depth == 0 && ends.contains(&next) {
            return Some(at);
        }
        match next {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        at += lexeme(rest)?;
    }
}

/// What a string holds, unless it has rare escapes.
fn unquoted(text: &str) -> Option<String> {
    let inside = text.strip_prefix('"')?.strip_suffix('"')?;
    let mut plain = String::new();
    let mut characters = inside.chars();
    while let Some(character) = characters.next() {
        plain.push(match character {
            '\\' => characters.next().filter(|next| matches!(next, '"' | '\\'))?,
            other => other,
        });
    }
    Some(plain)
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The keys of an entry, if Kudari knows them.
fn binding(text: &str) -> Option<(Modifiers, Key)> {
    let (fields, _) = pairs(text, '(', ')')?;
    let field = |name: &str| fields.iter().find(|field| field.name == name).map(|field| field.value);
    let held = field("modifiers")?.strip_prefix('[')?.strip_suffix(']')?;
    let names = held.split(',').map(str::trim).filter(|name| !name.is_empty());
    let held = names.into_iter().try_fold(Modifiers::NONE, |all, name| {
        let (_, modifier) = MODIFIERS.iter().find(|(known, _)| *known == name)?;
        Some(all | *modifier)
    })?;
    Some((held, key(&unquoted(field("key")?)?)?))
}

const MODIFIERS: [(&str, Modifiers); 4] = [
    ("Super", Modifiers::META),
    ("Ctrl", Modifiers::CONTROL),
    ("Alt", Modifiers::ALT),
    ("Shift", Modifiers::SHIFT),
];

/// The keys without a character, by the names that COSMIC has for them.
const NAMED: [(&str, Key); 14] = [
    ("Tab", Key::Tab),
    ("Insert", Key::Insert),
    ("Delete", Key::Delete),
    ("Left", Key::Left),
    ("Right", Key::Right),
    ("Up", Key::Up),
    ("Down", Key::Down),
    ("Home", Key::Home),
    ("End", Key::End),
    ("Page_Up", Key::PageUp),
    ("Page_Down", Key::PageDown),
    ("Return", Key::Return),
    ("Escape", Key::Escape),
    ("BackSpace", Key::Backspace),
];

/// The name of a key with a character, such as `y` or `comma`.
fn name_of(character: char) -> String {
    let mut small = character.to_lowercase();
    let small = small.next().filter(|_| small.next().is_none()).unwrap_or(character);
    let name = Keysym::from_char(small)
        .name()
        .and_then(|name| name.strip_prefix("XK_"));
    name.map_or_else(|| format!("U{:04X}", u32::from(small)), str::to_owned)
}

fn name(key: Key) -> Option<String> {
    match key {
        Key::Character(character) => Some(name_of(character)),
        Key::Function(number) => Some(format!("F{number}")),
        key => NAMED
            .iter()
            .find(|(_, known)| *known == key)
            .map(|(name, _)| (*name).to_owned()),
    }
}

fn key(name: &str) -> Option<Key> {
    if let Some((_, key)) = NAMED.iter().find(|(known, _)| *known == name) {
        return Some(*key);
    }
    let number = name.strip_prefix('F').and_then(|number| number.parse().ok());
    if let Some(number) = number.filter(|number| (1..=35).contains(number)) {
        return Some(Key::Function(number));
    }
    let code = name.strip_prefix('U').filter(|code| code.len() >= 4);
    let code = code
        .and_then(|code| u32::from_str_radix(code, 16).ok())
        .and_then(char::from_u32);
    // The letters and signs that keyboards of Europe have on a key.
    let character = code.or_else(|| (' '..='\u{24f}').find(|character| name_of(*character) == name))?;
    let mut large = character.to_uppercase();
    Some(Key::Character(
        large.next().filter(|_| large.next().is_none()).unwrap_or(character),
    ))
}

/// Whether COSMIC can take these keys from every window, and typing still works.
pub fn supports(sequence: &str) -> bool {
    shortcuts::parse(sequence).is_some_and(|(held, key)| {
        let works = held.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
        name(key).is_some() && (works || matches!(key, Key::Function(_)))
    })
}

impl Keys {
    /// In the folder for the settings of the user, with those for the data of programs.
    pub fn new(config: &Path, data: &[PathBuf], command: String) -> Self {
        let folder = config.join(FOLDER);
        let system = data.iter().map(|data| data.join(FOLDER).join("defaults"));
        Self {
            custom: folder.join("custom"),
            defaults: std::iter::once(folder.join("defaults")).chain(system).collect(),
            command,
        }
    }

    /// Whether an entry starts Kudari, be it written by Kudari or by the user.
    fn is_own(&self, action: &str) -> bool {
        let command = action.strip_prefix("Spawn").map(str::trim);
        let command = command.and_then(|it| it.strip_prefix('(')?.strip_suffix(')'));
        let Some(command) = command.and_then(|command| unquoted(command.trim())) else {
            return false;
        };
        let program = |command: &str| {
            Path::new(command.trim().trim_matches('\''))
                .file_name()
                .map(ToOwned::to_owned)
        };
        command == self.command || program(&command) == program(&self.command)
    }

    /// The shortcut of Kudari, as its settings write it.
    pub fn toggle(&self) -> Option<String> {
        let text = std::fs::read_to_string(&self.custom).ok()?;
        let (entries, _) = pairs(&text, '{', '}')?;
        let mut own = entries.iter().filter(|entry| self.is_own(entry.value));
        own.find_map(|entry| {
            let (held, key) = binding(entry.name)?;
            shortcuts::sequence(held, key)
        })
    }

    /// Gives Kudari this shortcut, or none. False if COSMIC or another program has it already, or
    /// if the file cannot change.
    pub fn set_toggle(&self, sequence: &str) -> bool {
        let wanted = shortcuts::parse(sequence);
        if wanted.is_none() && !sequence.is_empty() {
            return false;
        }
        self.write(wanted).unwrap_or_else(|error| {
            eprintln!("kudari: the shortcut could not be changed: {error}");
            false
        })
    }

    fn write(&self, wanted: Option<(Modifiers, Key)>) -> io::Result<bool> {
        let text = match std::fs::read_to_string(&self.custom) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => "{\n}\n".to_owned(),
            text => text?,
        };
        let odd = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is not clear", self.custom.display()),
            )
        };
        let (entries, end) = pairs(&text, '{', '}').ok_or_else(odd)?;
        if wanted.is_some_and(|wanted| self.is_taken(&entries, wanted)) {
            return Ok(false);
        }
        let line = wanted.and_then(|(held, key)| self.line(held, key));
        let new = self.changed(&text, &entries, end, line.as_deref()).ok_or_else(odd)?;
        if new != text {
            replace(&self.custom, &new)?;
        }
        Ok(true)
    }

    /// Whether these keys do something else. An entry of the user stands above one of COSMIC.
    fn is_taken(&self, entries: &[Pair], wanted: (Modifiers, Key)) -> bool {
        let same = |entry: &&Pair| binding(entry.name) == Some(wanted);
        if let Some(entry) = entries.iter().rev().find(same) {
            return entry.value != "Disable" && !self.is_own(entry.value);
        }
        let defaults = self.defaults.iter().find_map(|file| std::fs::read_to_string(file).ok());
        let defaults = defaults.as_deref().and_then(|text| pairs(text, '{', '}'));
        defaults.is_some_and(|(entries, _)| entries.iter().any(|entry| same(&entry)))
    }

    fn line(&self, held: Modifiers, key: Key) -> Option<String> {
        let held = MODIFIERS.iter().filter(|(_, modifier)| held.contains(*modifier));
        let held: Vec<_> = held.map(|(name, _)| *name).collect();
        Some(format!(
            "(modifiers: [{}], key: {}, description: Some(\"Kudari\")): Spawn({})",
            held.join(", "),
            quoted(&name(key)?),
            quoted(&self.command)
        ))
    }

    /// The text with `line` as the only entry of Kudari, or without one.
    fn changed(&self, text: &str, entries: &[Pair], end: usize, line: Option<&str>) -> Option<String> {
        let mut own: Vec<_> = entries.iter().filter(|entry| self.is_own(entry.value)).collect();
        let kept = line.is_some().then(|| own.first().copied()).flatten();
        own.retain(|entry| kept.is_none_or(|kept| kept.place != entry.place));
        // From the end on, so that the places before stay right.
        let mut changes: Vec<(Range<usize>, String)> =
            own.iter().map(|entry| (whole(text, entry), String::new())).collect();
        match (line, kept, entries.last()) {
            (Some(line), Some(kept), _) => changes.push((kept.place.clone(), line.to_owned())),
            (Some(line), None, Some(last)) => {
                let (at, comma) = last.comma.map_or((last.place.end, ","), |at| (at, ""));
                changes.push((at..at, format!("{comma}\n    {line},")));
            }
            (Some(line), None, None) => {
                let space = if text.get(..end)?.ends_with('\n') { "" } else { "\n" };
                changes.push((end..end, format!("{space}    {line},\n")));
            }
            (None, ..) => {}
        }
        changes.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
        let mut new = text.to_owned();
        for (place, with) in changes {
            new.replace_range(place, &with);
        }
        // What COSMIC could no longer read would switch off all shortcuts of the user.
        pairs(&new, '{', '}').is_some().then_some(new)
    }
}

/// The place of an entry with its comma, and with its line where nothing else is on it.
fn whole(text: &str, entry: &Pair) -> Range<usize> {
    let (mut start, mut end) = (entry.place.start, entry.comma.unwrap_or(entry.place.end));
    let before = text.get(..start).unwrap_or_default();
    let after = text.get(end..).unwrap_or_default();
    let indent = before.len() - before.trim_end_matches([' ', '\t']).len();
    let rest = after.len() - after.trim_start_matches([' ', '\t']).len();
    if before.trim_end_matches([' ', '\t']).ends_with('\n') && after.get(rest..).is_some_and(|it| it.starts_with('\n'))
    {
        start -= indent;
        end += rest + 1;
    }
    start..end
}

/// Writes the file whole or not at all, where a link leads if it is one.
fn replace(file: &Path, text: &str) -> io::Result<()> {
    let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
    let folder = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let new = folder.join(format!(".kudari-{}", std::process::id()));
    let done = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file));
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = Self(std::env::temp_dir().join(format!("kudari-keys-{}-{name}", std::process::id())));
            std::fs::create_dir_all(folder.0.join("config").join(FOLDER)).unwrap();
            std::fs::create_dir_all(folder.0.join("data").join(FOLDER)).unwrap();
            folder
        }

        fn keys(&self) -> Keys {
            Keys::new(&self.0.join("config"), &[self.0.join("data")], "kudari".into())
        }

        fn custom(&self) -> PathBuf {
            self.0.join("config").join(FOLDER).join("custom")
        }

        fn text(&self) -> String {
            std::fs::read_to_string(self.custom()).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const LINE: &str = r#"(modifiers: [], key: "F12", description: Some("Kudari")): Spawn("kudari")"#;

    #[test]
    fn the_first_shortcut_makes_the_file() {
        let folder = Folder::new("first");
        let keys = folder.keys();
        assert_eq!(keys.toggle(), None);
        assert!(keys.set_toggle(""), "nothing to take away");
        assert!(!folder.custom().exists());
        assert!(keys.set_toggle("F12"));
        assert_eq!(folder.text(), format!("{{\n    {LINE},\n}}\n"));
        assert_eq!(keys.toggle().as_deref(), Some("F12"));
        assert!(keys.set_toggle("Ctrl+Shift+Y"));
        assert_eq!(keys.toggle().as_deref(), Some("Ctrl+Shift+Y"));
        assert!(keys.set_toggle(""));
        assert_eq!(folder.text(), "{\n}\n");
    }

    #[test]
    fn everything_else_in_the_file_stays() {
        let folder = Folder::new("rest");
        let keys = folder.keys();
        let others = "// mine: {\n{\n    (modifiers: [Super], key: \"e\"): Spawn(\"sh -c \\\"a, b: }\\\"\"), /* a, /* b */ } : */\n    (modifiers: [Super], key: \"q\"): Disable";
        for end in ["\n}\n", ",\n}\n", ",}", " // last, }\n}"] {
            let before = format!("{others}{end}");
            std::fs::write(folder.custom(), &before).unwrap();
            assert!(keys.set_toggle("F12"), "{before}");
            let with = folder.text();
            assert!(with.starts_with(others) && with.contains(LINE), "{with}");
            assert_eq!(keys.toggle().as_deref(), Some("F12"), "{with}");
            assert_eq!(pairs(&with, '{', '}').unwrap().0.len(), 3, "{with}");
            assert!(keys.set_toggle(""));
            // At most the comma after the last one and space are new.
            let after = folder.text();
            assert!(after.starts_with(others), "{after}");
            let bare = |text: &str| text.replace(|it: char| it == ',' || it.is_whitespace(), "");
            assert_eq!(bare(&after), bare(&before));
        }
    }

    #[test]
    fn an_entry_of_the_user_for_kudari_is_the_one_that_changes() {
        let folder = Folder::new("own");
        let keys = folder.keys();
        let text = "{\n    (modifiers: [Super], key: \"grave\"): Spawn(\"/usr/bin/kudari\"),\n    (modifiers: [], key: \"F9\"): Spawn(\"kudari mcp\"),\n    (modifiers: [], key: \"F8\"): Spawn(\"kudari\"),\n}\n";
        std::fs::write(folder.custom(), text).unwrap();
        assert_eq!(keys.toggle().as_deref(), Some("Meta+`"));
        assert!(keys.set_toggle("F12"));
        let other = "(modifiers: [], key: \"F9\"): Spawn(\"kudari mcp\")";
        assert_eq!(
            folder.text(),
            format!("{{\n    {LINE},\n    {other},\n}}\n"),
            "one is enough"
        );
        assert!(!keys.set_toggle("F9"), "that does something else");
        // What the user wrote beside it stays.
        std::fs::write(
            folder.custom(),
            "{ (modifiers: [], key: \"F8\"): Spawn(\"kudari\") /* mine */ }",
        )
        .unwrap();
        assert!(keys.set_toggle("F12"));
        assert_eq!(folder.text(), format!("{{ {LINE} /* mine */ }}"));
    }

    #[test]
    fn a_file_that_is_not_clear_stays_whole() {
        let folder = Folder::new("odd");
        let keys = folder.keys();
        for text in [
            "",
            "{",
            "[]",
            "{ a: \"b }",
            "{ a: b } c",
            "{ a b }",
            "{ a: ) }",
            "/* {}",
        ] {
            std::fs::write(folder.custom(), text).unwrap();
            assert!(!keys.set_toggle("F12"), "{text}");
            assert_eq!(folder.text(), text);
            assert_eq!(keys.toggle(), None);
        }
    }

    #[test]
    fn a_shortcut_of_cosmic_is_not_free_unless_the_user_gave_it_up() {
        let folder = Folder::new("taken");
        let keys = folder.keys();
        let defaults =
            "{\n    (modifiers: [Super], key: \"q\"): Close,\n    (modifiers: [Super]): System(Launcher),\n}";
        std::fs::write(folder.0.join("data").join(FOLDER).join("defaults"), defaults).unwrap();
        assert!(!keys.set_toggle("Meta+Q"));
        assert!(!folder.custom().exists());
        std::fs::write(folder.custom(), "{ (modifiers: [Super], key: \"q\"): Disable }").unwrap();
        assert!(keys.set_toggle("Meta+Q"));
        assert!(keys.set_toggle("Meta+W"));
    }

    #[test]
    fn a_link_to_the_file_stays_one() {
        let folder = Folder::new("link");
        let real = folder.0.join("dotfile");
        std::fs::write(&real, "{}").unwrap();
        std::os::unix::fs::symlink(&real, folder.custom()).unwrap();
        assert!(folder.keys().set_toggle("F12"));
        assert!(folder.custom().is_symlink());
        assert!(std::fs::read_to_string(real).unwrap().contains(LINE));
    }

    #[test]
    fn keys_have_the_names_of_cosmic() {
        let names = [
            ("Ctrl+Y", "y"),
            ("Ctrl+,", "comma"),
            ("Ctrl+`", "grave"),
            ("Ctrl+Ä", "adiaeresis"),
            ("Ctrl+Space", "space"),
            ("Ctrl+PgUp", "Page_Up"),
            ("F35", "F35"),
            ("Ctrl+F", "f"),
            ("Ctrl+U", "u"),
        ];
        for (sequence, cosmic) in names {
            let (held, pressed) = shortcuts::parse(sequence).unwrap();
            assert_eq!(name(pressed).as_deref(), Some(cosmic));
            assert_eq!(
                shortcuts::sequence(held, key(cosmic).unwrap()).as_deref(),
                Some(sequence)
            );
        }
        assert_eq!(key("U00E4"), Some(Key::Character('Ä')));
        assert_eq!(key("XF86AudioPlay"), None);
    }

    #[test]
    fn a_shortcut_from_anywhere_leaves_typing_alone() {
        for sequence in ["F12", "Ctrl+Y", "Meta+`", "Alt+Space"] {
            assert!(supports(sequence), "{sequence}");
        }
        for sequence in ["A", "Shift+A", "Return", "Shift+Tab", ""] {
            assert!(!supports(sequence), "{sequence}");
        }
    }
}
