// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The pages of the settings as data: their groups and rows with the texts, the limits and
//! the choices. A front end shows the few kinds of rows in the controls of its desktop, so that
//! a new setting appears everywhere at once.
//!
//! A page holds only what the desktop has, and it stays the same while it shows: the values
//! come from [`Settings::to_config_json`] by the key of the row, and [`locked`] tells which
//! rows have no effect at the moment. So a front end can keep its controls, with the focus in
//! them, while settings change.

use serde_json::{Value, json};

use crate::i18n::{tr_plain, tr_plain_arg};
use crate::keytab;
use crate::menus;
use crate::services::{Feature, Services};
use crate::settings::Settings;
use crate::shells;

/// The ids of the pages, in their order.
pub const IDS: [&str; 6] = [
    "window",
    "behavior",
    "appearance",
    "terminal",
    "terminal-behavior",
    "security",
];

/// What the pages ask of a front end. Each is asked only for the page that shows it.
pub trait Surroundings {
    /// The services of the platform, for its features and screens.
    fn services(&self) -> &dyn Services;
    /// The installed fonts with a fixed width.
    fn fonts(&self) -> Vec<String>;
    /// The choices of the `Skin` setting.
    fn themes(&self) -> Vec<Choice>;
    /// The text of the button that opens the shortcuts, where they have a dialog of their own.
    fn shortcuts_text(&self) -> String;
    /// Whether settings of another terminal can be taken over.
    fn can_import(&self) -> bool;
}

/// One page of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// One of [`IDS`].
    pub id: &'static str,
    pub title: String,
    /// None of them is empty.
    pub groups: Vec<Group>,
}

/// Rows under a common title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Row>,
}

/// A setting with its control, or something else with a line of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The key of its setting, or a name of its own for a row without one.
    pub key: &'static str,
    pub label: String,
    /// A longer text about it, or nothing.
    pub description: String,
    pub control: Control,
    /// Lines of text below it.
    pub notes: Vec<Note>,
}

/// What a row shows and changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    /// On or off; `inverted` shows the opposite of the setting.
    Switch { inverted: bool },
    Number {
        from: i32,
        to: i32,
        step: i32,
        /// Shown beside the number, or nothing.
        unit: &'static str,
        /// What stands for 0 where that means something special, or nothing.
        zero: String,
    },
    /// A place between two ends, in percent.
    Slider { from: i32, to: i32 },
    /// One of a list.
    Choice(Vec<Choice>),
    /// One of a few that all show.
    Radio(Vec<Choice>),
    /// A line of text, taken over once it is complete.
    Text,
    /// Several lines of text.
    Lines,
    /// A color as `#rrggbb`.
    Color,
    /// A color, or an empty setting for none. Switched on, it starts with `fallback`.
    OptionalColor { fallback: &'static str },
    /// Whether the session starts Kudari: no setting, but [`crate::services::Startup`]. It is
    /// locked while [`Note::Autostart`] has something to say.
    Autostart,
    /// Opens the dialog of the shortcuts.
    Shortcuts,
    /// Takes over the settings of another terminal, after a question.
    Import,
    /// Only the label.
    Info,
}

/// A choice of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What the setting stores.
    pub value: String,
    pub text: String,
    /// More about it, as the author of a theme, or nothing.
    pub description: String,
}

impl Choice {
    fn new(value: &str, text: String) -> Self {
        Self {
            value: value.to_string(),
            text,
            description: String::new(),
        }
    }
}

/// A line below a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Text(String),
    /// What the history takes for a terminal, with `%1` for the size in the units of the
    /// language: [`crate::driver::HistoryMemory::each`].
    HistoryEach(String),
    /// The same for the terminals open now: [`crate::driver::HistoryMemory::all`].
    HistoryAll(String),
    /// Shows only while [`crate::driver::HistoryMemory::warn`] says so.
    HistoryWarning(String),
    /// [`crate::services::Startup::autostart_note`], while there is one.
    Autostart,
}

impl Row {
    fn new(key: &'static str, label: String, control: Control) -> Self {
        Self {
            key,
            label,
            description: String::new(),
            control,
            notes: Vec::new(),
        }
    }

    fn describe(mut self, description: String) -> Self {
        self.description = description;
        self
    }

    fn note(mut self, note: Note) -> Self {
        self.notes.push(note);
        self
    }

    /// The label for a desktop where none ends with a colon.
    #[must_use]
    pub fn title(&self) -> &str {
        self.label.trim_end_matches([':', ' ', '\u{a0}', '\u{202f}'])
    }

    /// Nothing where the desktop does not have what the row sets.
    fn only_if(self, shown: bool) -> Option<Self> {
        shown.then_some(self)
    }
}

fn switch(key: &'static str, label: String) -> Row {
    Row::new(key, label, Control::Switch { inverted: false })
}

fn number(key: &'static str, label: String, from: i32, to: i32, unit: &'static str) -> Row {
    let control = Control::Number {
        from,
        to,
        step: 1,
        unit,
        zero: String::new(),
    };
    Row::new(key, label, control)
}

fn number_or(key: &'static str, label: String, zero: String, to: i32, unit: &'static str) -> Row {
    let control = Control::Number {
        from: 0,
        to,
        step: 1,
        unit,
        zero,
    };
    Row::new(key, label, control)
}

fn choice<const N: usize>(key: &'static str, label: String, choices: [(&str, String); N]) -> Row {
    let choices = choices.map(|(value, text)| Choice::new(value, text)).to_vec();
    Row::new(key, label, Control::Choice(choices))
}

fn system_default() -> String {
    tr_plain("@item:inlistbox", "System default")
}

/// The ids and titles of all pages, for the list that leads to them.
#[must_use]
pub fn titles() -> Vec<(&'static str, String)> {
    IDS.into_iter().map(|id| (id, title(id))).collect()
}

fn title(id: &str) -> String {
    match id {
        "window" => tr_plain("@title Preferences page name", "Window"),
        "behavior" => tr_plain("@title Preferences page name", "Behavior"),
        "appearance" => tr_plain("@title Preferences page name", "Appearance"),
        "terminal" => tr_plain("@title Preferences page name", "Terminal"),
        "terminal-behavior" => tr_plain("@title Preferences page name", "Terminal Behavior"),
        _ => tr_plain("@title Preferences page name", "Security"),
    }
}

/// The page with an id of [`IDS`], with what the desktop has.
#[must_use]
pub fn page(id: &str, around: &dyn Surroundings) -> Option<Page> {
    let id = IDS.into_iter().find(|known| *known == id)?;
    let groups = match id {
        "window" => window(around),
        "behavior" => behavior(around),
        "appearance" => appearance(around),
        "terminal" => terminal(around),
        "terminal-behavior" => terminal_behavior(around),
        _ => security(),
    };
    Some(Page {
        id,
        title: title(id),
        groups: groups.into_iter().filter(|group| !group.rows.is_empty()).collect(),
    })
}

/// The keys of the rows that have no effect at the moment, because another setting is off.
#[must_use]
pub fn locked(settings: &Settings) -> Vec<&'static str> {
    const BADGE: [&str; 6] = [
        "BadgeText",
        "BadgeColor",
        "BadgeFontFamily",
        "BadgeFontSize",
        "BadgeTextOnly",
        "BadgeTransparency",
    ];
    let rules: [(bool, &[&'static str]); 7] = [
        (settings.keep_open, &["KeepAbove"]),
        (settings.translucency, &["BackgroundColorOpacity"]),
        (settings.programs_may_copy, &["ProgramsCopyOnlyWithFocus"]),
        (settings.allow_agent_control, &["ConfirmAgentCommands"]),
        (settings.border_when_active, &["FocusBorderColor"]),
        (settings.badge_enabled, &BADGE),
        (settings.opacity < 100, &["Blur"]),
    ];
    rules
        .into_iter()
        .filter(|(works, _)| !works)
        .flat_map(|(_, keys)| keys.iter().copied())
        .collect()
}

fn group<const N: usize>(title: String, rows: [Option<Row>; N]) -> Group {
    Group {
        title,
        rows: rows.into_iter().flatten().collect(),
    }
}

fn window(around: &dyn Surroundings) -> Vec<Group> {
    let screens = around.services().outputs();
    let placed = around.services().supports(Feature::Placement);
    let pointer = Choice::new("0", tr_plain("@item:inmenu", "Where the mouse pointer is"));
    let several = screens.len() > 1;
    let named = (1..)
        .zip(screens)
        .map(|(number, name): (i32, _)| Choice::new(&number.to_string(), name));
    let screens = Control::Choice(std::iter::once(pointer).chain(named).collect());
    let ends = format!(
        "{} ↔ {}",
        tr_plain("@item:inrange Direction to move the window in", "Left"),
        tr_plain("@item:inrange Direction to move the window in", "Right")
    );
    vec![
        group(
            tr_plain("@title:group", "Size"),
            [
                number("Width", tr_plain("@label:slider", "Width:"), 10, 100, "%").into(),
                number("Height", tr_plain("@label:slider", "Height:"), 10, 100, "%").into(),
            ],
        ),
        group(
            tr_plain("@title:group", "Position"),
            [
                Row::new("Position", ends, Control::Slider { from: 0, to: 100 }).only_if(placed),
                Row::new("Screen", tr_plain("@label:listbox", "Screen:"), screens).only_if(placed && several),
            ],
        ),
        group(
            tr_plain("@title:group", "Tab Bar"),
            [
                switch("ShowTabBar", tr_plain("@option:check", "Show the tab bar")).into(),
                switch(
                    "DynamicTabTitles",
                    tr_plain("@option:check", "Name tabs after the title of their terminal"),
                )
                .into(),
            ],
        ),
        group(
            tr_plain("@title:group", "Memory"),
            // A hidden window gives back its memory on the graphics card; showing it after that
            // builds it again, which takes a moment more for the first frame.
            [number_or(
                "ReleaseGraphicsAfter",
                tr_plain("@label:spinbox", "Free graphics memory when hidden for:"),
                tr_plain("@item:inrange free graphics memory", "Never"),
                3600,
                "s",
            )
            .into()],
        ),
    ]
}

fn behavior(around: &dyn Surroundings) -> Vec<Group> {
    let has = |feature| around.services().supports(feature);
    vec![
        group(
            tr_plain("@title:group Group box label", "General"),
            [
                Row::new(
                    "Autostart",
                    tr_plain("@option:check", "Start Kudari when you log in"),
                    Control::Autostart,
                )
                .note(Note::Autostart)
                .only_if(has(Feature::Autostart)),
                switch(
                    "KeepOpen",
                    tr_plain(
                        "@option:check",
                        "Keep the window open when another window gets the focus",
                    ),
                )
                .into(),
                switch(
                    "KeepAbove",
                    tr_plain("@option:check", "Keep the window above other windows"),
                )
                .only_if(has(Feature::KeepAbove)),
                switch(
                    "KeepOpenAfterLastSessionCloses",
                    tr_plain("@option:check", "Keep the window open when its last session closes"),
                )
                .into(),
                switch(
                    "ToggleToFocus",
                    tr_plain(
                        "@option:check",
                        "Let the show/hide shortcut focus the window instead of hiding it",
                    ),
                )
                .into(),
                switch(
                    "OpenAfterStart",
                    tr_plain("@option:check", "Show the window when Kudari starts"),
                )
                .into(),
                switch(
                    "FocusFollowsMouse",
                    tr_plain("@option:check", "Focus the terminal under the mouse pointer"),
                )
                .into(),
                // Two of these have no context in the translations, as in Yakuake.
                switch(
                    "RememberFullscreen",
                    tr_plain("", "Come back in full screen if the window was in full screen"),
                )
                .into(),
                switch("ShowSystrayIcon", tr_plain("", "Show an icon in the system tray")).only_if(has(Feature::Tray)),
            ],
        ),
        group(
            tr_plain("@title:group", "Questions"),
            [
                choice(
                    "ConfirmClose",
                    tr_plain("@label:listbox", "Ask before closing a session or terminal:"),
                    [
                        ("never", tr_plain("@item:inlistbox ask before closing", "Never")),
                        (
                            "running",
                            tr_plain("@item:inlistbox ask before closing", "If a program is running"),
                        ),
                        ("always", tr_plain("@item:inlistbox ask before closing", "Always")),
                    ],
                )
                .into(),
                switch(
                    "ConfirmQuit",
                    tr_plain("@option:check", "Ask before quitting with several sessions open"),
                )
                .into(),
            ],
        ),
        group(
            tr_plain("@title:menu", "Settings"),
            [
                Row::new("Shortcuts", around.shortcuts_text(), Control::Shortcuts)
                    .only_if(has(Feature::ShortcutDialog)),
                Row::new(
                    "Import",
                    tr_plain("@action:button", "Import from Yakuake…"),
                    Control::Import,
                )
                .only_if(around.can_import()),
            ],
        ),
    ]
}

fn appearance(around: &dyn Surroundings) -> Vec<Group> {
    let has = |feature| around.services().supports(feature);
    // Themes, border and background belong to the window of KDE.
    let skins = has(Feature::Skins);
    let themes = if skins { around.themes() } else { Vec::new() };
    vec![
        group(
            tr_plain("@title:group", "Theme"),
            [
                Row::new("Skin", String::new(), Control::Radio(themes)).only_if(skins),
                switch("HideSkinBorders", tr_plain("", "Hide the window border")).only_if(skins),
            ],
        ),
        group(
            tr_plain("@title:group Group box label", "General"),
            [
                // Where there are no themes, light or dark is a choice of its own.
                choice(
                    "ColorScheme",
                    tr_plain("@label:listbox", "Color scheme:"),
                    [
                        ("system", system_default()),
                        ("light", tr_plain("@item:inlistbox", "Light")),
                        ("dark", tr_plain("@item:inlistbox", "Dark")),
                    ],
                )
                .only_if(has(Feature::ColorScheme)),
                // The processor is the way out for a driver that draws wrongly.
                choice(
                    "Renderer",
                    tr_plain("@label:listbox", "Draw terminals:"),
                    [
                        (
                            "auto",
                            tr_plain("@item:inlistbox", "On the graphics card where possible"),
                        ),
                        ("gpu", tr_plain("@item:inlistbox", "On the graphics card")),
                        ("cpu", tr_plain("@item:inlistbox", "With the processor")),
                    ],
                )
                .only_if(has(Feature::Renderer)),
                switch(
                    "TerminalHighlightOnManualActivation",
                    tr_plain("@option:check", "Flash a terminal briefly when it gets the focus"),
                )
                .into(),
            ],
        ),
        group(
            tr_plain("@title:group", "Background"),
            [
                Row::new(
                    "BackgroundColor",
                    tr_plain("@label:chooser", "Background color:"),
                    Control::Color,
                )
                .only_if(skins),
                switch(
                    "Translucency",
                    tr_plain("@option:check", "Let the desktop show through the background"),
                )
                .only_if(skins),
                number(
                    "BackgroundColorOpacity",
                    tr_plain("@label:spinbox", "Opacity of the background color:"),
                    0,
                    100,
                    "%",
                )
                .only_if(skins),
            ],
        ),
    ]
}

fn terminal(around: &dyn Surroundings) -> Vec<Group> {
    let fonts = std::iter::once(Choice::new("", system_default()))
        .chain(
            around
                .fonts()
                .into_iter()
                .map(|family| Choice::new(&family, family.clone())),
        )
        .collect();
    vec![
        group(
            tr_plain("@title:group", "Font"),
            [
                Row::new(
                    "FontFamily",
                    tr_plain("@label:listbox", "Font family:"),
                    Control::Choice(fonts),
                )
                .into(),
                // As far as the settings take it, so that a larger size, from Konsole perhaps,
                // stays.
                number_or(
                    "FontSize",
                    tr_plain("@label:spinbox", "Font size:"),
                    system_default(),
                    200,
                    "pt",
                )
                .into(),
                number("LineSpacing", tr_plain("@label:spinbox", "Line spacing:"), 0, 20, "px").into(),
                switch(
                    "BoldIntense",
                    tr_plain("@option:check", "Draw bold text in bright colors"),
                )
                .into(),
            ],
        ),
        layout(around.services().supports(Feature::Hinting)),
        focus(),
        group(
            tr_plain("@title:group", "Tabs"),
            [
                Row::new(
                    "TabColor",
                    tr_plain("@option:check", "Tab color"),
                    Control::OptionalColor { fallback: "#3daee9" },
                )
                .into(),
                Row::new(
                    "TabActivityColor",
                    tr_plain("@option:check", "Tab title color after output in the background"),
                    Control::OptionalColor { fallback: "#da4453" },
                )
                .into(),
            ],
        ),
        scrollbar_marks(),
        badge(),
        scrolling_and_cursor(),
        group(
            tr_plain("@title:group", "Transparency"),
            [
                Row::new(
                    "Opacity",
                    tr_plain("@label:spinbox", "Background opacity:"),
                    Control::Number {
                        from: 10,
                        to: 100,
                        step: 5,
                        unit: "%",
                        zero: String::new(),
                    },
                )
                .into(),
                switch("Blur", tr_plain("@option:check", "Blur the background"))
                    .only_if(around.services().supports(Feature::Blur)),
            ],
        ),
    ]
}

fn layout(hinting: bool) -> Group {
    group(
        tr_plain("@title:group", "Layout"),
        [
            number(
                "Margin",
                tr_plain("@label:spinbox", "Margin around the text:"),
                0,
                50,
                "px",
            )
            .into(),
            switch("CenterContent", tr_plain("@option:check", "Center the text")).into(),
            number_or(
                "VerticalLine",
                tr_plain("@label:spinbox", "Vertical line at column:"),
                tr_plain("@item:inrange", "Off"),
                500,
                "",
            )
            .into(),
            switch("LineNumbers", tr_plain("@option:check", "Show line numbers")).into(),
            Row::new(
                "EmojiFont",
                tr_plain("@label:textbox", "Emoji font (empty for automatic):"),
                Control::Text,
            )
            .into(),
            switch(
                "FontLineCharacters",
                tr_plain("@option:check", "Use the font for line and block characters"),
            )
            .describe(tr_plain(
                "@info",
                "Otherwise they are drawn without gaps between the cells.",
            ))
            .into(),
            switch(
                "FontBrailleCharacters",
                tr_plain("@option:check", "Use the font for Braille characters"),
            )
            .into(),
            switch("AntiAliasFonts", tr_plain("@option:check", "Smooth fonts")).into(),
            switch("FontHinting", tr_plain("@option:check", "Full font hinting")).only_if(hinting),
        ],
    )
}

fn focus() -> Group {
    group(
        tr_plain("@title:group", "Focus"),
        [
            switch("AnimatedCursor", tr_plain("@option:check", "Fade the blinking cursor")).into(),
            switch(
                "InvertSelection",
                tr_plain("@option:check", "Invert the colors of selected text"),
            )
            .into(),
            Row::new(
                "CursorColor",
                tr_plain("@option:check", "Cursor color"),
                Control::OptionalColor { fallback: "#3daee9" },
            )
            .into(),
            Row::new(
                "CursorTextColor",
                tr_plain("@option:check", "Text color under the cursor"),
                Control::OptionalColor { fallback: "#000000" },
            )
            .into(),
            switch(
                "BorderWhenActive",
                tr_plain("@option:check", "Border around the terminal with focus"),
            )
            .into(),
            Row::new(
                "FocusBorderColor",
                tr_plain("@label:chooser", "Border color:"),
                Control::Color,
            )
            .into(),
            number(
                "DimValue",
                tr_plain("@label:spinbox", "Dimming of terminals without focus:"),
                0,
                255,
                "",
            )
            .into(),
        ],
    )
}

fn scrollbar_marks() -> Group {
    group(
        tr_plain("@title:group", "Scrollbar Marks"),
        [
            Row::new(
                "SearchLineColor",
                tr_plain("@label:chooser", "Color of search matches:"),
                Control::Color,
            )
            .into(),
            number(
                "SearchLineOpacity",
                tr_plain("@label:spinbox", "Opacity of search matches:"),
                0,
                100,
                "%",
            )
            .into(),
            Row::new(
                "MarkerHint",
                tr_plain("@info", "A double click on the scrollbar adds or removes a marker."),
                Control::Info,
            )
            .into(),
            Row::new(
                "MarkerColor",
                tr_plain("@label:chooser", "Color of markers:"),
                Control::Color,
            )
            .into(),
            number("MarkerSize", tr_plain("@label:spinbox", "Size of markers:"), 1, 50, "%").into(),
        ],
    )
}

fn badge() -> Group {
    group(
        tr_plain("@title:group", "Badge"),
        [
            switch(
                "BadgeEnabled",
                tr_plain("@option:check", "Show a badge in the corner of the terminal"),
            )
            .into(),
            Row::new(
                "BadgeText",
                tr_plain("@label:textbox", "Badge text (placeholders as in the title format):"),
                Control::Text,
            )
            .into(),
            Row::new("BadgeColor", tr_plain("@label:chooser", "Badge color:"), Control::Color).into(),
            Row::new(
                "BadgeFontFamily",
                tr_plain("@label:textbox", "Badge font (empty for the terminal font):"),
                Control::Text,
            )
            .into(),
            number_or(
                "BadgeFontSize",
                tr_plain("@label:spinbox", "Badge font size:"),
                system_default(),
                200,
                "pt",
            )
            .into(),
            switch(
                "BadgeTextOnly",
                tr_plain("@option:check", "Only the text, without a background"),
            )
            .into(),
            number(
                "BadgeTransparency",
                tr_plain("@label:spinbox", "Badge opacity:"),
                0,
                255,
                "",
            )
            .into(),
        ],
    )
}

fn scrolling_and_cursor() -> Group {
    let history = Control::Number {
        from: 0,
        to: 1_000_000,
        step: 1000,
        unit: "",
        zero: String::new(),
    };
    group(
        tr_plain("@title:group", "Scrolling and Cursor"),
        [
            // With what the lines take: each keeps a cell for every column, whatever it shows.
            Row::new("HistoryLines", tr_plain("@label:spinbox", "History lines:"), history)
                .note(Note::HistoryEach(tr_plain_arg(
                    "@info",
                    "About %1 for each terminal as wide as the active one.",
                    "%1",
                )))
                .note(Note::HistoryAll(tr_plain_arg(
                    "@info",
                    "About %1 for the terminals open now.",
                    "%1",
                )))
                .note(Note::HistoryWarning(tr_plain(
                    "@info",
                    "That is more than a quarter of the memory of this computer.",
                )))
                .into(),
            choice(
                "OutputFrameRate",
                tr_plain("@label:listbox", "Frames a second for output alone:"),
                [
                    (
                        "0",
                        tr_plain("@item:inlistbox frames a second", "As many as the screen shows"),
                    ),
                    ("60", "60".to_string()),
                    ("30", "30".to_string()),
                ],
            )
            .note(Note::Text(tr_plain(
                "@info",
                "On a screen faster than 60 Hz, fewer frames for a terminal that only shows output spare the processor and the graphics card. What you type always shows at once.",
            )))
            .into(),
            choice(
                "ScrollBarPosition",
                tr_plain("@label:listbox", "Scrollbar:"),
                [
                    ("right", tr_plain("@item:inlistbox", "Right")),
                    ("left", tr_plain("@item:inlistbox", "Left")),
                    ("hidden", tr_plain("@item:inlistbox", "Hidden")),
                ],
            )
            .into(),
            switch("BlinkingCursor", tr_plain("@option:check", "Blinking cursor")).into(),
            // Programs can make the cursor blink as well, so this counts without the switch above.
            number_or(
                "CursorBlinkTimeout",
                tr_plain("@label:spinbox", "Stop blinking after:"),
                tr_plain("@item:inrange stop blinking", "Never"),
                3600,
                "s",
            )
            .into(),
            choice(
                "CursorShape",
                tr_plain("@label:listbox", "Cursor shape:"),
                [
                    ("block", tr_plain("@item:inlistbox", "Block")),
                    ("underline", tr_plain("@item:inlistbox", "Underline")),
                    ("beam", tr_plain("@item:inlistbox", "I-Beam")),
                ],
            )
            .into(),
        ],
    )
}

fn terminal_behavior(around: &dyn Surroundings) -> Vec<Group> {
    vec![
        startup(around),
        mouse(around),
        selection_and_links(),
        group(
            tr_plain("@title:group", "Notifications"),
            [
                choice(
                    "BellMode",
                    tr_plain("@label:listbox", "Terminal bell:"),
                    [
                        ("notify", tr_plain("@item:inlistbox", "Notification")),
                        ("visual", tr_plain("@item:inlistbox", "Visual flash")),
                        ("none", tr_plain("@item:inlistbox", "None")),
                    ],
                )
                .into(),
                number(
                    "SilenceSeconds",
                    tr_plain("@label:spinbox", "Silence after:"),
                    1,
                    3600,
                    "s",
                )
                .into(),
            ],
        ),
        group(
            tr_plain("@title:group", "Display"),
            [
                switch("DimInactive", tr_plain("@option:check", "Dim terminals without focus")).into(),
                switch(
                    "HighlightScrolledLines",
                    tr_plain("@option:check", "Mark new lines while scrolling"),
                )
                .into(),
                switch(
                    "ShowSizeHint",
                    tr_plain("@option:check", "Show the terminal size after resizing"),
                )
                .into(),
            ],
        ),
        compatibility(around),
    ]
}

fn startup(around: &dyn Surroundings) -> Group {
    let installed = shells::installed();
    let shells = std::iter::once(Choice::new("", system_default()))
        .chain(
            installed
                .iter()
                .map(|shell| Choice::new(&shell.id, menus::shell_name(shell))),
        )
        .collect();
    group(
        tr_plain("@title:group", "Startup"),
        [
            Row::new("Shell", tr_plain("@label:listbox", "Shell:"), Control::Choice(shells)).only_if(!installed.is_empty()),
            switch("ShellIntegration", tr_plain("@option:check", "Shell integration"))
                .describe(tr_plain(
                    "@info",
                    "Kudari sets up the prompt of the shell, so that tabs know its directory and AI agents type only at the prompt. Takes effect in new terminals.",
                ))
                .only_if(around.services().supports(Feature::ShellIntegration)),
            Row::new(
                "Command",
                tr_plain("@label:textbox", "Command (instead of the shell):"),
                Control::Text,
            )
            .into(),
            Row::new(
                "Directory",
                tr_plain("@label:textbox", "Initial directory (empty for the current directory):"),
                Control::Text,
            )
            .into(),
            switch(
                "InheritDirectory",
                tr_plain("@option:check", "New terminals start in the directory of the active one"),
            )
            .describe(tr_plain(
                "@info",
                "Otherwise they start in the home directory. An initial directory takes precedence.",
            ))
            .into(),
            Row::new(
                "TitleFormat",
                tr_plain(
                    "@label:textbox",
                    "Title format (%d directory, %n program, %u user, %h host, %w program title):",
                ),
                Control::Text,
            )
            .into(),
            Row::new(
                "RemoteTitleFormat",
                tr_plain(
                    "@label:textbox",
                    "Title format over SSH (%u user, %U user with @, %h host, %H full host, %c command, %w program title):",
                ),
                Control::Text,
            )
            .into(),
            Row::new(
                "Environment",
                tr_plain("@label:textbox", "Environment variables (one NAME=value per line):"),
                Control::Lines,
            )
            .into(),
        ],
    )
}

fn mouse(around: &dyn Surroundings) -> Group {
    group(
        tr_plain("@title:group", "Mouse"),
        [
            choice(
                "MiddleClickPaste",
                tr_plain("@label:listbox", "Middle click:"),
                [
                    ("selection", tr_plain("@item:inlistbox", "Paste selection")),
                    ("clipboard", tr_plain("@item:inlistbox", "Paste clipboard")),
                    ("none", tr_plain("@item:inlistbox", "Do nothing")),
                ],
            )
            .into(),
            switch(
                "AutoCopySelection",
                tr_plain("@option:check", "Copy selected text automatically"),
            )
            .only_if(around.services().supports(Feature::PrimarySelection)),
            switch(
                "WheelZoom",
                tr_plain("@option:check", "Change the font size with Ctrl+mouse wheel"),
            )
            .into(),
            switch(
                "AlternateScrolling",
                tr_plain(
                    "@option:check",
                    "Send arrow keys for the mouse wheel in full-screen programs",
                ),
            )
            .into(),
            Row::new(
                "WordSeparators",
                tr_plain(
                    "@label:textbox",
                    "Characters that end a word on double click (empty for the default):",
                ),
                Control::Text,
            )
            .into(),
        ],
    )
}

#[allow(clippy::too_many_lines, reason = "one row after the other")]
fn selection_and_links() -> Group {
    group(
        tr_plain("@title:group", "Selection and Links"),
        [
            choice(
                "TripleClick",
                tr_plain("@label:listbox", "Triple click:"),
                [
                    ("line", tr_plain("@item:inlistbox", "Select the whole line")),
                    ("forward", tr_plain("@item:inlistbox", "Select to the end of the line")),
                ],
            )
            .into(),
            choice(
                "RightClickPaste",
                tr_plain("@label:listbox", "Right click:"),
                [
                    ("none", tr_plain("@item:inlistbox", "Show the context menu")),
                    ("selection", tr_plain("@item:inlistbox", "Paste selection")),
                    ("clipboard", tr_plain("@item:inlistbox", "Paste clipboard")),
                ],
            )
            .describe(tr_plain("@info", "Shift+right click always shows the context menu."))
            .into(),
            switch(
                "TrimLeadingSpaces",
                tr_plain("@option:check", "Remove spaces at the start of copied lines"),
            )
            .into(),
            switch(
                "TrimTrailingSpaces",
                tr_plain("@option:check", "Remove spaces at the end of copied lines"),
            )
            .into(),
            switch(
                "ClearSelectionOnCopy",
                tr_plain("@option:check", "Clear the selection after copying"),
            )
            .into(),
            switch(
                "DragNeedsCtrl",
                tr_plain("@option:check", "Dragging selected text requires Ctrl"),
            )
            .into(),
            switch(
                "CopyAsHtml",
                tr_plain("@option:check", "Copy text with colors as HTML as well"),
            )
            .into(),
            switch(
                "UnderlineLinks",
                tr_plain("@option:check", "Underline links under the mouse"),
            )
            .into(),
            switch(
                "UnderlineFiles",
                tr_plain("@option:check", "Underline file names under the mouse"),
            )
            .into(),
            switch(
                "OpenLinksByClick",
                tr_plain("@option:check", "Open links with a plain click"),
            )
            .into(),
            choice(
                "UrlHintsModifier",
                tr_plain("@label:listbox", "Hold to number the links on screen:"),
                [
                    ("none", tr_plain("@item:inlistbox", "Off")),
                    ("ctrl", tr_plain("@item:inlistbox keyboard modifier", "Ctrl")),
                    ("alt", tr_plain("@item:inlistbox keyboard modifier", "Alt")),
                    ("meta", tr_plain("@item:inlistbox keyboard modifier", "Meta")),
                    (
                        "ctrl+shift",
                        tr_plain("@item:inlistbox keyboard modifier", "Ctrl+Shift"),
                    ),
                    ("ctrl+alt", tr_plain("@item:inlistbox keyboard modifier", "Ctrl+Alt")),
                    ("shift+alt", tr_plain("@item:inlistbox keyboard modifier", "Shift+Alt")),
                ],
            )
            .describe(tr_plain(
                "@info",
                "While holding it, the keys 1 to 9 open the numbered links.",
            ))
            .into(),
            switch(
                "ReverseUrlHints",
                tr_plain("@option:check", "Number the links from the bottom"),
            )
            .into(),
            switch(
                "ColorFilter",
                tr_plain("@option:check", "Preview colors under the mouse"),
            )
            .into(),
            Row::new(
                "DropUrlsAsText",
                tr_plain("@option:check", "Ask what to do with dropped files"),
                Control::Switch { inverted: true },
            )
            .describe(tr_plain(
                "@info",
                "Offers copying, moving and linking. Otherwise their paths are pasted.",
            ))
            .into(),
            Row::new(
                "LinkSchemes",
                tr_plain("@label:textbox", "Link types that may open (separated by semicolons):"),
                Control::Text,
            )
            .into(),
            switch("EscapedLinks", tr_plain("@option:check", "Allow links set by programs"))
                .describe(tr_plain(
                    "@info",
                    "The visible text of such a link can differ from its target.",
                ))
                .into(),
            Row::new(
                "EditorCommand",
                tr_plain(
                    "@label:textbox",
                    "Editor for file links (PATH, LINE and COLUMN are replaced; empty for the default application):",
                ),
                Control::Text,
            )
            .into(),
        ],
    )
}

fn compatibility(around: &dyn Surroundings) -> Group {
    let has_tables = around.services().supports(Feature::KeyTables);
    let installed = if has_tables { keytab::available() } else { Vec::new() };
    let tables = std::iter::once(Choice::new("", tr_plain("@item:inlistbox", "Built-in")))
        .chain(installed.into_iter().map(|name| Choice::new(&name, name.clone())))
        .collect();
    group(
        tr_plain("@title:group", "Compatibility"),
        [
            Row::new(
                "KeyBindings",
                tr_plain("@label:listbox", "Key bindings:"),
                Control::Choice(tables),
            )
            .describe(tr_plain_arg(
                "@info",
                "Konsole's .keytab files from %1. They change the keys they name.",
                &keytab::shown_directory(),
            ))
            .only_if(has_tables),
            switch("MouseTracking", tr_plain("@option:check", "Programs may use the mouse")).into(),
            switch(
                "FlowControl",
                tr_plain("@option:check", "Ctrl+S and Ctrl+Q stop and resume output"),
            )
            .describe(tr_plain("@info", "Takes effect in new terminals."))
            .into(),
            switch(
                "ScrollFullPage",
                tr_plain("@option:check", "Shift+Page Up and Page Down move a full page"),
            )
            .into(),
            number(
                "AutoSaveSeconds",
                tr_plain("@label:spinbox", "Auto save interval:"),
                1,
                3600,
                "s",
            )
            .into(),
            switch("KittyKeyboard", tr_plain("@option:check", "Kitty keyboard protocol"))
                .describe(tr_plain(
                    "@info",
                    "Lets programs tell apart keys that terminals usually mix up. Takes effect in new terminals.",
                ))
                .into(),
        ],
    )
}

fn security() -> Vec<Group> {
    vec![
        group(
            tr_plain("@title:group", "Remote Control"),
            [switch(
                "AllowRemoteCommands",
                tr_plain("@option:check", "Allow other programs to run commands"),
            )
            .describe(tr_plain(
                "@info",
                "Lets the methods runCommand and runCommandInTerminal type into your terminals. Every program running as your user could then execute commands through them. Leave this off unless a script of yours needs it.",
            ))
            .into()],
        ),
        group(
            tr_plain("@title:group", "Clipboard"),
            [
                switch(
                    "ProgramsMayCopy",
                    tr_plain("@option:check", "Let programs copy to the clipboard"),
                )
                .describe(tr_plain(
                    "@info",
                    "Programs can copy to the clipboard with an escape sequence, as tmux, Neovim and programs over SSH do, up to 1 MiB at a time. With this off, no program can, and a notification says when one tried. Reading the clipboard no program can.",
                ))
                .into(),
                switch(
                    "ProgramsCopyOnlyWithFocus",
                    tr_plain("@option:check", "Let only the terminal in front copy"),
                )
                .describe(tr_plain(
                    "@info",
                    "With this on, only the active terminal of the window can copy, while the window has the focus; a copy from the background is dropped, and a notification says so.",
                ))
                .into(),
            ],
        ),
        group(
            tr_plain("@title:group", "AI Agents"),
            [
                switch(
                    "AllowAgentReading",
                    tr_plain("@option:check", "Allow AI agents to read terminals"),
                )
                .describe(tr_plain(
                    "@info",
                    "Agents connected through kudari mcp see the text of all terminals, including passwords or tokens shown there.",
                ))
                .into(),
                switch(
                    "AllowAgentControl",
                    tr_plain("@option:check", "Allow AI agents to control terminals"),
                )
                .describe(tr_plain(
                    "@info",
                    "Agents can type into terminals, press keys, and open and close sessions of their own.",
                ))
                .into(),
                switch(
                    "ConfirmAgentCommands",
                    tr_plain("@option:check", "Ask before running their commands"),
                )
                .describe(tr_plain(
                    "@info",
                    "Agents type only at the shell prompt, and their commands run when you press Return.",
                ))
                .into(),
            ],
        ),
    ]
}

impl Page {
    /// The page for a front end that takes it as JSON: `id`, `title` and `groups`, each with
    /// its `title` and `rows`. A row has `key`, `label`, `description`, `notes`, `control` with
    /// the name of its kind, and what that kind holds, such as `from` and `to`. A note has `note`
    /// with the name of its kind and `text`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let groups: Vec<Value> = self
            .groups
            .iter()
            .map(|group| json!({"title": group.title, "rows": group.rows.iter().map(Row::to_json).collect::<Vec<_>>()}))
            .collect();
        json!({"id": self.id, "title": self.title, "groups": groups})
    }
}

impl Row {
    fn to_json(&self) -> Value {
        let mut row = self.control.to_json();
        if let Some(row) = row.as_object_mut() {
            row.insert("key".to_string(), self.key.into());
            row.insert("label".to_string(), self.label.as_str().into());
            row.insert("description".to_string(), self.description.as_str().into());
            row.insert("notes".to_string(), self.notes.iter().map(Note::to_json).collect());
        }
        row
    }
}

impl Control {
    fn to_json(&self) -> Value {
        match self {
            Self::Switch { inverted } => json!({"control": "switch", "inverted": inverted}),
            Self::Number {
                from,
                to,
                step,
                unit,
                zero,
            } => json!({"control": "number", "from": from, "to": to, "step": step, "unit": unit, "zero": zero}),
            Self::Slider { from, to } => json!({"control": "slider", "from": from, "to": to}),
            Self::Choice(choices) => json!({"control": "choice", "choices": Choice::list(choices)}),
            Self::Radio(choices) => json!({"control": "radio", "choices": Choice::list(choices)}),
            Self::Text => json!({"control": "text"}),
            Self::Lines => json!({"control": "lines"}),
            Self::Color => json!({"control": "color"}),
            Self::OptionalColor { fallback } => json!({"control": "optional-color", "fallback": fallback}),
            Self::Autostart => json!({"control": "autostart"}),
            Self::Shortcuts => json!({"control": "shortcuts"}),
            Self::Import => json!({"control": "import"}),
            Self::Info => json!({"control": "info"}),
        }
    }
}

impl Choice {
    fn list(choices: &[Self]) -> Value {
        choices
            .iter()
            .map(|choice| json!({"value": choice.value, "text": choice.text, "description": choice.description}))
            .collect()
    }
}

impl Note {
    fn to_json(&self) -> Value {
        match self {
            Self::Text(text) => json!({"note": "text", "text": text}),
            Self::HistoryEach(text) => json!({"note": "history-each", "text": text}),
            Self::HistoryAll(text) => json!({"note": "history-all", "text": text}),
            Self::HistoryWarning(text) => json!({"note": "history-warning", "text": text}),
            Self::Autostart => json!({"note": "autostart", "text": ""}),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};

    use super::*;
    use crate::services::{
        Clipboard, Desktop, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
    };
    use crate::settings::{self, Store};

    /// A desktop with every feature but `without`, and with `screens` screens.
    pub(crate) struct Front {
        pub(crate) without: Vec<Feature>,
        screens: usize,
        import: bool,
        /// What the pages asked for.
        pub(crate) asked: RefCell<Vec<&'static str>>,
    }

    impl Front {
        pub(crate) fn with_all() -> Self {
            Self {
                without: Vec::new(),
                screens: 2,
                import: true,
                asked: RefCell::default(),
            }
        }

        fn bare() -> Self {
            Self {
                without: Feature::ALL.to_vec(),
                screens: 1,
                import: false,
                asked: RefCell::default(),
            }
        }
    }

    impl Clipboard for Front {
        fn copy(&self, _: &str, _: Selection) {}

        fn paste(&self, _: Selection) -> String {
            String::new()
        }
    }

    impl Desktop for Front {
        fn open_url(&self, _: &str) {}
    }

    impl Features for Front {
        fn supports(&self, feature: Feature) -> bool {
            !self.without.contains(&feature)
        }
    }

    impl Screens for Front {
        fn outputs(&self) -> Vec<String> {
            (1..=self.screens).map(|number| format!("DP-{number}")).collect()
        }
    }

    impl Notifications for Front {}
    impl Themes for Front {}
    impl Window for Front {}
    impl GlobalShortcut for Front {}
    impl Startup for Front {}

    impl Surroundings for Front {
        fn services(&self) -> &dyn Services {
            self
        }

        fn fonts(&self) -> Vec<String> {
            self.asked.borrow_mut().push("fonts");
            vec!["Hack".to_string()]
        }

        fn themes(&self) -> Vec<Choice> {
            self.asked.borrow_mut().push("themes");
            vec![Choice::new(settings::SYSTEM_SKIN, "System".to_string())]
        }

        fn shortcuts_text(&self) -> String {
            "Configure Keyboard Shortcuts".to_string()
        }

        fn can_import(&self) -> bool {
            self.import
        }
    }

    /// Settings in memory, by key.
    #[derive(Default)]
    struct Table(RefCell<HashMap<String, String>>);

    impl Store for Table {
        fn read(&self, _: &str, key: &str, default: &str) -> String {
            self.0.borrow().get(key).cloned().unwrap_or_else(|| default.to_string())
        }

        fn write(&self, _: &str, key: &str, value: &str) {
            self.0.borrow_mut().insert(key.to_string(), value.to_string());
        }
    }

    fn rows(front: &Front) -> Vec<Row> {
        IDS.iter()
            .flat_map(|id| page(id, front).unwrap().groups)
            .flat_map(|group| group.rows)
            .collect()
    }

    fn keys(front: &Front) -> Vec<&'static str> {
        rows(front).iter().map(|row| row.key).collect()
    }

    /// What the settings hold for `key` after it was set to `value`.
    fn after(key: &str, value: &str) -> Value {
        let table = Table::default();
        assert!(settings::store(&table, key, value), "{key}");
        Settings::load(&table).to_config_json()[key].clone()
    }

    #[test]
    fn every_setting_has_one_row() {
        let shown = keys(&Front::with_all());
        let unique: HashSet<_> = shown.iter().collect();
        assert_eq!(unique.len(), shown.len(), "a row shows twice");
        let config = Settings::load(&Table::default()).to_config_json();
        let mut hidden: Vec<_> = config
            .as_object()
            .unwrap()
            .keys()
            .filter(|key| !unique.contains(&key.as_str()))
            .collect();
        hidden.sort();
        // The address of the web search is for systems without a choice of their own, and has
        // no row yet.
        assert_eq!(hidden, ["WebSearchUrl"]);
        let others: Vec<_> = shown.into_iter().filter(|key| config.get(key).is_none()).collect();
        assert_eq!(others, ["Autostart", "Shortcuts", "Import", "MarkerHint"]);
    }

    #[test]
    fn every_row_takes_what_its_setting_takes() {
        let config = Settings::load(&Table::default()).to_config_json();
        for row in rows(&Front::with_all()) {
            let (key, value) = (row.key, &config[row.key]);
            match &row.control {
                Control::Switch { .. } => assert!(value.is_boolean(), "{key}"),
                Control::Number { from, to, zero, .. } => {
                    for end in [from, to] {
                        assert_eq!(after(key, &end.to_string()), *end, "{key} at {end}");
                    }
                    assert!(zero.is_empty() || *from == 0, "{key} never shows {zero}");
                }
                Control::Slider { from, to } => {
                    for end in [from, to] {
                        assert_eq!(after(key, &end.to_string()), *end, "{key} at {end}");
                    }
                }
                Control::Choice(choices) | Control::Radio(choices) => {
                    let stored = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_string);
                    assert!(
                        choices.iter().any(|choice| choice.value == stored(value)),
                        "{key} has no choice for its default {value}"
                    );
                    for choice in choices {
                        assert_eq!(stored(&after(key, &choice.value)), choice.value, "{key}");
                    }
                }
                Control::Text | Control::Lines => assert!(value.is_string(), "{key}"),
                Control::Color => assert!(value.as_str().unwrap().starts_with('#'), "{key}"),
                Control::OptionalColor { fallback } => {
                    assert_eq!(value, "", "{key}");
                    assert!(fallback.starts_with('#') && fallback.len() == 7, "{key}");
                }
                Control::Autostart | Control::Shortcuts | Control::Import | Control::Info => {
                    assert!(value.is_null(), "{key} is a setting");
                }
            }
            assert!(!row.label.is_empty() || key == "Skin", "{key} has no label");
        }
    }

    #[test]
    fn the_limits_of_the_numbers_are_those_of_the_settings() {
        for row in rows(&Front::with_all()) {
            let (Control::Number { from, to, .. } | Control::Slider { from, to }) = row.control else {
                continue;
            };
            assert_eq!(after(row.key, &(from - 1).to_string()), from, "{}", row.key);
            assert_eq!(after(row.key, &(to + 1).to_string()), to, "{}", row.key);
        }
    }

    #[test]
    fn a_desktop_sees_only_what_it_has() {
        let all = keys(&Front::with_all());
        let of = |feature| -> Vec<&str> {
            let shown = keys(&Front {
                without: vec![feature],
                ..Front::with_all()
            });
            all.iter().copied().filter(|key| !shown.contains(key)).collect()
        };
        assert_eq!(
            of(Feature::Skins),
            [
                "Skin",
                "HideSkinBorders",
                "BackgroundColor",
                "Translucency",
                "BackgroundColorOpacity"
            ]
        );
        assert_eq!(of(Feature::KeyTables), ["KeyBindings"]);
        assert_eq!(of(Feature::ShortcutDialog), ["Shortcuts"]);
        assert_eq!(of(Feature::ShellIntegration), ["ShellIntegration"]);
        assert_eq!(of(Feature::ColorScheme), ["ColorScheme"]);
        assert_eq!(of(Feature::KeepAbove), ["KeepAbove"]);
        assert_eq!(of(Feature::Autostart), ["Autostart"]);
        assert_eq!(of(Feature::PrimarySelection), ["AutoCopySelection"]);
        assert_eq!(of(Feature::Tray), ["ShowSystrayIcon"]);
        assert_eq!(of(Feature::Blur), ["Blur"]);
        assert_eq!(of(Feature::Placement), ["Position", "Screen"]);
        assert_eq!(of(Feature::Renderer), ["Renderer"]);
        assert_eq!(of(Feature::Hinting), ["FontHinting"]);
        // The welcome asks for it, and the dialog for the shortcuts has it elsewhere.
        assert!(of(Feature::GlobalShortcut).is_empty());
        // With a single screen there is none to choose, also where Kudari places the window.
        let single = keys(&Front {
            screens: 1,
            ..Front::with_all()
        });
        assert!(single.contains(&"Position") && !single.contains(&"Screen"));
    }

    #[test]
    fn a_bare_desktop_gets_every_page_without_empty_groups() {
        let front = Front::bare();
        for id in IDS {
            let page = page(id, &front).unwrap();
            assert_eq!(page.id, id);
            assert!(!page.groups.is_empty(), "{id}");
            assert!(page.groups.iter().all(|group| !group.rows.is_empty()), "{id}");
        }
        let shown = keys(&front);
        // With a single screen there is nothing to choose, and no other terminal to import from.
        assert!(!shown.contains(&"Screen") && !shown.contains(&"Import"));
        // Nobody looks for themes that do not show.
        assert!(!front.asked.borrow().contains(&"themes"));
    }

    #[test]
    fn pages_ask_only_for_what_they_show() {
        let front = Front::with_all();
        assert!(page("window", &front).is_some() && page("security", &front).is_some());
        assert!(front.asked.borrow().is_empty());
        assert!(page("no-such-page", &front).is_none());
        let titles: Vec<_> = titles().into_iter().map(|(id, _)| id).collect();
        assert_eq!(titles, IDS);
    }

    #[test]
    fn screens_count_from_one_after_the_pointer() {
        let rows = rows(&Front::with_all());
        let screen = rows.iter().find(|row| row.key == "Screen").unwrap();
        let Control::Choice(choices) = &screen.control else {
            panic!("{screen:?}");
        };
        let choices: Vec<_> = choices
            .iter()
            .map(|choice| (choice.value.as_str(), choice.text.as_str()))
            .collect();
        assert_eq!(
            choices,
            [("0", "Where the mouse pointer is"), ("1", "DP-1"), ("2", "DP-2")]
        );
    }

    #[test]
    fn choices_store_the_values_that_kudari_knows() {
        // The settings take any text here, and what reads them falls back to the default for one
        // it does not know: a typo would make a choice without effect.
        let values: Vec<(&str, Vec<String>)> = rows(&Front::with_all())
            .into_iter()
            .filter_map(|row| match row.control {
                Control::Choice(choices) => Some((row.key, choices.into_iter().map(|choice| choice.value).collect())),
                _ => None,
            })
            .filter(|(key, _)| !["Screen", "FontFamily", "Shell", "KeyBindings"].contains(key))
            .collect();
        let expected: [(&str, &[&str]); 11] = [
            ("ConfirmClose", &["never", "running", "always"]),
            ("ColorScheme", &["system", "light", "dark"]),
            ("Renderer", &["auto", "gpu", "cpu"]),
            ("OutputFrameRate", &["0", "60", "30"]),
            ("ScrollBarPosition", &["right", "left", "hidden"]),
            ("CursorShape", &["block", "underline", "beam"]),
            ("MiddleClickPaste", &["selection", "clipboard", "none"]),
            ("TripleClick", &["line", "forward"]),
            ("RightClickPaste", &["none", "selection", "clipboard"]),
            (
                "UrlHintsModifier",
                &["none", "ctrl", "alt", "meta", "ctrl+shift", "ctrl+alt", "shift+alt"],
            ),
            ("BellMode", &["notify", "visual", "none"]),
        ];
        assert_eq!(values.len(), expected.len());
        for ((key, values), (expected_key, expected)) in values.iter().zip(expected) {
            assert_eq!(*key, expected_key);
            assert_eq!(values, expected, "{key}");
        }
    }

    #[test]
    fn rows_lock_while_another_setting_is_off() {
        let locked_with = |changes: &[(&str, &str)]| {
            let table = Table::default();
            for (key, value) in changes {
                assert!(settings::store(&table, key, value), "{key}");
            }
            locked(&Settings::load(&table))
        };
        let shown = keys(&Front::with_all());
        // What frees each of the rows, and what locks the two that are free at first.
        let rules = [
            ("KeepAbove", "KeepOpen", "true", "false"),
            ("ProgramsCopyOnlyWithFocus", "ProgramsMayCopy", "true", "false"),
            ("BackgroundColorOpacity", "Translucency", "true", "false"),
            ("ConfirmAgentCommands", "AllowAgentControl", "true", "false"),
            ("FocusBorderColor", "BorderWhenActive", "true", "false"),
            ("BadgeText", "BadgeEnabled", "true", "false"),
            ("BadgeTransparency", "BadgeEnabled", "true", "false"),
            ("Blur", "Opacity", "99", "100"),
        ];
        for (row, by, free, lock) in rules {
            assert!(shown.contains(&row) && shown.contains(&by), "{row} by {by}");
            assert!(!locked_with(&[(by, free)]).contains(&row), "{row} with {by}={free}");
            assert!(locked_with(&[(by, lock)]).contains(&row), "{row} with {by}={lock}");
        }
        let everything: Vec<_> = rules.iter().map(|(_, by, _, lock)| (*by, *lock)).collect();
        assert!(locked_with(&everything).iter().all(|key| shown.contains(key)));
    }

    #[test]
    fn json_has_the_kind_of_each_row_and_note() {
        let page = |id| page(id, &Front::with_all()).unwrap().to_json();
        let find = |page: &Value, key: &str| -> Value {
            page["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| group["rows"].as_array().unwrap())
                .find(|row| row["key"] == key)
                .unwrap()
                .clone()
        };
        let terminal = page("terminal");
        assert_eq!(
            (&terminal["id"], &terminal["title"]),
            (&json!("terminal"), &json!("Terminal"))
        );
        assert_eq!(terminal["groups"][0]["title"], "Font");
        assert_eq!(
            find(&terminal, "FontSize"),
            json!({"key": "FontSize", "label": "Font size:", "description": "", "notes": [],
                "control": "number", "from": 0, "to": 200, "step": 1, "unit": "pt", "zero": "System default"})
        );
        // The places of the sizes stay for the front end, which knows the units of the language.
        let history = find(&terminal, "HistoryLines");
        let notes: Vec<_> = history["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| {
                (
                    note["note"].as_str().unwrap(),
                    note["text"].as_str().unwrap().contains("%1"),
                )
            })
            .collect();
        assert_eq!(
            notes,
            [
                ("history-each", true),
                ("history-all", true),
                ("history-warning", false)
            ]
        );
        assert_eq!(
            find(&terminal, "FontFamily")["choices"][1],
            json!({"value": "Hack", "text": "Hack", "description": ""})
        );
        assert_eq!(find(&terminal, "CursorTextColor")["fallback"], "#000000");
        let kinds = |id| -> Vec<(String, String)> {
            page(id)["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| group["rows"].as_array().unwrap())
                .map(|row| {
                    (
                        row["key"].as_str().unwrap().to_string(),
                        row["control"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        };
        let all: HashMap<_, _> = IDS.into_iter().flat_map(kinds).collect();
        for (key, kind) in [
            ("KeepOpen", "switch"),
            ("Position", "slider"),
            ("Skin", "radio"),
            ("Renderer", "choice"),
            ("EmojiFont", "text"),
            ("Environment", "lines"),
            ("BadgeColor", "color"),
            ("TabColor", "optional-color"),
            ("Autostart", "autostart"),
            ("Shortcuts", "shortcuts"),
            ("Import", "import"),
            ("MarkerHint", "info"),
        ] {
            assert_eq!(all[key], kind, "{key}");
        }
        assert_eq!(find(&page("behavior"), "Autostart")["notes"][0]["note"], "autostart");
        assert_eq!(find(&page("terminal-behavior"), "DropUrlsAsText")["inverted"], true);
    }

    /// The Rust code of a crate without its tests, and without the files that every setting is in.
    fn code(name: &str) -> String {
        let mut folders = vec![format!("{}/../{name}/src", env!("CARGO_MANIFEST_DIR")).into()];
        let mut code = String::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir::<std::path::PathBuf>(folder).unwrap() {
                let path = entry.unwrap().path();
                let known = |file: &str| name == "core" && path.ends_with(file);
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|kind| kind == "rs")
                    && !known("src/settings.rs")
                    && !known("src/pages.rs")
                {
                    let text = std::fs::read_to_string(path).unwrap();
                    code.push_str(text.split("#[cfg(test)]\nmod ").next().unwrap());
                }
            }
        }
        code
    }

    /// Whether `code` has `what` as a whole word.
    fn names(code: &str, what: &str) -> bool {
        code.match_indices(what).any(|(place, _)| {
            let after = code[place + what.len()..].chars().next();
            !after.is_some_and(|next| next.is_alphanumeric() || next == '_')
        })
    }

    #[test]
    fn every_setting_that_an_interface_shows_does_something() {
        let settings = include_str!("settings.rs");
        // The field of each setting, by the lines that read it.
        let start = settings.find("fn from_source(").unwrap();
        let mut fields = HashMap::new();
        let mut field = "";
        for line in settings[start..].split("\n    }\n").next().unwrap().lines() {
            if let Some((name, _)) = line.trim().split_once(": source.") {
                field = name;
            }
            for (key, _) in settings::KEYS
                .iter()
                .filter(|(key, _)| line.contains(&format!("\"{key}\"")))
            {
                fields.insert(*key, field);
            }
        }
        // Those that say something about several settings.
        let methods: Vec<(&str, &str)> = settings
            .split("    pub fn ")
            .skip(1)
            .map(|method| {
                (
                    method.split('(').next().unwrap(),
                    method.split("\n    }\n").next().unwrap(),
                )
            })
            .filter(|(name, _)| !["between", "load", "to_config_json"].contains(name))
            .collect();
        // Most reach the terminals as options, often by other names.
        let options = include_str!("options.rs");
        let start = options.find("fn from_settings_with_keys(").unwrap();
        let passes = options[start..].split("\n    }\n").next().unwrap();
        let mut passed = HashMap::new();
        let mut option = "";
        for line in passes.lines() {
            if let Some((name, _)) = line.trim().split_once(": ") {
                option = name;
            }
            for part in line.split("settings.").skip(1) {
                let end = part.find(|letter: char| !letter.is_alphanumeric() && letter != '_');
                passed.insert(&part[..end.unwrap_or(part.len())], option);
            }
        }
        // To pass a setting on is not to do something with it.
        let core = code("core").replace(passes, "");
        for interface in ["gnome", "cosmic", "macos", "winui"] {
            let own = code(interface);
            // What the two of Linux share with Plasma does its part for each.
            let shared = if matches!(interface, "macos" | "winui") {
                String::new()
            } else {
                code("freedesktop")
            };
            let supports = own.split("fn supports(").nth(1).unwrap();
            let supports = supports.split("\n    }\n").next().unwrap();
            let has = |feature: &Feature| names(supports, &format!("Feature::{feature:?}"));
            let front = Front {
                without: Feature::ALL.into_iter().filter(|feature| !has(feature)).collect(),
                screens: 2,
                import: false,
                asked: RefCell::default(),
            };
            let read = |field: &str| {
                names(&core, &format!(".{field}"))
                    || names(&own, &format!(".{field}"))
                    || names(&shared, &format!(".{field}"))
            };
            let does = |field: &str| {
                read(field)
                    || passed.get(field).is_some_and(|option| read(option))
                    || methods
                        .iter()
                        .any(|(name, method)| names(method, &format!("self.{field}")) && read(name))
            };
            let groups = IDS
                .iter()
                .filter_map(|id| page(id, &front))
                .flat_map(|page| page.groups);
            let shown: Vec<_> = groups
                .flat_map(|group| group.rows)
                .filter_map(|row| fields.get_key_value(row.key))
                .collect();
            assert!(shown.len() > 60, "{interface} shows only {}", shown.len());
            let idle: Vec<_> = shown.iter().filter(|(_, field)| !does(field)).collect();
            assert!(
                idle.is_empty(),
                "{interface} shows settings that nothing reads: {idle:?}"
            );
        }
    }
}
