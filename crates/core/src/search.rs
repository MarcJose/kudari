// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search of the settings, over the pages that [`crate::pages`] describes. It is the same
//! on every desktop: a front end shows its field and what the search finds.
//!
//! Upper and lower case, accents and the order of the words make no difference, and a word
//! with a typing error still finds its setting. The English texts count in every language, as
//! guides often name a setting in English.

use std::cell::OnceCell;

use serde_json::{Value, json};

use crate::actions::DEFAULT_SHORTCUTS;
use crate::i18n::{in_english, tr_plain};
use crate::menus::action_text;
use crate::pages::{self, Choice, Control, Note, Page, Row, Surroundings};
use crate::services::{Feature, Services};

/// The id of the page with the shortcuts, where the desktop has no dialog for them.
pub const SHORTCUTS: &str = "shortcuts";

/// How much less a match counts than one in the name of the setting. The steps are wider than
/// those of [`closeness`], so that the place decides first.
const IN_CHOICE: u32 = 10;
const IN_DESCRIPTION: u32 = 20;
const IN_HEADING: u32 = 30;

/// Something the search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The page it is on: one of [`pages::IDS`], or [`SHORTCUTS`].
    pub page: &'static str,
    /// The key of the row, the action of a shortcut, `group-` with the number of a group on
    /// its page, or nothing for the page itself.
    pub key: String,
    pub label: String,
    /// The page and the group it is in, or nothing for a page.
    pub place: String,
}

impl Hit {
    fn to_json(&self) -> Value {
        json!({"page": self.page, "key": self.key, "label": self.label, "place": self.place})
    }
}

/// What the settings have for `query`, the best match first, as a JSON list of [`Hit`].
#[must_use]
pub fn settings_json(query: &str, around: &dyn Surroundings) -> String {
    let hits = settings(query, around).iter().map(Hit::to_json).collect();
    Value::Array(hits).to_string()
}

/// What the settings have for `query`, the best match first.
#[must_use]
pub fn settings(query: &str, around: &dyn Surroundings) -> Vec<Hit> {
    let query = words(query);
    if query.is_empty() {
        return Vec::new();
    }
    find(&entries(around), &query)
}

/// What `entries` have for the words of `query`, the best match first.
fn find(entries: &[Entry], query: &[Word]) -> Vec<Hit> {
    // A word that is in the settings as it was typed is no typing error: allowing one there
    // would only add what nobody looks for. Unless nothing has all the words that way.
    let typos: Vec<bool> = query
        .iter()
        .map(|word| !entries.iter().any(|entry| entry.has(word)))
        .collect();
    let hits = ranked(entries, query, &typos);
    if hits.is_empty() && typos.contains(&false) {
        return ranked(entries, query, &vec![true; query.len()]);
    }
    hits
}

fn ranked(entries: &[Entry], query: &[Word], typos: &[bool]) -> Vec<Hit> {
    let mut found: Vec<(u32, &Hit)> = entries
        .iter()
        .filter_map(|entry| Some((entry.rank(query, typos)?, &entry.hit)))
        .collect();
    // Of what matches as well, a short name says more. The rest stays in the order of the pages.
    found.sort_by_key(|(rank, hit)| (*rank, words(&hit.label).len()));
    found.into_iter().map(|(_, hit)| hit.clone()).collect()
}

/// A word without case and accents.
type Word = Vec<char>;

/// A text to search in, and how much less a match in it counts.
struct Text {
    place: u32,
    words: Vec<Word>,
}

struct Entry {
    hit: Hit,
    /// What is said about it, of which at least one word has to match.
    own: Vec<Text>,
    /// The headings above it, for the other words.
    headings: Vec<Text>,
}

impl Entry {
    fn new(hit: Hit) -> Self {
        Self {
            hit,
            own: Vec::new(),
            headings: Vec::new(),
        }
    }

    fn own(mut self, place: u32, text: &str) -> Self {
        self.own.push(Text {
            place,
            words: words(text),
        });
        self
    }

    fn heading(mut self, text: &str) -> Self {
        self.headings.push(Text {
            place: IN_HEADING,
            words: words(text),
        });
        self
    }

    /// Whether a text of it has `word` as it was typed.
    fn has(&self, word: &Word) -> bool {
        best(&self.own, word, false)
            .or_else(|| best(&self.headings, word, false))
            .is_some()
    }

    /// How well all words of `query` match, with 0 as the best, or nothing if one does not.
    fn rank(&self, query: &[Word], typos: &[bool]) -> Option<u32> {
        let mut sum = 0;
        let mut own_word = false;
        for (word, typos) in query.iter().zip(typos) {
            let own = best(&self.own, word, *typos);
            own_word |= own.is_some();
            sum += own.into_iter().chain(best(&self.headings, word, *typos)).min()?;
        }
        own_word.then_some(sum)
    }
}

fn best(texts: &[Text], word: &Word, typos: bool) -> Option<u32> {
    texts
        .iter()
        .filter_map(|text| Some(text.place + in_text(&text.words, word, typos)?))
        .min()
}

/// How close the closest word of a text is. Two words that follow each other count as one as
/// well, so that `tabbar` finds "tab bar".
fn in_text(text: &[Word], word: &Word, typos: bool) -> Option<u32> {
    let single = text.iter().filter_map(|known| closeness(word, known, typos)).min();
    let pair = text
        .iter()
        .zip(text.iter().skip(1))
        .filter(|(first, _)| word.len() > first.len())
        .filter_map(|(first, second)| from_start(word, &[first.as_slice(), second].concat(), typos))
        .min();
    single.into_iter().chain(pair).min()
}

/// How close `word` is to a `known` one: 0 for the same, or nothing if it is another.
fn closeness(word: &[char], known: &[char], typos: bool) -> Option<u32> {
    from_start(word, known, typos).or_else(|| {
        // Within a word as well, as languages such as German put words together.
        if word.len() >= 3 && known.windows(word.len()).any(|part| part == word) {
            return Some(2);
        }
        (typos && word.len() >= 6 && errors(word, known, true) <= 1).then_some(6)
    })
}

/// As [`closeness`], for a `known` word that begins with `word`.
fn from_start(word: &[char], known: &[char], typos: bool) -> Option<u32> {
    if known.starts_with(word) {
        return Some(u32::from(known.len() > word.len()));
    }
    // A short word with an error in it is a different word.
    let allowed = match word.len() {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    let errors = if typos { errors(word, known, false) } else { u32::MAX };
    (errors <= allowed).then(|| 3 + errors)
}

/// The least number of typing errors between `word` and the start of `known`, or any part of it
/// with `anywhere`. An error is a wrong, missing or additional letter, or two letters in the
/// wrong order.
fn errors(word: &[char], known: &[char], anywhere: bool) -> u32 {
    // One row for each letter of the word, with the errors up to each letter of the known one.
    let mut before: Vec<u32> = Vec::new();
    let mut last: Vec<u32> = (0..)
        .take(known.len() + 1)
        .map(|at| if anywhere { 0 } else { at })
        .collect();
    let mut letter_before = None;
    for letter in word {
        let mut left = last.first().map_or(0, |first| first + 1);
        let mut current = vec![left];
        let mut other_before = None;
        // Two rows up and two letters back, for two letters in the wrong order.
        let swapped = std::iter::once(None)
            .chain(before.iter().map(Some))
            .chain(std::iter::repeat(None));
        for ((other, above), swapped) in known.iter().zip(last.windows(2)).zip(swapped) {
            let &[diagonal, up] = above else { continue };
            let mut least = (diagonal + u32::from(letter != other)).min(up + 1).min(left + 1);
            if let Some(errors) = swapped
                && letter_before == Some(other)
                && other_before == Some(letter)
            {
                least = least.min(errors + 1);
            }
            current.push(least);
            left = least;
            other_before = Some(other);
        }
        letter_before = Some(letter);
        before = std::mem::replace(&mut last, current);
    }
    last.into_iter().min().unwrap_or(u32::MAX)
}

/// The words of a text without case and accents.
fn words(text: &str) -> Vec<Word> {
    let mut words = vec![Word::new()];
    for letter in text.chars().flat_map(char::to_lowercase) {
        // Accents on their own belong to the letter before them.
        if ('\u{300}'..='\u{36f}').contains(&letter) {
            continue;
        }
        if !letter.is_alphanumeric() {
            words.push(Word::new());
        } else if let Some(word) = words.last_mut() {
            match plain(letter) {
                Some(plain) => word.extend(plain.chars()),
                None => word.push(letter),
            }
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// The letters of a text as the search compares them, for the test of all languages.
#[doc(hidden)]
#[must_use]
pub fn plain_letters(text: &str) -> Vec<char> {
    words(text).concat()
}

/// What stands for a small letter with an accent of the languages of Kudari, as one without
/// such a key on the keyboard types it.
fn plain(letter: char) -> Option<&'static str> {
    Some(match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ċ' | 'č' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
        'ğ' | 'ġ' | 'ģ' => "g",
        'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => "i",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ř' => "r",
        'ś' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ά' => "α",
        'έ' => "ε",
        'ή' => "η",
        'ί' | 'ϊ' | 'ΐ' => "ι",
        'ό' => "ο",
        'ύ' | 'ϋ' | 'ΰ' => "υ",
        'ώ' => "ω",
        'ς' => "σ",
        'й' | 'ѝ' => "и",
        _ => return None,
    })
}

/// The surroundings without the fonts, whose names would find the same setting each, and with
/// the themes read only once.
struct Searched<'a> {
    around: &'a dyn Surroundings,
    themes: OnceCell<Vec<Choice>>,
}

impl Surroundings for Searched<'_> {
    fn services(&self) -> &dyn Services {
        self.around.services()
    }

    fn fonts(&self) -> Vec<String> {
        Vec::new()
    }

    fn themes(&self) -> Vec<Choice> {
        self.themes.get_or_init(|| self.around.themes()).clone()
    }

    fn shortcuts_text(&self) -> String {
        self.around.shortcuts_text()
    }

    fn can_import(&self) -> bool {
        self.around.can_import()
    }
}

/// All that can be found: the pages before what is on them.
fn entries(around: &dyn Surroundings) -> Vec<Entry> {
    let searched = Searched {
        around,
        themes: OnceCell::new(),
    };
    let all = || -> Vec<Page> { pages::IDS.iter().filter_map(|id| pages::page(id, &searched)).collect() };
    let (shown, english) = (all(), in_english(all));
    let mut titles = Vec::new();
    let mut rest = Vec::new();
    for (page, english) in shown.iter().zip(&english) {
        titles.push(page_entry(page.id, &page.title, &english.title));
        for (number, (group, in_english)) in page.groups.iter().zip(&english.groups).enumerate() {
            let hit = Hit {
                page: page.id,
                key: format!("group-{number}"),
                label: group.title.clone(),
                place: page.title.clone(),
            };
            let entry = Entry::new(hit).own(0, &group.title).own(0, &in_english.title);
            rest.push(entry.heading(&page.title).heading(&english.title));
            for (row, row_in_english) in group.rows.iter().zip(&in_english.rows) {
                let name = if row.label.is_empty() { &group.title } else { &row.label };
                let hit = Hit {
                    page: page.id,
                    key: row.key.to_string(),
                    label: name.trim_end_matches(':').trim_end().to_string(),
                    place: format!("{} › {}", page.title, group.title),
                };
                let mut entry = Entry::new(hit);
                for row in [row, row_in_english] {
                    entry = about(entry, row);
                }
                for heading in [&group.title, &in_english.title, &page.title, &english.title] {
                    entry = entry.heading(heading);
                }
                rest.push(entry);
            }
        }
    }
    if !around.services().supports(Feature::ShortcutDialog) {
        let title = || tr_plain("@title Preferences page name", "Shortcuts");
        let (title, english) = (title(), in_english(title));
        titles.push(page_entry(SHORTCUTS, &title, &english));
        for name in std::iter::once("toggle-window-state").chain(DEFAULT_SHORTCUTS.iter().map(|(name, _)| *name)) {
            let text = || action_text(name).unwrap_or_default();
            let hit = Hit {
                page: SHORTCUTS,
                key: name.to_string(),
                label: text(),
                place: title.clone(),
            };
            let entry = Entry::new(hit).own(0, &text()).own(0, &in_english(text));
            rest.push(entry.heading(&title).heading(&english));
        }
    }
    titles.extend(rest);
    titles
}

fn page_entry(page: &'static str, title: &str, english: &str) -> Entry {
    let hit = Hit {
        page,
        key: String::new(),
        label: title.to_string(),
        place: String::new(),
    };
    Entry::new(hit).own(0, title).own(0, english)
}

/// Adds what a row says about its setting.
fn about(mut entry: Entry, row: &Row) -> Entry {
    entry = entry.own(0, &row.label).own(IN_DESCRIPTION, &row.description);
    if let Control::Choice(choices) | Control::Radio(choices) = &row.control {
        for choice in choices {
            entry = entry.own(IN_CHOICE, &choice.text);
        }
    }
    for note in &row.notes {
        if let Note::Text(text) = note {
            entry = entry.own(IN_DESCRIPTION, text);
        }
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::tests::Front;

    /// The keys that `query` finds, on a desktop without a dialog for the shortcuts.
    fn keys(query: &str) -> Vec<String> {
        let mut front = Front::with_all();
        front.without = vec![Feature::ShortcutDialog];
        settings(query, &front).into_iter().map(|hit| hit.key).collect()
    }

    fn first(query: &str) -> String {
        keys(query).into_iter().next().unwrap_or_default()
    }

    fn entry(key: &str) -> Entry {
        Entry::new(Hit {
            page: "window",
            key: key.to_string(),
            label: String::new(),
            place: String::new(),
        })
    }

    fn letters(text: &str) -> Word {
        text.chars().collect()
    }

    #[test]
    fn a_setting_is_found_by_its_name_with_its_place() {
        let hits = settings("font size", &Front::with_all());
        assert_eq!(
            hits[0],
            Hit {
                page: "terminal",
                key: "FontSize".to_string(),
                label: "Font size".to_string(),
                place: "Terminal › Font".to_string(),
            }
        );
        let json: Value = serde_json::from_str(&settings_json("font size", &Front::with_all())).unwrap();
        assert_eq!(json[0]["page"], "terminal");
        assert_eq!(json[0]["key"], "FontSize");
        assert_eq!(json[0]["label"], "Font size");
        assert_eq!(json[0]["place"], "Terminal › Font");
    }

    #[test]
    fn typing_errors_are_forgiven() {
        // A letter missing, one too many, a wrong one, two swapped, and two errors.
        for query in [
            "scrolbar",
            "scrollbbar",
            "scrollbat",
            "scrollabr",
            "scorlbar",
            "scrolbr",
        ] {
            assert_eq!(first(query), first("scrollbar"), "{query}");
        }
        for query in ["font szie", "fomt size", "fnot szie", "size fontt"] {
            assert_eq!(first(query), "FontSize", "{query}");
        }
        assert!(keys("opcaity").contains(&"BadgeTransparency".to_string()));
    }

    #[test]
    fn a_typing_error_that_is_another_word_is_forgiven_as_well() {
        // "link" is in the settings, but nowhere with a spacing.
        assert_eq!(first("line spacing"), "LineSpacing");
        assert!(
            entries(&Front::with_all())
                .iter()
                .any(|entry| entry.has(&letters("link")))
        );
        assert_eq!(first("link spacing"), "LineSpacing");
    }

    #[test]
    fn a_word_typed_right_finds_only_what_has_it() {
        let named = |label: &str| entry(label).own(0, label);
        let entries = [named("table color"), named("tabs color"), named("tab position")];
        let found =
            |query: &str| -> Vec<String> { find(&entries, &words(query)).into_iter().map(|hit| hit.key).collect() };
        // Alone, "tabs" would be close enough to the other two as well.
        assert_eq!(found("tabs"), ["tabs color"]);
        assert_eq!(found("tebs").len(), 1);
        assert!(closeness(&letters("tabs"), &letters("table"), true).is_some());
        // Also beside a word with an error.
        assert_eq!(found("tabs colro"), ["tabs color"]);
        // Unless nothing has the words as they are.
        assert_eq!(found("tabs position"), ["tab position"]);
    }

    #[test]
    fn case_order_and_spaces_make_no_difference() {
        let expected = keys("font size");
        for query in ["FONT Size", "size font", "  font,size: ", "fontsize"] {
            assert_eq!(keys(query)[0], expected[0], "{query}");
        }
        assert_eq!(first("tabbar"), first("tab bar"));
        assert!(keys("scroll bar").contains(&"ScrollBarPosition".to_string()));
    }

    #[test]
    fn nothing_is_found_for_nothing_and_for_nonsense() {
        for query in ["", "  ", "-", "…", "qxzvwk", "font qxzvwk"] {
            assert_eq!(keys(query), Vec::<String>::new(), "{query}");
        }
    }

    #[test]
    fn the_name_counts_more_than_choices_and_descriptions() {
        let entries = [
            entry("heading").own(0, "other").heading("cursor"),
            entry("description").own(IN_DESCRIPTION, "cursor"),
            entry("choice").own(IN_CHOICE, "cursor"),
            entry("part").own(0, "precursors"),
            entry("start").own(0, "cursors"),
            entry("same").own(0, "cursor"),
        ];
        let order: Vec<String> = ranked(&entries, &words("cursor"), &[false])
            .into_iter()
            .map(|hit| hit.key)
            .collect();
        // A heading alone finds its group, not every row below it.
        assert_eq!(order, ["same", "start", "part", "choice", "description"]);
        // With a word of its own, the heading tells which of them.
        assert_eq!(ranked(&entries, &words("cursor other"), &[false; 2])[0].key, "heading");
    }

    #[test]
    fn pages_and_groups_are_found_by_their_titles() {
        let front = Front::with_all();
        let page = &settings("security", &front)[0];
        assert_eq!(
            (page.page, page.key.as_str(), page.place.as_str()),
            ("security", "", "")
        );
        let group = settings("questions", &front);
        let behavior = pages::page("behavior", &front).unwrap();
        let number = behavior
            .groups
            .iter()
            .position(|group| group.title == "Questions")
            .unwrap();
        assert_eq!(group[0].page, "behavior");
        assert_eq!(group[0].key, format!("group-{number}"));
    }

    #[test]
    fn choices_are_found_but_no_fonts() {
        assert!(keys("graphics card").contains(&"Renderer".to_string()));
        let front = Front::with_all();
        // The name of a font finds no setting by it, only what a typing error in it leads to.
        assert!(settings("hack", &front).iter().all(|hit| hit.key != "FontFamily"));
        assert_eq!(
            *front.asked.borrow(),
            ["themes"],
            "asked once, though read in two languages"
        );
    }

    #[test]
    fn shortcuts_are_found_only_where_they_are_settings() {
        assert_eq!(first("full screen mode"), "view-full-screen");
        assert_eq!(first("show hide"), "toggle-window-state");
        let hits = settings("full screen mode", &Front::with_all());
        assert!(hits.iter().all(|hit| hit.page != SHORTCUTS));
    }

    #[test]
    fn every_row_is_found_by_its_own_name() {
        let front = Front::with_all();
        for id in pages::IDS {
            for row in pages::page(id, &front)
                .unwrap()
                .groups
                .into_iter()
                .flat_map(|group| group.rows)
            {
                if !row.label.is_empty() {
                    let found = settings(&row.label, &front);
                    assert!(
                        found.iter().any(|hit| hit.page == id && hit.key == row.key),
                        "{}",
                        row.label
                    );
                }
            }
        }
    }

    #[test]
    fn errors_are_counted_as_people_make_them() {
        let count = |word: &str, known: &str| errors(&letters(word), &letters(known), false);
        assert_eq!(count("color", "color"), 0);
        assert_eq!(count("colr", "color"), 1);
        assert_eq!(count("colour", "color"), 1);
        assert_eq!(count("cokor", "color"), 1);
        assert_eq!(count("cloor", "color"), 1);
        assert_eq!(count("co", "color"), 0);
        assert_eq!(count("tab", ""), 3);
        assert_eq!(errors(&letters("leitse"), &letters("bildlaufleiste"), true), 1);
        // Short words have none, longer ones one, and long ones two.
        let close = |word: &str, known: &str| closeness(&letters(word), &letters(known), true).is_some();
        assert!(!close("tub", "tab"));
        assert!(close("tebs", "tabs"));
        assert!(!close("tebz", "tabs"));
        assert!(close("bakcgruond", "background"));
    }

    #[test]
    fn accents_are_not_needed() {
        assert_eq!(words("Größe Überschrift"), [letters("grosse"), letters("uberschrift")]);
        assert_eq!(words("ΜΈΓΕΘΟΣ"), [letters("μεγεθοσ")]);
        // An accent as a character of its own, as macOS writes it.
        assert_eq!(words("e\u{301}cran"), words("écran"));
        assert_eq!(
            words("Kudari's tab-bar"),
            [letters("kudari"), letters("s"), letters("tab"), letters("bar")]
        );
    }
}
