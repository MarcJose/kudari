// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The surface of an interface in plain Rust with real shells in it: the keys and the mouse do what
//! they do in the Qt interface, and the right parts show. A test binary of its own, as the
//! terminals of a process have one listener, and one test, as they share it.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_cmp,
    reason = "a test"
)]

mod smallest;

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Rgb;
use kudari_core::app::Effect;
use kudari_core::finder::{Finder, Switch};
use kudari_core::fonts::Cell;
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::menus::States;
use kudari_core::options::Options;
use kudari_core::pages::{self, Choice, Control, Surroundings};
use kudari_core::pane::{Geometry, HintFiles, Search};
use kudari_core::preferences::{Preferences, TOGGLE, Values, shortcuts};
use kudari_core::quads::{Layer, Quads};
use kudari_core::render::Rect;
use kudari_core::runner::{Event, Runner, listen};
use kudari_core::services::{Clipboard, Selection, Services};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::{Settings, Store};
use kudari_core::surface::{Motion, Pointer, Shape, Surface, Toolkit, Way, Wheel};
use kudari_core::terminal;
use kudari_core::view::Physical;

use smallest::{BOARD, Blocks, Smallest};

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 420.0;
const BLINK: Duration = Duration::from_millis(100);

/// Where looks for the files of the link numbers report.
static FOUND: Mutex<Vec<(TerminalId, HintFiles)>> = Mutex::new(Vec::new());

/// Its fonts differ only in how many points larger they are.
impl Toolkit for Smallest {
    type Choice = i32;
    type Fonts = Blocks;
    type Sheet = Quads;

    fn choice(&self, _: &Settings, _: &Options, zoom: i32) -> i32 {
        zoom
    }

    fn fonts(&self, _: &i32) -> Blocks {
        Blocks
    }

    fn cell(&self, zoom: &i32, spacing: i32, _: f64) -> Cell {
        Cell {
            width: 9.0 + f64::from(*zoom),
            height: 20.0 + f64::from(spacing),
            ascent: 15.0,
        }
    }

    fn text_size(&self, _: &i32, text: &str) -> (f64, f64) {
        (text.chars().count() as f64 * 9.0, 20.0)
    }

    fn hint_files(&self) -> impl FnOnce(TerminalId, HintFiles) + Send + 'static {
        |terminal, files| FOUND.lock().unwrap().push((terminal, files))
    }

    fn blink(&self) -> Duration {
        BLINK
    }
}

struct Desk {
    surface: Surface<Smallest>,
    events: Receiver<Event>,
    /// What the graphics card has of each terminal: the bands of each layer.
    uploaded: HashMap<TerminalId, [Vec<Vec<u32>>; 4]>,
    /// Whether all of the last frame was drawn.
    whole: bool,
}

/// Uploads what changed, as an interface does.
fn upload(layers: &mut [Vec<Vec<u32>>; 4], quads: &mut Quads) {
    for (layer, bands) in Layer::ALL.into_iter().zip(layers) {
        bands.resize_with(quads.bands(layer), Vec::new);
        for (number, words) in bands.iter_mut().enumerate() {
            if let Some(room) = quads.room(layer, number, words.len() / 6) {
                let anew = words.len() != room * 6;
                words.resize(room * 6, 0);
                quads.write(layer, number, words, anew);
            }
        }
    }
}

type Parts = Vec<Shape<i32>>;

fn at(x: f64, y: f64) -> Motion {
    Motion {
        x,
        y,
        held: Modifiers::NONE,
    }
}

impl Desk {
    fn new() -> Self {
        let (sender, events): (Sender<Event>, _) = channel();
        let sender = Mutex::new(sender);
        listen(
            move |event| {
                let _ = sender.lock().unwrap_or_else(PoisonError::into_inner).send(event);
            },
            &BOARD,
        );
        let front = Smallest::default();
        for (key, value) in [
            ("FirstRun", "false"),
            ("OpenAfterStart", "true"),
            ("KeepOpen", "true"),
            ("Command", "/bin/sh"),
            ("Environment", "PS1=%"),
        ] {
            front.store.write("", key, value);
        }
        front.focus.set(true);
        let mut runner = Runner::new(front);
        runner.start();
        runner.after_show();
        let mut surface = Surface::new(runner);
        surface.set_sides(WIDTH, HEIGHT, 1.0);
        Self {
            surface,
            events,
            uploaded: HashMap::new(),
            whole: false,
        }
    }

    /// What an interface does after each call.
    fn announce(&mut self) -> Vec<Effect> {
        let mut others = Vec::new();
        loop {
            let effect = self.surface.runner.front().shown.borrow_mut().pop_front();
            match effect.map(|effect| self.surface.show(effect)) {
                Some(Some(Effect::Publish | Effect::PublishSettings) | None) => {}
                Some(Some(other)) => others.push(other),
                None => return others,
            }
        }
    }

    fn set(&mut self, key: &str, value: &str) {
        self.surface.runner.set_setting(key, value);
        let told = self
            .surface
            .runner
            .front()
            .shown
            .borrow()
            .contains(&Effect::PublishSettings);
        assert!(told, "a setting named {key}");
        self.announce();
    }

    /// Draws a frame, and gives the terminals in it.
    fn frame(&mut self) -> Vec<(TerminalId, Geometry, (f64, f64))> {
        let mut drawn = Vec::new();
        self.whole = true;
        self.surface.frame(4096, |part| {
            let quads = part.sheet.expect("the glyphs have room");
            upload(self.uploaded.entry(part.terminal).or_default(), quads);
            self.whole &= part.whole;
            drawn.push((part.terminal, part.place, part.corner));
        });
        assert!(!self.surface.take_redraw());
        drawn
    }

    fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            let key = match character {
                '\r' => Key::Return,
                other => Key::Character(other.to_ascii_uppercase()),
            };
            self.surface
                .key(key, Physical::default(), Modifiers::NONE, &character.to_string());
            assert!(self.surface.take_redraw(), "a key shows its answer at once");
            self.announce();
        }
    }

    fn active(&self) -> TerminalId {
        self.surface.active().unwrap()
    }

    fn screen(&self) -> String {
        self.surface.screen_text().unwrap().0
    }

    /// How many corners a frame has over the glyphs of the active terminal, as of the cursor.
    fn corners_over(&mut self) -> usize {
        self.frame();
        let bands = &self.uploaded[&self.active()][3];
        let corners = bands.iter().flat_map(|words| words.chunks(6));
        corners.filter(|corner| corner.iter().any(|word| *word != 0)).count()
    }

    fn act(&mut self, action: &str) {
        let active = self.active();
        assert!(self.surface.action(active, action), "{action}");
    }

    /// Copies what is selected.
    fn selected(&mut self) -> String {
        BOARD.copy("", Selection::Clipboard);
        self.act("edit_copy");
        BOARD.paste(Selection::Clipboard)
    }

    /// Waits for `text` after the prompt, and takes it away.
    fn typed(&mut self, text: &str) {
        let wanted = format!("%{text}");
        self.until(text, |desk| desk.screen().trim_end().ends_with(&wanted));
        self.type_text("\u{15}");
        self.until("an empty line", |desk| desk.screen().trim_end().ends_with('%'));
    }

    /// Waits until nothing changes with the time any more.
    fn rest(&mut self) {
        self.pass(LATER);
        assert_eq!(self.surface.next(Instant::now()), None);
    }

    /// Handles what the terminals report until `done`, and draws.
    fn until(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < end, "timeout: {what}\n{}", self.screen());
            if let Ok(event) = self.events.recv_timeout(Duration::from_millis(20)) {
                self.surface.runner.event(event);
                self.announce();
            }
            self.frame();
        }
        self.frame();
    }

    /// Runs a command and waits for the line `output` at the end of it.
    fn run(&mut self, command: &str, output: &str) {
        self.type_text(&format!("{command}\r"));
        self.until(output, |desk| {
            let text = desk.screen();
            let mut last = text.trim_end().lines().rev();
            last.next() == Some("%") && last.next() == Some(output)
        });
    }

    /// The middle of the first character of `text` on the screen of the active terminal, in the
    /// last line that has it: those before are the commands.
    fn find(&mut self, text: &str) -> (f64, f64) {
        let screen = self.screen();
        let (line, column) = screen
            .lines()
            .enumerate()
            .filter_map(|(line, row)| row.find(text).map(|column| (line, column)))
            .last()
            .unwrap_or_else(|| panic!("{text} in {screen}"));
        let active = self.active();
        let (_, place, corner) = self.frame().into_iter().find(|(id, ..)| *id == active).unwrap();
        let (columns, lines) = terminal::backend(active).unwrap().size();
        let origin = place.origin(columns, lines);
        (
            corner.0 + origin.0 + (column as f64 + 0.5) * place.cell_width,
            corner.1 + origin.1 + (line as f64 + 0.5) * place.cell_height,
        )
    }

    fn click(&mut self, (x, y): (f64, f64), button: MouseButton) -> bool {
        self.surface.pressed(at(x, y), button);
        self.announce();
        let opens = self.surface.released(at(x, y));
        self.announce();
        opens
    }

    /// The fills of `color`.
    fn fills(&self, color: Rgb) -> Vec<Rect> {
        fills(&self.surface.shapes(), color)
    }

    /// Lets the time of what changes with it pass.
    fn pass(&mut self, time: Duration) {
        self.surface.tick(Instant::now() + time);
        self.frame();
    }
}

fn fills(shapes: &Parts, wanted: Rgb) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Fill { rect, color, .. } if *color == wanted => Some(*rect),
            _ => None,
        })
        .collect()
}

fn texts(shapes: &Parts) -> Vec<&str> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// A color that only the part has that a test looks for.
const MARKED: Rgb = Rgb { r: 18, g: 52, b: 86 };
const MARKED_NAME: &str = "#123456";
const LATER: Duration = Duration::from_secs(5);

#[test]
fn the_surface_does_what_the_user_expects() {
    let mut desk = Desk::new();
    desk.until("the prompt", |desk| desk.screen().trim_end().ends_with('%'));
    assert_eq!(desk.frame().len(), 1);

    the_mouse_selects_and_opens_the_menu(&mut desk);
    the_buttons_paste(&mut desk);
    the_actions_of_the_menu_work(&mut desk);
    shift_and_tab_go_back(&mut desk);
    programs_hear_the_mouse_and_the_focus(&mut desk);
    a_link_shows_under_the_pointer(&mut desk);
    the_wheel_scrolls_and_zooms(&mut desk);
    the_history_scrolls_on_after_a_touchpad(&mut desk);
    a_link_with_another_text_shows_its_address(&mut desk);
    a_word_shows_the_color_it_names(&mut desk);
    selected_text_goes_along_with_the_mouse(&mut desk);
    a_selection_scrolls_beyond_the_edge(&mut desk);
    the_scrollbar_keeps_the_marks_of_the_user(&mut desk);
    dropped_files_and_text_arrive(&mut desk);
    a_search_marks_its_matches(&mut desk);
    a_locked_keyboard_lights_up(&mut desk);
    an_input_method_writes_at_the_cursor(&mut desk);
    the_cursor_blinks(&mut desk);
    the_cursor_fades(&mut desk);
    a_hidden_window_frees_its_frames(&mut desk);
    output_keeps_to_its_rate(&mut desk);
    the_numbers_of_links_show(&mut desk);
    split_terminals_have_their_places(&mut desk);
    an_edge_moves_without_new_prompts(&mut desk);
    a_screen_reader_hears_the_output(&mut desk);
    shortcuts_run_their_actions(&mut desk);
    the_settings_change_in_their_window(&mut desk);
}

fn the_mouse_selects_and_opens_the_menu(desk: &mut Desk) {
    desk.run("echo first sec''ond", "first second");
    let word = desk.find("second");
    desk.surface.moved(at(word.0, word.1));
    assert_eq!(desk.surface.pointer(), Pointer::Text);
    for _ in 0..2 {
        assert!(!desk.click(word, MouseButton::Left));
    }
    let active = desk.active();
    assert!(desk.surface.action(active, "edit_copy"));
    assert_eq!(BOARD.paste(Selection::Clipboard), "second");
    assert!(
        !desk.surface.action(active, "edit_find"),
        "the interface has the search bar"
    );

    // The button selects as it moves.
    let start = desk.find("first");
    desk.surface.pressed(at(start.0 - 3.0, start.1), MouseButton::Left);
    desk.surface.moved(at(start.0 + 4.0 * 9.0 + 3.0, start.1));
    assert!(desk.surface.take_redraw());
    desk.surface.released(at(start.0 + 4.0 * 9.0 + 3.0, start.1));
    assert_eq!(desk.selected(), "first");
    // It goes to the primary selection where the desktop has one.
    BOARD.copy("", Selection::Primary);
    for (has, text) in [(false, ""), (true, "first")] {
        desk.surface.runner.front().primary.set(has);
        // A click elsewhere, so that these do not count as one more.
        desk.click((500.0, 300.0), MouseButton::Left);
        desk.surface.pressed(at(start.0 - 3.0, start.1), MouseButton::Left);
        desk.surface.moved(at(start.0 + 4.0 * 9.0 + 3.0, start.1));
        desk.surface.released(at(start.0 + 4.0 * 9.0 + 3.0, start.1));
        assert_eq!(BOARD.paste(Selection::Primary), text);
    }
    desk.surface.runner.front().primary.set(false);

    let copies = |desk: &mut Desk| {
        let menu = desk.surface.menu(word, &[]);
        let entries = menu.as_array().unwrap().clone();
        let copy = entries.into_iter().find(|entry| entry["name"] == "edit_copy").unwrap();
        copy["enabled"] != false
    };
    assert!(desk.click(word, MouseButton::Right), "the menu opens");
    assert!(copies(desk));
    desk.click(word, MouseButton::Left);
    assert!(!copies(desk), "a click selects nothing");

    // A program that has the mouse gets the drag, and the menu tells how to select all the same.
    let hints = |desk: &mut Desk| desk.surface.menu(word, &[]).to_string().contains("Hold Shift");
    assert!(!hints(desk));
    desk.run("printf '\\033[?1002h'; echo ta''ken", "taken");
    assert!(hints(desk));
    desk.run("printf '\\033[?1002l'; echo fr''ee", "free");
    assert!(!hints(desk));
}

fn the_buttons_paste(desk: &mut Desk) {
    let place = (100.0, 100.0);
    BOARD.copy("board", Selection::Clipboard);
    BOARD.copy("primary", Selection::Primary);
    desk.surface.pressed(at(place.0, place.1), MouseButton::Right);
    assert!(
        !desk.surface.released(at(WIDTH + 50.0, place.1)),
        "no menu where the button did not go down"
    );
    for (setting, text) in [("clipboard", "board"), ("selection", "primary")] {
        desk.set("RightClickPaste", setting);
        assert!(!desk.click(place, MouseButton::Right), "it pastes instead");
        desk.typed(text);
        desk.set("MiddleClickPaste", setting);
        assert!(!desk.click(place, MouseButton::Middle));
        desk.typed(text);
    }
    desk.set("RightClickPaste", "none");
}

fn the_actions_of_the_menu_work(desk: &mut Desk) {
    desk.act("edit_paste");
    desk.typed("board");
    desk.act("paste-selection");
    desk.typed("primary");
    desk.run("echo for the act''ions", "for the actions");
    desk.act("edit_select_all");
    let all = desk.selected();
    assert!(all.contains("first second") && all.contains("for the actions"), "{all}");
    desk.act("select-line");
    assert_eq!(desk.selected().trim_end(), "%");
    desk.click((100.0, 100.0), MouseButton::Left);
    // In the selection mode, the keys move.
    desk.act("select-mode");
    desk.type_text("l");
    desk.act("select-mode");
    desk.type_text("typed");
    desk.typed("typed");
}

fn shift_and_tab_go_back(desk: &mut Desk) {
    // The terminal shows what a program gets while the shell reads a line.
    desk.type_text("echo hea''rs; read line\r");
    desk.until("the shell", |desk| desk.screen().trim_end().ends_with("\nhears"));
    desk.surface.key(Key::Tab, Physical::default(), Modifiers::SHIFT, "\t");
    desk.until("the key", |desk| desk.screen().trim_end().ends_with("\n^[[Z"));
    desk.type_text("\r");
    desk.until("the prompt", |desk| desk.screen().trim_end().ends_with("\n%"));
}

fn programs_hear_the_mouse_and_the_focus(desk: &mut Desk) {
    // The terminal shows what a program gets that does nothing with it.
    desk.type_text("printf '\\033[?1000h\\033[?1006h\\033[?1004h'; echo hea''rs; cat\r");
    desk.until("the program", |desk| desk.screen().trim_end().ends_with("\nhears"));
    let place = (100.0, 100.0);
    assert!(desk.click(place, MouseButton::Right), "the menu opens all the same");
    desk.click(place, MouseButton::Left);
    desk.until("the click", |desk| desk.screen().contains("^[[<0;"));
    assert!(!desk.screen().contains("^[[<2;"), "{}", desk.screen());
    desk.surface.focus(false);
    desk.until("the lost focus", |desk| desk.screen().contains("^[[O"));
    desk.surface.focus(true);
    desk.until("the focus", |desk| desk.screen().contains("^[[I"));
    // A shortcut does not reach it.
    for key in [Key::Function(3), Key::Function(4)] {
        desk.surface.key(key, Physical::default(), Modifiers::NONE, "");
        desk.announce();
    }
    desk.until("the key", |desk| desk.screen().contains("^[OS"));
    assert!(!desk.screen().contains("^[OR"), "{}", desk.screen());
    desk.type_text("\u{3}");
    desk.until("the prompt", |desk| desk.screen().trim_end().ends_with("\n%"));
    desk.run("printf '\\033[?1000l\\033[?1006l\\033[?1004l'; echo de''af", "deaf");
}

/// The lines under links.
fn underlines(desk: &Desk) -> usize {
    let line =
        |shape: &&Shape<i32>| matches!(shape, Shape::Fill { rect, alpha, .. } if rect.height <= 1.0 && *alpha >= 1.0);
    desk.surface.shapes().iter().filter(line).count()
}

fn a_link_shows_under_the_pointer(desk: &mut Desk) {
    desk.run("echo see https://example.''org/a now", "see https://example.org/a now");
    let (x, y) = desk.find("example");
    desk.surface.moved(at(WIDTH / 2.0, 1.0));
    desk.frame();
    desk.surface.moved(at(x, y));
    assert_eq!(desk.surface.pointer(), Pointer::Hand);
    assert!(desk.surface.take_redraw());
    assert_eq!(underlines(desk), 1);
    let menu = desk.surface.menu((x, y), &[]).to_string();
    assert!(menu.contains("https://example.org/a"), "{menu}");
    desk.surface.left();
    assert!(desk.surface.take_redraw());
    assert_eq!(underlines(desk), 0);
    // Without the setting, it takes Ctrl, whose key alone is enough.
    desk.set("UnderlineLinks", "false");
    desk.surface.moved(at(x, y));
    assert_eq!((desk.surface.pointer(), underlines(desk)), (Pointer::Text, 0));
    desk.surface
        .key(Key::Other, Physical::default(), Modifiers::CONTROL, "");
    assert_eq!((desk.surface.pointer(), underlines(desk)), (Pointer::Hand, 1));
    desk.surface.key_up(Modifiers::NONE);
    assert_eq!((desk.surface.pointer(), underlines(desk)), (Pointer::Text, 0));
    desk.set("UnderlineLinks", "true");
}

fn a_link_with_another_text_shows_its_address(desk: &mut Desk) {
    let link = |address: &str, text: &str| format!("printf '\\033]8;;{address}\\033\\\\{text}\\033]8;;\\033\\\\\\n'");
    let address = "https://elsewhere.example/a";
    // The size of the terminals still shows after the zoom.
    desk.rest();
    desk.run(&link(address, "sa''fe"), "safe");
    desk.surface.moved(at(WIDTH / 2.0, 1.0));
    desk.frame();
    let place = desk.find("safe");
    desk.surface.moved(at(place.0, place.1));
    assert!(texts(&desk.surface.shapes()).is_empty(), "not at once");
    let now = Instant::now();
    let due = desk.surface.next(now).expect("the address comes");
    assert!(due > now && due <= now + Duration::from_millis(300));
    // On the way over the link, the time goes on.
    desk.surface.moved(at(place.0 + 9.0, place.1));
    assert_eq!(desk.surface.next(now), Some(due));
    desk.surface.tick(due);
    assert_eq!(texts(&desk.surface.shapes()), [address]);
    desk.rest();
    // A long one breaks into lines that lose nothing.
    let long = format!("https://user@elsewhere.example/{}", "a".repeat(85));
    desk.run(&link(&long, "oth''er"), "other");
    let place = desk.find("other");
    desk.surface.moved(at(place.0, place.1));
    desk.pass(LATER);
    let shapes = desk.surface.shapes();
    let shown = texts(&shapes);
    assert!(shown.len() > 1, "{shown:?}");
    assert_eq!(shown.concat(), long);
    desk.surface.left();
    assert!(texts(&desk.surface.shapes()).is_empty());
    // A text that is the address needs no hint.
    desk.run(
        &link("https://same.example", "https://sa''me.example"),
        "https://same.example",
    );
    let place = desk.find("same");
    desk.surface.moved(at(place.0, place.1));
    desk.pass(LATER);
    assert_eq!((desk.surface.pointer(), underlines(desk)), (Pointer::Hand, 1));
    assert!(texts(&desk.surface.shapes()).is_empty());
    desk.surface.left();
}

fn a_word_shows_the_color_it_names(desk: &mut Desk) {
    const TOMATO: Rgb = Rgb { r: 255, g: 99, b: 71 };
    desk.run("echo a tom''ato and more", "a tomato and more");
    let (x, y) = desk.find("tomato");
    desk.surface.moved(at(x, y));
    assert!(desk.surface.take_redraw());
    let [before] = desk.fills(TOMATO)[..] else {
        panic!("one preview");
    };
    // It goes along with the pointer, also within a cell.
    desk.surface.moved(at(x + 1.0, y));
    assert!(desk.surface.take_redraw());
    assert_eq!(desk.fills(TOMATO)[0].x, before.x + 1.0);
    let more = desk.find("more");
    desk.surface.moved(at(more.0, more.1));
    assert!(desk.surface.take_redraw() && desk.fills(TOMATO).is_empty());
    desk.surface.moved(at(x, y));
    desk.surface.left();
    assert!(desk.fills(TOMATO).is_empty());
    desk.set("ColorFilter", "false");
    desk.surface.moved(at(x, y));
    assert!(desk.fills(TOMATO).is_empty());
    desk.set("ColorFilter", "true");
    desk.surface.left();
}

fn selected_text_goes_along_with_the_mouse(desk: &mut Desk) {
    desk.run("echo carry thi''s", "carry this");
    let word = desk.find("this");
    for _ in 0..2 {
        desk.click(word, MouseButton::Left);
    }
    let with = |(x, y), held| Motion { x, y, held };
    let far = (word.0 + 30.0, word.1);
    // Without Ctrl, another selection starts there.
    std::thread::sleep(desk.surface.runner.front().double_click());
    desk.surface
        .pressed(with(word, Modifiers::CONTROL | Modifiers::ALT), MouseButton::Left);
    desk.surface.moved(with(far, Modifiers::CONTROL));
    assert_eq!(desk.surface.take_carried(), None, "Alt starts another selection");
    desk.surface.released(at(far.0, far.1));
    std::thread::sleep(desk.surface.runner.front().double_click());
    for _ in 0..2 {
        desk.click(word, MouseButton::Left);
    }
    desk.surface.pressed(with(word, Modifiers::CONTROL), MouseButton::Left);
    desk.surface.moved(with((word.0 + 3.0, word.1), Modifiers::CONTROL));
    assert_eq!(desk.surface.take_carried(), None, "not yet");
    desk.surface.moved(with(far, Modifiers::CONTROL));
    assert_eq!(desk.surface.take_carried().as_deref(), Some("this"));
    assert_eq!(desk.surface.take_carried(), None, "once");
    // The setting does without Ctrl.
    let press = |desk: &mut Desk| {
        desk.surface.pressed(at(word.0, word.1), MouseButton::Left);
        desk.surface.moved(at(far.0, far.1));
        desk.surface.take_carried()
    };
    desk.set("DragNeedsCtrl", "false");
    assert_eq!(press(desk).as_deref(), Some("this"));
    desk.set("DragNeedsCtrl", "true");
    assert_eq!(press(desk), None);
    desk.surface.released(at(far.0, far.1));
    let active = desk.active();
    desk.surface.action(active, "select-line");
    desk.type_text("\u{15}");
}

fn a_selection_scrolls_beyond_the_edge(desk: &mut Desk) {
    desk.run(
        "i=100; while [ $i -lt 200 ]; do echo roll $i; i=$((i+1)); done",
        "roll 199",
    );
    let first = |desk: &mut Desk| desk.screen().lines().next().unwrap().to_owned();
    let before = first(desk);
    let start = desk.find("roll 199");
    std::thread::sleep(desk.surface.runner.front().double_click());
    desk.surface.pressed(at(start.0, start.1), MouseButton::Left);
    desk.surface.moved(at(start.0, 100.0));
    assert_eq!(first(desk), before, "within the terminal, nothing scrolls");
    // The window stands at the edge of the screen: the pointer gets no further than its first pixel.
    desk.surface.moved(at(start.0, 0.0));
    let number = |line: &str| line.rsplit(' ').next().unwrap().parse::<i32>().unwrap();
    let scroll = |desk: &mut Desk, lines: i32| {
        for _ in 0..lines.abs() {
            let from = number(&first(desk));
            // Something else may be due before.
            while number(&first(desk)) == from {
                let due = desk.surface.next(Instant::now()).expect("the next line");
                desk.surface.tick(due);
            }
            assert_eq!(number(&first(desk)), from + lines.signum(), "one line at a time");
        }
    };
    scroll(desk, -5);
    // Downwards as well.
    desk.surface.moved(at(start.0, HEIGHT + 20.0));
    scroll(desk, 3);
    desk.surface.moved(at(start.0, 0.0));
    scroll(desk, -1);
    desk.surface.released(at(start.0, 0.0));
    desk.rest();
    let active = desk.active();
    assert!(desk.surface.action(active, "edit_copy"));
    let copied = BOARD.paste(Selection::Clipboard);
    assert_eq!(number(copied.lines().nth(1).unwrap()), number(&before) - 2, "{copied}");
    desk.type_text("\u{15}");
    desk.until("the end", |desk| desk.screen().trim_end().ends_with('%'));
}

fn the_scrollbar_keeps_the_marks_of_the_user(desk: &mut Desk) {
    desk.set("MarkerColor", MARKED_NAME);
    desk.set("MarkerSize", "10");
    let x = WIDTH - 5.0;
    let double = |desk: &mut Desk, y| {
        std::thread::sleep(desk.surface.runner.front().double_click());
        desk.click((x, y), MouseButton::Left);
        desk.click((x, y), MouseButton::Left);
        desk.fills(MARKED)
    };
    let one = double(desk, 200.0);
    assert_eq!(one.len(), 1);
    assert!((one[0].y - (200.0 - HEIGHT / 20.0)).abs() < 0.5 && (one[0].height - HEIGHT / 10.0).abs() < 0.5);
    assert_eq!(double(desk, 100.0).len(), 2);
    // Anywhere on it takes it away.
    assert_eq!(double(desk, 215.0).len(), 1);
    assert!(double(desk, 100.0).is_empty());
    std::thread::sleep(desk.surface.runner.front().double_click());
    desk.click((x, 200.0), MouseButton::Left);
    assert!(desk.fills(MARKED).is_empty(), "one click sets none");
    desk.type_text("\u{15}");
}

fn dropped_files_and_text_arrive(desk: &mut Desk) {
    let place = (WIDTH / 2.0, HEIGHT / 2.0);
    let all = std::env::temp_dir().join(format!("kudari-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&all);
    let (from, to) = (all.join("from"), all.join("to"));
    std::fs::create_dir_all(&from).unwrap();
    std::fs::create_dir_all(&to).unwrap();
    let file = from.join("a b");
    std::fs::write(&file, "text").unwrap();
    let path = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    let list = format!(
        "# files\r\nfile://{}\r\nhttps://kudari.example/x\r\n",
        path(&from.join("a%20b"))
    );
    let paths = terminal::dropped(&list);
    assert_eq!(paths, [path(&file), "https://kudari.example/x".into()]);

    desk.surface.drop_text(place, "dropped".into());
    desk.typed("dropped");
    assert_eq!(desk.surface.drop_files(place, vec!["/x\ny".into()]), None);
    assert_eq!(desk.surface.drop_files(place, vec!["/x y".into(), "/z".into()]), None);
    desk.typed("'/x y' '/z'");

    // With the question, a menu says what becomes of them.
    desk.run(&format!("cd '{}' && echo in''side", path(&to)), "inside");
    desk.set("DropUrlsAsText", "false");
    let ask = |desk: &mut Desk, dropped: &std::path::Path, what: &str| {
        let menu = desk.surface.drop_files(place, vec![path(dropped)]).expect("a menu");
        let entry = menu.as_array().unwrap().iter().find(|entry| entry["what"] == what);
        let entry = entry.unwrap_or_else(|| panic!("no {what} in {menu}")).clone();
        assert!(desk.surface.runner.pick(&entry, None).is_none());
        desk.announce();
    };
    ask(desk, &file, "paste");
    desk.until("the path", |desk| desk.screen().trim_end().ends_with("from/a b'"));
    desk.type_text("\u{15}");
    ask(desk, &file, "copy");
    desk.until("the copy", |_| to.join("a b").exists());
    ask(desk, &file, "link");
    desk.until("the link", |_| to.join("a b (1)").is_symlink());
    ask(desk, &file, "cancel");
    ask(desk, &file, "move");
    desk.until("the move", |_| to.join("a b (2)").exists() && !file.exists());
    let menu = desk
        .surface
        .drop_files(place, vec!["https://kudari.example/x".into()])
        .unwrap();
    assert!(!menu.to_string().contains("copy"), "an address is no file: {menu}");
    // What does not work, the user hears about.
    ask(desk, &from.join("gone"), "copy");
    desk.until("the news", |desk| {
        let told = desk.surface.runner.front().told.borrow();
        told.iter().any(|text| text.contains("from/gone"))
    });
    ask(desk, &from, "change");
    desk.run("pwd | sed s/.*kudari-drop-[0-9]*//", "/from");
    // Nothing goes into a terminal whose keyboard is locked.
    desk.surface.runner.trigger("toggle-session-keyboard-input", true);
    desk.announce();
    assert_eq!(desk.surface.drop_files(place, vec!["/x".into()]), None);
    desk.surface.runner.trigger("toggle-session-keyboard-input", false);
    desk.announce();
    desk.set("DropUrlsAsText", "true");
    desk.run("cd / && echo ba''ck", "back");
    let _ = std::fs::remove_dir_all(&all);
}

/// The handles of the scrollbars: round fills.
fn handles(desk: &Desk) -> Vec<Rect> {
    let round = |shape: Shape<i32>| match shape {
        Shape::Fill { rect, radius, .. } if radius > 0.0 && rect.width < 10.0 => Some(rect),
        _ => None,
    };
    desk.surface.shapes().into_iter().filter_map(round).collect()
}

fn the_wheel_scrolls_and_zooms(desk: &mut Desk) {
    assert_eq!(handles(desk), [], "nothing to scroll");
    desk.run("i=0; while [ $i -lt 60 ]; do i=$((i+1)); echo line $i; done", "line 60");
    let at_end = handles(desk)[0];
    assert!(
        (at_end.x - (WIDTH - 10.5 - 1.0)).abs() < 0.01,
        "right of the text: {at_end:?}"
    );
    assert!((at_end.y + at_end.height - (HEIGHT - 2.0)).abs() < 1.0, "{at_end:?}");

    desk.surface.turned(at(100.0, 100.0), Wheel::Angle(120));
    desk.frame();
    assert!(!desk.screen().contains("line 60"));
    assert!(handles(desk)[0].y < at_end.y);
    let marks = |desk: &Desk| {
        let shapes = desk.surface.shapes();
        let mark = |shape: &&Shape<i32>| matches!(shape, Shape::Fill { rect, .. } if rect.width == 3.0);
        shapes.iter().filter(mark).count()
    };
    assert_eq!(marks(desk), 1, "the lines that came in");
    let next = desk.surface.next(Instant::now()).expect("the end of the mark");
    assert!(next <= Instant::now() + Duration::from_millis(250));
    desk.pass(LATER);
    assert_eq!(marks(desk), 0);

    let bar = WIDTH - 10.0;
    let lines_up = |desk: &Desk| {
        let backend = terminal::backend(desk.active()).unwrap();
        backend.lock().grid().display_offset()
    };
    desk.set("HighlightScrolledLines", "false");
    desk.surface.turned(at(bar, 100.0), Wheel::Angle(-120));
    assert_eq!((lines_up(desk), marks(desk)), (0, 0), "also over the scrollbar");
    desk.surface.turned(at(100.0, 100.0), Wheel::Pixels(40));
    assert_eq!(lines_up(desk), 2, "as far as the fingers went");
    desk.set("HighlightScrolledLines", "true");

    // The handle grows under the pointer.
    desk.surface.moved(at(400.0, 100.0));
    desk.frame();
    desk.surface.moved(at(bar, 100.0));
    assert!(desk.surface.take_redraw());
    assert_eq!(handles(desk)[0].width, 6.0);
    desk.surface.pressed(at(bar, HEIGHT / 2.0), MouseButton::Left);
    desk.frame();
    let middle = handles(desk)[0];
    let off = middle.y + middle.height / 2.0 - HEIGHT / 2.0;
    assert!(off.abs() < 10.0, "the handle goes under the pointer: {off}");

    // A press on the scrollbar goes there, and the handle is thicker as long as it is held.
    desk.surface.pressed(at(bar, 1.0), MouseButton::Left);
    desk.frame();
    let held = handles(desk)[0];
    assert_eq!((held.width, held.y), (6.0, 2.0));
    desk.surface.moved(at(400.0, HEIGHT));
    desk.frame();
    assert!(desk.screen().contains("line 60"), "also beside it");
    assert_eq!(handles(desk)[0].width, 6.0, "also there");
    desk.surface.released(at(400.0, HEIGHT));
    desk.surface.moved(at(400.0, 100.0));
    assert!((handles(desk)[0].width - 2.0).abs() < 0.01);

    desk.set("ScrollBarPosition", "left");
    assert!(handles(desk)[0].x < 21.0);
    assert!(desk.frame()[0].2.0 > 20.0, "the text is beside it");
    desk.set("ScrollBarPosition", "right");

    let columns = |desk: &Desk| terminal::backend(desk.active()).unwrap().size().0;
    let before = columns(desk);
    let zoom = |desk: &mut Desk, angle| {
        let held = Modifiers::CONTROL;
        desk.surface.turned(
            Motion {
                held,
                ..at(100.0, 100.0)
            },
            Wheel::Angle(angle),
        );
        desk.announce();
        desk.frame()[0].1.cell_width
    };
    desk.set("WheelZoom", "false");
    assert_eq!(zoom(desk, 120), 9.0);
    desk.set("WheelZoom", "true");
    assert!(zoom(desk, 120) > 9.0);
    assert!(columns(desk) < before);
    assert!((zoom(desk, -120) - 9.0).abs() < 0.01);
    assert_eq!(columns(desk), before);

    // The size of the cells follows the settings, with nothing else to change for the app.
    desk.surface.runner.set_setting("LineSpacing", "2");
    desk.surface.runner.front().shown.borrow_mut().clear();
    desk.surface.apply_settings();
    assert_eq!(desk.frame()[0].1.cell_height, 22.0);
    desk.set("LineSpacing", "0");

    // A long history leaves the handle its size.
    desk.run(
        "i=0; while [ $i -lt 3000 ]; do i=$((i+1)); echo line $i; done",
        "line 3000",
    );
    let short = handles(desk)[0];
    assert_eq!(short.height, 30.0);
    assert!(short.y + short.height <= HEIGHT - 2.0, "{short:?}");
    desk.act("clear-scrollback");
    desk.frame();
    assert_eq!(handles(desk), []);
    desk.run("i=0; while [ $i -lt 60 ]; do i=$((i+1)); echo line $i; done", "line 60");
}

fn the_history_scrolls_on_after_a_touchpad(desk: &mut Desk) {
    let up = |desk: &Desk| {
        let backend = terminal::backend(desk.active()).unwrap();
        backend.lock().grid().display_offset()
    };
    let fling = |desk: &mut Desk, speed| desk.surface.flung(at(100.0, 100.0), speed);
    desk.rest();
    assert_eq!(up(desk), 0);
    // 1580 pixels a second come to 395 in the end, which are 19 lines.
    fling(desk, 1580.0);
    let start = Instant::now();
    let next = desk.surface.next(start).expect("the next frame");
    assert!(next <= start + Duration::from_millis(16));
    desk.pass(Duration::from_millis(100));
    let first = up(desk);
    assert!((5..12).contains(&first), "{first}");
    desk.pass(LATER);
    assert_eq!(up(desk), 19);
    desk.pass(2 * LATER);
    assert_eq!(up(desk), 19, "it stays there");

    // Whatever the user does then holds it.
    let holds: [fn(&mut Desk); 4] = [
        |desk| desk.surface.touched_pad(),
        |desk| desk.surface.turned(at(100.0, 100.0), Wheel::Pixels(-1)),
        |desk| desk.surface.touched(Modifiers::NONE),
        |desk| {
            desk.click((100.0, 100.0), MouseButton::Left);
        },
    ];
    for hold in holds {
        fling(desk, -1600.0);
        hold(desk);
        desk.pass(LATER);
        assert_eq!(up(desk), 19);
    }
    let held = Modifiers::CONTROL;
    desk.surface.flung(
        Motion {
            held,
            ..at(100.0, 100.0)
        },
        -1600.0,
    );
    desk.pass(LATER);
    assert_eq!(up(desk), 19, "with Ctrl, the fingers zoomed");
    // The end of the history ends it as well.
    fling(desk, -16000.0);
    desk.pass(LATER);
    assert_eq!(up(desk), 0);
    let mut later = desk.surface.next(Instant::now()).into_iter();
    assert!(later.all(|next| next > Instant::now() + Duration::from_millis(50)));

    // Nor does it go on for a program that takes the wheel.
    desk.type_text("printf '\\033[?1000h'; echo ta''kes; read x\r");
    desk.until("the program", |desk| desk.screen().trim_end().ends_with("\ntakes"));
    fling(desk, 1600.0);
    desk.pass(LATER);
    assert_eq!(up(desk), 0);
    desk.type_text("\r");
    desk.run("printf '\\033[?1000l'; echo le''aves", "leaves");
}

fn a_search_marks_its_matches(desk: &mut Desk) {
    desk.rest();
    desk.set("SearchLineColor", MARKED_NAME);
    let active = desk.active();
    let how = Search {
        highlight_all: true,
        ..Search::default()
    };
    let mut find = |text, way| desk.surface.find(active, text, how, way);
    assert_eq!(find("no such text", Way::Backwards), Some(false));
    assert_eq!(find("line 5", Way::Typed), Some(true));
    // The line itself, and those from 50 to 59.
    assert_eq!(desk.fills(MARKED).len(), 11);
    assert_eq!(desk.surface.find(active, "", how, Way::Typed), Some(true));
    assert_eq!(desk.fills(MARKED).len(), 0);
    let number = Search {
        regular_expression: true,
        ..how
    };
    let mut next = |way| {
        assert_eq!(desk.surface.find(active, r"line 5\d", number, way), Some(true));
        desk.selected()
    };
    // On from the one that the typed pattern found.
    let (last, before) = (next(Way::Backwards), next(Way::Backwards));
    assert_eq!((last.as_str(), before.as_str()), ("line 58", "line 57"));
    assert_eq!(next(Way::Forwards), last);

    // Output brings new places, though not at once.
    desk.surface.find(active, "line 5", how, Way::Forwards);
    desk.run("echo lin''e 500", "line 500");
    // The screen can have the line before the surface hears of it.
    desk.until("a look for them", |desk| desk.surface.next(Instant::now()).is_some());
    let next = desk.surface.next(Instant::now()).unwrap();
    assert!(next <= Instant::now() + Duration::from_millis(250));
    desk.surface.tick(next);
    assert_eq!(desk.fills(MARKED).len(), 12);
    assert_eq!(desk.surface.next(Instant::now()), None, "they stay until there is more");
    desk.surface.end_search(active);
    assert_eq!(desk.fills(MARKED).len(), 0);

    // The same with the bar of an interface, which keeps the text and the switches.
    let mut bar = Finder::new(active);
    bar.typed(&mut desk.surface, "LINE 57".into());
    assert!(!bar.failed && bar.is_on(Switch::Highlight));
    assert_eq!(desk.selected(), "line 57");
    bar.switch(&mut desk.surface, Switch::Case);
    assert!(bar.failed, "now in capitals only");
    bar.switch(&mut desk.surface, Switch::Expression);
    bar.typed(&mut desk.surface, r"line 5[67]".into());
    assert!(!bar.failed);
    let first = desk.selected();
    bar.find(&mut desk.surface, Way::Backwards);
    assert!(!bar.failed);
    assert_ne!(desk.selected(), first);
    bar.typed(&mut desk.surface, String::new());
    assert!(!bar.failed, "nothing to look for");
    desk.surface.end_search(active);
}

fn a_locked_keyboard_lights_up(desk: &mut Desk) {
    // No page of the settings has this one.
    let store = &desk.surface.runner.front().store;
    store.write("", "KeyboardInputBlockIndicatorColor", MARKED_NAME);
    desk.surface.runner.reload_settings();
    desk.announce();
    desk.surface.runner.trigger("toggle-session-keyboard-input", true);
    desk.announce();
    let before = desk.screen();
    desk.surface.key(Key::Other, Physical::default(), Modifiers::SHIFT, "");
    assert_eq!(desk.fills(MARKED).len(), 0, "a modifier alone types nothing");
    desk.type_text("x");
    desk.surface.dropped("dropped");
    let whole = desk.fills(MARKED);
    assert_eq!(whole.len(), 1);
    assert!((whole[0].width - WIDTH).abs() < 0.01, "with its scrollbar");
    desk.pass(LATER);
    assert_eq!(desk.fills(MARKED).len(), 0);
    desk.surface.runner.trigger("toggle-session-keyboard-input", false);
    desk.announce();
    assert_eq!(desk.screen(), before);

    // What the app asks to light up stays until it ends.
    let active = desk.active();
    let count = |desk: &Desk| desk.surface.shapes().len();
    let plain = count(desk);
    desk.surface.highlight(active, true);
    desk.pass(LATER);
    assert_eq!(count(desk), plain + 1);
    desk.surface.remove_highlight();
    assert_eq!(count(desk), plain);
    desk.rest();
    desk.surface.highlight(active, false);
    assert_eq!(count(desk), plain + 1);
    assert!(desk.surface.next(Instant::now()).is_some(), "it ends");
    desk.pass(LATER);
    assert_eq!(count(desk), plain);
    for (time, more) in [("0", 0), ("250", 1)] {
        let store = &desk.surface.runner.front().store;
        store.write("", "TerminalHighlightDuration", time);
        desk.surface.runner.reload_settings();
        desk.announce();
        desk.surface.highlight(active, false);
        assert_eq!(count(desk), plain + more);
    }
    desk.rest();
}

fn an_input_method_writes_at_the_cursor(desk: &mut Desk) {
    let cursor = desk.surface.cursor().unwrap();
    assert_eq!((cursor.width, cursor.height), (9.0, 20.0));
    desk.surface.compose("ka");
    assert!(desk.surface.take_redraw());
    let shapes = desk.surface.shapes();
    assert_eq!(texts(&shapes), ["ka"]);
    let place = shapes.iter().find_map(|shape| match shape {
        Shape::Text { place, .. } => Some(*place),
        _ => None,
    });
    assert_eq!(place, Some((cursor.x, cursor.y)));
    desk.surface.compose("");
    assert!(texts(&desk.surface.shapes()).is_empty());
    desk.surface.commit("composed");
    desk.until("the composed text", |desk| {
        desk.screen().trim_end().ends_with("%composed")
    });
    let after = desk.surface.cursor().unwrap();
    assert!((after.x - cursor.x - 8.0 * 9.0).abs() < 0.01, "{after:?}");
    desk.type_text("\u{15}");
}

fn the_cursor_blinks(desk: &mut Desk) {
    desk.rest();
    let shown = desk.corners_over();
    desk.set("BlinkingCursor", "true");
    desk.frame();
    let now = Instant::now();
    let next = desk.surface.next(now).expect("the cursor hides");
    assert!(next <= now + BLINK);
    desk.until("a hidden cursor", |desk| desk.corners_over() < shown);
    desk.until("the cursor again", |desk| desk.corners_over() == shown);
    // It stays while someone types.
    for _ in 0..5 {
        std::thread::sleep(BLINK / 3);
        let now = Instant::now();
        desk.surface.key(Key::Other, Physical::default(), Modifiers::SHIFT, "");
        assert!(desk.surface.next(Instant::now()).unwrap() >= now + BLINK);
    }
    desk.surface.set_foreground(false);
    assert_eq!(desk.surface.next(now), None, "not without the keyboard");
    desk.surface.set_foreground(true);
    desk.set("BlinkingCursor", "false");
    desk.frame();
}

fn the_cursor_fades(desk: &mut Desk) {
    desk.set("AnimatedCursor", "true");
    desk.set("BlinkingCursor", "true");
    let over = |desk: &mut Desk| {
        desk.frame();
        desk.uploaded[&desk.active()][3].clone()
    };
    desk.frame();
    let now = Instant::now();
    assert!(desk.surface.next(now).expect("the next step") < now + BLINK / 2);
    // It fades in steps, and does not only come and go.
    let looks = std::cell::RefCell::new(Vec::new());
    desk.until("a cursor that fades", |desk| {
        let look = over(desk);
        if !looks.borrow().contains(&look) {
            looks.borrow_mut().push(look);
        }
        looks.borrow().len() > 3
    });
    desk.surface.set_foreground(false);
    assert_eq!(desk.surface.next(now), None);
    desk.surface.set_foreground(true);
    desk.set("BlinkingCursor", "false");
    desk.set("AnimatedCursor", "false");
    desk.frame();
}

fn a_hidden_window_frees_its_frames(desk: &mut Desk) {
    let hours = |hours: u64| Instant::now() + Duration::from_secs(3600 * hours);
    desk.frame();
    assert!(!desk.surface.poll(hours(1)), "not while it shows");
    let toggle = |desk: &mut Desk| {
        desk.surface.runner.toggle_window();
        desk.announce();
    };
    toggle(desk);
    desk.set("ReleaseGraphicsAfter", "0");
    assert!(!desk.surface.poll(hours(2)) && !desk.surface.poll(hours(3)), "never");
    toggle(desk);
    desk.surface.poll(hours(4));
    toggle(desk);
    desk.set("ReleaseGraphicsAfter", "60");
    let hidden = hours(5);
    assert!(!desk.surface.poll(hidden));
    assert!(!desk.surface.poll(hidden + Duration::from_secs(59)));
    assert!(desk.surface.poll(hidden + Duration::from_secs(60)));
    assert!(!desk.surface.poll(hidden + Duration::from_secs(90)), "once");
    toggle(desk);
    assert!(!desk.surface.poll(Instant::now()));
    // The interface has nothing of the frames left.
    let mut whole = Vec::new();
    desk.surface.frame(u32::MAX, |drawn| whole.push(drawn.whole));
    assert_eq!(whole, [true]);
    desk.surface.frame(u32::MAX, |drawn| whole.push(drawn.whole));
    assert_eq!(whole, [true, false]);
    desk.surface.forget();
    desk.frame();
}

fn output_keeps_to_its_rate(desk: &mut Desk) {
    desk.set("OutputFrameRate", "1");
    desk.pass(LATER);
    // Once the last key is long enough ago, its output is no echo any more.
    desk.until("output that waits", |desk| {
        desk.surface.take_redraw();
        let active = desk.active();
        desk.surface.output(active);
        !desk.surface.take_redraw()
    });
    let now = Instant::now();
    let due = desk.surface.next(now).expect("the frame comes later");
    assert!(due > now && due <= now + Duration::from_secs(1));
    desk.surface.tick(due);
    assert!(desk.surface.take_redraw());
    assert_eq!(desk.surface.next(now), None);
    // The answer to a key does not wait.
    desk.frame();
    desk.surface.key(Key::Other, Physical::default(), Modifiers::SHIFT, "");
    desk.surface.take_redraw();
    let active = desk.active();
    desk.surface.output(active);
    assert!(desk.surface.take_redraw());
    desk.set("OutputFrameRate", "0");

    desk.frame();
    desk.frame();
    assert!(!desk.whole, "nothing new");
    desk.surface.forget();
    assert!(desk.surface.take_redraw());
    desk.frame();
    assert!(desk.whole, "the graphics card has nothing any more");
}

fn the_numbers_of_links_show(desk: &mut Desk) {
    desk.set("UrlHintsModifier", "ctrl+alt");
    desk.run("cd /; echo file /et''c/passwd", "file /etc/passwd");
    let held = Modifiers::CONTROL | Modifiers::ALT;
    FOUND.lock().unwrap().clear();
    desk.surface.key(Key::Other, Physical::default(), held, "");
    desk.until("a look for files", |_| !FOUND.lock().unwrap().is_empty());
    let (terminal, files) = FOUND.lock().unwrap().remove(0);
    assert_eq!(terminal, desk.active());
    let before = desk.corners_over();
    desk.surface.hint_files(terminal, files);
    assert!(desk.surface.take_redraw());
    assert!(desk.corners_over() > before, "the file has a number");
    desk.surface.key_up(Modifiers::NONE);
    assert!(desk.surface.take_redraw(), "the numbers go away");
    desk.surface.key_up(Modifiers::NONE);
    assert!(!desk.surface.take_redraw());
    desk.set("UrlHintsModifier", "none");
}

fn split_terminals_have_their_places(desk: &mut Desk) {
    let first = desk.active();
    desk.run("echo https://example.''org/b", "https://example.org/b");
    let link = desk.find("example");
    desk.surface.runner.trigger("split-left-right", true);
    desk.announce();
    let drawn = desk.frame();
    let second = desk.active();
    assert_ne!(first, second);
    let corner = |drawn: &[(TerminalId, Geometry, (f64, f64))], terminal| {
        drawn.iter().find(|(id, ..)| *id == terminal).unwrap().2.0
    };
    assert_eq!(drawn.len(), 2);
    let right = corner(&drawn, second);
    assert!(right > WIDTH / 3.0 && corner(&drawn, first) < 1.0);
    desk.until("the second prompt", |desk| desk.screen().trim_end().ends_with('%'));

    let black = Rgb { r: 0, g: 0, b: 0 };
    assert_eq!(desk.fills(black), []);
    let splitters = desk.surface.shapes().into_iter();
    let splitters = splitters.filter(|shape| matches!(shape, Shape::Fill { alpha: 0.25, .. }));
    assert_eq!(splitters.count(), 1);
    desk.run("echo on the rig''ht", "on the right");
    let word = desk.find("right");
    for _ in 0..2 {
        desk.click(word, MouseButton::Left);
    }
    assert_eq!(desk.selected(), "right");
    desk.rest();
    desk.surface.compose("ka");
    assert_eq!(texts(&desk.surface.shapes()), ["ka"], "only where the cursor is");
    desk.surface.compose("");
    let plain = desk.surface.shapes().len();
    desk.surface.highlight(first, true);
    assert_eq!(desk.surface.shapes().len(), plain + 1, "only the one");
    desk.surface.remove_highlight();
    desk.surface.moved(at(link.0, link.1));
    assert_eq!(underlines(desk), 1);
    desk.surface.moved(at(word.0, word.1));
    assert_eq!(underlines(desk), 0);

    desk.set("DimInactive", "true");
    desk.set("BorderWhenActive", "true");
    desk.set("FocusBorderColor", MARKED_NAME);
    let black = desk.fills(black);
    assert!(black.len() == 1 && black[0].x < 1.0, "the first one is dim: {black:?}");
    let frames = |desk: &Desk| {
        let frame = |shape| match shape {
            Shape::Frame { rect, color: MARKED } => Some(rect.x),
            _ => None,
        };
        desk.surface.shapes().into_iter().filter_map(frame).collect::<Vec<_>>()
    };
    assert_eq!(frames(desk), [right]);
    desk.surface.set_foreground(false);
    assert!(frames(desk).is_empty(), "another window has the keyboard");
    desk.surface.set_foreground(true);
    desk.set("DimInactive", "false");
    desk.set("BorderWhenActive", "false");

    // A splitter moves with the pointer, and the programs get their size once it stands.
    let columns = |terminal| terminal::backend(terminal).unwrap().size().0;
    let before = (columns(first), columns(second));
    let splitter = right - 1.0;
    // The size that the first one got with the split shows no longer.
    desk.pass(LATER);
    desk.surface.moved(at(splitter, 50.0));
    assert_eq!(desk.surface.pointer(), Pointer::LeftRight);
    desk.surface.pressed(at(splitter, 50.0), MouseButton::Left);
    for step in 1..=90 {
        desk.surface.moved(at(splitter - f64::from(step), 50.0));
        desk.announce();
    }
    assert!((corner(&desk.frame(), second) - (right - 90.0)).abs() < 1.5);
    assert_eq!((columns(first), columns(second)), before);
    assert!(texts(&desk.surface.shapes()).is_empty());
    desk.surface.released(at(splitter - 90.0, 50.0));
    assert_eq!((columns(first), columns(second)), (before.0 - 10, before.1 + 10));
    let label = format!("{} \u{d7} 20", before.1 + 10);
    let shapes = desk.surface.shapes();
    assert!(texts(&shapes).contains(&label.as_str()), "{:?}", texts(&shapes));
    desk.pass(LATER);
    assert!(texts(&desk.surface.shapes()).is_empty());

    // One that the mouse loses stops.
    desk.surface.pressed(at(splitter - 90.0, 50.0), MouseButton::Left);
    desk.surface.moved(at(splitter - 180.0, 50.0));
    desk.announce();
    desk.surface.let_go();
    assert_eq!(columns(first), before.0 - 20);
    desk.surface.moved(at(splitter, 60.0));
    desk.announce();
    assert_eq!(columns(first), before.0 - 20);

    desk.click((50.0, 50.0), MouseButton::Left);
    assert_eq!(desk.active(), first, "a click gives the keyboard");
    desk.surface.moved(at(50.0, 50.0));
    desk.surface.moved(at(WIDTH - 100.0, 50.0));
    desk.announce();
    assert_eq!(desk.active(), first, "the pointer alone does not");
    desk.set("FocusFollowsMouse", "true");
    desk.surface.moved(at(50.0, 50.0));
    desk.surface.moved(at(WIDTH - 100.0, 50.0));
    desk.announce();
    assert_eq!(desk.active(), second, "but with the setting");
    desk.set("FocusFollowsMouse", "false");
    desk.surface.runner.update(|app| app.close_terminal(second));
    desk.announce();
    assert_eq!((desk.active(), desk.frame().len()), (first, 1));
}

fn a_screen_reader_hears_the_output(desk: &mut Desk) {
    /// Runs a command after a pause, and waits until its output is said.
    fn said(desk: &mut Desk, command: &str) -> String {
        desk.type_text(command);
        desk.until(command, |desk| desk.screen().trim_end().ends_with(command));
        // The terminal may still have to tell of the last keys.
        while let Ok(event) = desk.events.recv_timeout(Duration::from_millis(200)) {
            desk.surface.runner.event(event);
            desk.announce();
            desk.frame();
        }
        // Nothing but what there is to say changes with the time.
        desk.pass(LATER);
        assert!(desk.surface.next(Instant::now()).is_some(), "or nobody asks in time");
        let typed = |desk: &Desk| desk.surface.reading(desk.active()).unwrap().typed;
        assert!(typed(desk), "which the reader is told");
        let pause = Instant::now() + LATER;
        assert_eq!(desk.surface.heard(pause), None, "the reader says the keys itself");
        assert!(!typed(desk));
        desk.type_text("\r");
        let mut said = String::new();
        let end = Instant::now() + Duration::from_secs(20);
        while !said.contains("done") {
            assert!(Instant::now() < end, "only {said:?} is said");
            if let Ok(event) = desk.events.recv_timeout(Duration::from_millis(20)) {
                desk.surface.runner.event(event);
                desk.announce();
            }
            desk.frame();
            said.extend(desk.surface.heard(Instant::now()));
        }
        said
    }
    let late = || Instant::now() + LATER;
    desk.run("echo before", "before");
    assert_eq!(desk.surface.heard(late()), None, "nobody listens");
    desk.surface.listen(true);
    assert_eq!(desk.surface.heard(late()), None, "what was there is not new");
    desk.rest();
    let heard = said(desk, "echo one; echo do''ne");
    assert!(
        heard.trim_start().starts_with("one\ndone"),
        "{heard:?} without the keys"
    );
    let id = desk.active();
    let reading = desk.surface.reading(id).unwrap();
    let (line, character) = reading.cursor.unwrap();
    assert_eq!((reading.lines[line].as_str(), character), ("%", 1), "after the prompt");
    assert_eq!(reading.lines[line - 1], "done");
    assert_eq!(reading.selection, None);
    assert_eq!(desk.surface.shown().collect::<Vec<_>>(), [id]);
    // A place that a screen reader points at is that of the character.
    let (x, y) = desk.find("done");
    let (_, place, _) = desk.frame()[0];
    let line = reading.lines.iter().rposition(|line| line == "done").unwrap();
    assert_eq!(reading.columns[line], [0, 1, 2, 3, 4]);
    let half = (place.cell_width / 2.0, place.cell_height / 2.0);
    let wanted = (x - half.0, y - half.1 - line as f64 * place.cell_height);
    assert_eq!((reading.corner, reading.cell), (wanted, (half.0 * 2.0, half.1 * 2.0)));
    let (columns, lines) = terminal::backend(id).unwrap().size();
    let all = (columns as f64 * place.cell_width, lines as f64 * place.cell_height);
    assert_eq!(reading.size, all);
    desk.act("edit_select_all");
    assert_eq!(desk.surface.reading(id).unwrap().selection.unwrap().0, (0, 0));
    desk.click((300.0, 5.0), MouseButton::Left);
    // A blank before the cursor is text as well.
    desk.type_text(" ");
    let blank = |desk: &mut Desk| {
        let reading = desk.surface.reading(id).unwrap();
        let (line, character) = reading.cursor.unwrap();
        reading.lines[line] == "% " && character == 2
    };
    desk.until("the blank", blank);
    // Another program has the keyboard meanwhile.
    desk.surface.focus(false);
    assert_eq!(desk.surface.heard(late()), None);
    desk.run("echo away", "away");
    desk.surface.focus(true);
    assert_eq!(desk.surface.heard(late()), None);
    let heard = said(desk, "echo do''ne");
    assert!(!heard.contains("away"), "{heard:?}");
    desk.surface.listen(false);
    desk.run("echo after", "after");
    assert_eq!(desk.surface.heard(late()), None);
    desk.rest();
}

fn an_edge_moves_without_new_prompts(desk: &mut Desk) {
    let lines = |desk: &Desk| terminal::backend(desk.active()).unwrap().size().1;
    let before = lines(desk);
    desk.surface.drag_edge(true);
    desk.surface.set_sides(WIDTH, HEIGHT + 100.0, 1.0);
    desk.announce();
    assert_eq!(lines(desk), before);
    desk.surface.drag_edge(false);
    assert_eq!(lines(desk), before + 5);
    desk.surface.tick(Instant::now() + LATER);
    let now = Instant::now();
    desk.surface.set_sides(WIDTH, HEIGHT, 1.0);
    desk.announce();
    assert_eq!(lines(desk), before);
    assert_eq!(texts(&desk.surface.shapes()).len(), 1, "the new size");
    let end = desk.surface.next(now).expect("it goes away");
    assert!(end >= now + Duration::from_secs(1));
    desk.rest();
    desk.set("ShowSizeHint", "false");
    desk.surface.set_sides(WIDTH, HEIGHT - 40.0, 1.0);
    assert_eq!(lines(desk), before - 2);
    assert!(texts(&desk.surface.shapes()).is_empty());
    desk.surface.set_sides(WIDTH, HEIGHT, 1.0);
    desk.set("ShowSizeHint", "true");
    // With another scale, the frames have other pixels.
    desk.surface.set_sides(WIDTH, HEIGHT, 2.0);
    assert!((desk.frame()[0].1.pixel_ratio - 2.0).abs() < 0.01);
    desk.surface.set_sides(WIDTH, HEIGHT, 1.0);
}

fn shortcuts_run_their_actions(desk: &mut Desk) {
    let held = Modifiers::CONTROL | Modifiers::SHIFT;
    let press = |desk: &mut Desk, key, held, text: &str| {
        desk.surface.key(key, Physical::default(), held, text);
        desk.announce()
    };
    let watches = |desk: &Desk| {
        let states = desk.surface.runner.action_states();
        states.state("toggle-session-monitor-activity").0
    };
    for on in [true, false] {
        press(desk, Key::Character('A'), held, "\u{1}");
        assert_eq!(watches(desk), on);
    }

    desk.run("i=0; while [ $i -lt 60 ]; do i=$((i+1)); echo line $i; done", "line 60");
    assert_eq!(handles(desk).len(), 1);
    desk.rest();
    let first = desk.active();
    press(desk, Key::Character('T'), held, "\u{14}");
    assert_eq!(desk.surface.model().unwrap().tabs.len(), 2);
    assert_ne!(desk.active(), first);
    assert_eq!(desk.frame().len(), 1, "only the tab in front");
    assert_eq!(handles(desk), []);
    assert!(
        texts(&desk.surface.shapes()).is_empty(),
        "a new terminal has no other size"
    );
    assert!(!desk.surface.shortcut(Key::Character('T'), Modifiers::NONE, Some('t')));
    // The field of the search keeps what it needs itself.
    assert!(!desk.surface.shortcut_beside(Key::Left, Modifiers::SHIFT, None));
    assert_eq!(desk.surface.active(), Some(desk.active()));
    assert!(desk.surface.shortcut_beside(Key::Character('A'), held, None));
    assert!(watches(desk));
    assert!(desk.surface.shortcut_beside(Key::Character('A'), held, None));
    desk.announce();
    desk.until("its prompt", |desk| desk.screen().trim_end().ends_with('%'));

    // A window that loses the keyboard closes where the settings ask for it, and just then.
    desk.surface.runner.front().focus.set(false);
    let hides = Effect::WindowVisible(false);
    desk.surface.set_foreground(false);
    assert!(!desk.announce().contains(&hides));
    desk.set("KeepOpen", "false");
    desk.surface.set_foreground(false);
    assert!(!desk.announce().contains(&hides));
    desk.surface.set_foreground(true);
    desk.surface.set_foreground(false);
    assert!(desk.announce().contains(&hides));
}

/// What the settings ask of the smallest interface.
struct Around<'a>(&'a Smallest);

impl Surroundings for Around<'_> {
    fn services(&self) -> &dyn Services {
        self.0
    }

    fn fonts(&self) -> Vec<String> {
        Vec::new()
    }

    fn themes(&self) -> Vec<Choice> {
        Vec::new()
    }

    fn shortcuts_text(&self) -> String {
        String::new()
    }

    fn can_import(&self) -> bool {
        false
    }
}

fn the_settings_change_in_their_window(desk: &mut Desk) {
    let surface = &mut desk.surface;
    let mut window = Preferences::new(Some("terminal"));
    assert_eq!(window.page(), "terminal");

    // The search finds a row, opens its page and marks it.
    window.search("keep open".into(), &Around(surface.runner.front()));
    let hit = window.hits().iter().position(|hit| hit.key == "KeepOpen").unwrap();
    window.choose(hit);
    assert_eq!((window.page(), window.found()), ("behavior", Some("KeepOpen")));
    assert!(window.query().is_empty() && window.hits().is_empty());
    window.unmark();
    assert_eq!(window.found(), None);
    window.choose(0);
    assert_eq!(window.page(), "behavior", "no such hit");

    // Every row has a value, of the kind that its control shows.
    let values = Values::new(&surface.runner);
    let page = pages::page("behavior", &Around(surface.runner.front())).unwrap();
    let rows = page.groups.iter().flat_map(|group| &group.rows);
    for row in rows.filter(|row| matches!(row.control, Control::Switch { .. })) {
        assert_eq!(values.text(row.key), values.is_on(row.key).to_string(), "{}", row.key);
    }
    surface.runner.set_setting("Width", "70");
    surface.runner.set_setting("KeepOpen", "false");
    let values = Values::new(&surface.runner);
    assert_eq!(values.number("Width"), 70);
    assert!(!values.is_on("KeepOpen") && !values.works("KeepAbove") && values.works("Width"));
    surface.runner.set_setting("KeepOpen", "true");
    assert!(Values::new(&surface.runner).works("KeepAbove"));

    // A text counts once it is done, and all of them as the window closes.
    let stored = |surface: &Surface<Smallest>, key: &str| Values::new(&surface.runner).text(key);
    let before = stored(surface, "TitleFormat");
    window.write("TitleFormat", "%d".into());
    window.write("BadgeText", "me".into());
    assert_eq!(stored(surface, "TitleFormat"), before);
    assert_eq!(window.text("TitleFormat", &values), "%d");
    assert!(window.writes("TitleFormat") && !window.writes("Margin"));
    window.written(Some("TitleFormat"), surface);
    assert!(!window.writes("TitleFormat") && window.writes("BadgeText"));
    assert_eq!(stored(surface, "TitleFormat"), "%d");
    assert_ne!(stored(surface, "BadgeText"), "me");
    window.written(None, surface);
    assert_eq!(stored(surface, "BadgeText"), "me");

    // Numbers stay between their ends, and nothing is 0 where that is one.
    let number = |window: &mut Preferences, surface: &mut Surface<Smallest>, text: &str, range| {
        window.write_number("Margin", text, range);
        window.written(Some("Margin"), surface);
        stored(surface, "Margin")
    };
    assert_eq!(number(&mut window, surface, "1x2", 0..=50), "12");
    assert_eq!(number(&mut window, surface, "99999999999", 0..=50), "50");
    assert_eq!(number(&mut window, surface, "", 1..=50), "50", "not a number yet");
    assert_eq!(number(&mut window, surface, "", 0..=50), "0");
    window.write_number("Margin", "48", 0..=50);
    window.step("Margin", 1, 0..=50, surface);
    assert_eq!(stored(surface, "Margin"), "49", "from what the field has");
    window.step("Margin", 5, 0..=50, surface);
    assert_eq!(stored(surface, "Margin"), "50");
    surface.runner.set_setting("Margin", "0");

    // Another shortcut works at once, and the usual one no longer.
    let of = |surface: &Surface<Smallest>, action: &str| {
        let all = shortcuts(surface.runner.front());
        all.into_iter().find(|shortcut| shortcut.action == action)
    };
    window.record("new-session");
    window.recorded("Ctrl+Shift+Y".into(), surface);
    assert_eq!(window.records(), None);
    window.recorded("Ctrl+Shift+U".into(), surface);
    let new = of(surface, "new-session").unwrap();
    assert_eq!(new.sequences, ["Ctrl+Shift+Y"], "only the keys that it waited for");
    let held = Modifiers::CONTROL | Modifiers::SHIFT;
    let press = |desk: &mut Desk, letter: char| {
        desk.surface
            .key(Key::Character(letter), Physical::default(), held, &letter.to_string());
        desk.announce();
        desk.surface.runner.model().tabs.len()
    };
    let tabs = desk.surface.runner.model().tabs.len();
    assert_eq!(press(desk, 'T'), tabs);
    assert_eq!(press(desk, 'Y'), tabs + 1);
    let surface = &mut desk.surface;
    window.set_shortcut("new-session", &new.usual.unwrap(), surface);
    assert_eq!(press(desk, 'T'), tabs + 2);

    // The one from anywhere is there only where Kudari can choose it.
    let surface = &mut desk.surface;
    assert!(of(surface, TOGGLE).is_none());
    window.search("show hide".into(), &Around(surface.runner.front()));
    assert!(window.hits().iter().all(|hit| hit.key != TOGGLE));
    *surface.runner.front().toggle.borrow_mut() = Some(String::new());
    window.search("show hide".into(), &Around(surface.runner.front()));
    assert_eq!(window.hits()[0].key, TOGGLE);
    let mut refused = |keys: &str| {
        window.set_shortcut(TOGGLE, &[keys.to_owned()], surface);
        window.refused().map(ToOwned::to_owned)
    };
    let (taken, impossible) = (refused("F11").unwrap(), refused("A").unwrap());
    assert_ne!(taken, impossible);
    assert_eq!(refused("F12"), None);
    assert_eq!(of(surface, TOGGLE).unwrap().sequences, ["F12"]);
    *surface.runner.front().toggle.borrow_mut() = None;
}
