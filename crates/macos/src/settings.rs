// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The settings in a window of their own, laid out as those of macOS: the search and the pages at the
//! left, one page at the right. What is on the pages comes from the core.

use std::cell::{Cell, OnceCell, RefCell};
use std::ops::RangeInclusive;
use std::time::Duration;

use kudari_core::i18n::{tr, tr_plain};
use kudari_core::pages::{self, Choice, Control, Row, Surroundings};
use kudari_core::preferences::{self, Preferences, Shortcut, TOGGLE, Values};
use kudari_core::search::SHORTCUTS;
use kudari_core::services::Services;
use kudari_core::surface::Surface;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSBackingStoreType, NSBezelStyle, NSBorderType, NSBox, NSBoxType, NSButton,
    NSColor, NSColorPanel, NSColorWell, NSControl, NSControlStateValueOff, NSControlStateValueOn,
    NSControlTextEditingDelegate, NSEvent, NSEventType, NSFont, NSFontManager, NSFontTraitMask, NSImage, NSImageView,
    NSLayoutAttribute, NSLayoutConstraint, NSLayoutConstraintOrientation, NSMenuItem, NSPopUpButton, NSResponder,
    NSScrollView, NSSearchFieldDelegate, NSSlider, NSStackView, NSStackViewDistribution, NSStepper, NSSwitch,
    NSTableColumn, NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSTableViewStyle, NSTextAlignment,
    NSTextDelegate, NSTextField, NSTextFieldDelegate, NSTextInputClient, NSTextView, NSTextViewDelegate,
    NSUserInterfaceLayoutOrientation, NSView, NSVisualEffectMaterial, NSVisualEffectView, NSWindow, NSWindowDelegate,
    NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSEdgeInsets, NSIndexSet, NSInteger, NSNotification, NSPoint, NSRect, NSSize, NSString,
};

use crate::fields::{self, Field, SearchField};
use crate::keys;
use crate::look;
use crate::post::{self, Mail, Wait};
use crate::services::Mac;

const SIZE: NSSize = NSSize::new(820.0, 600.0);
const SMALLEST: NSSize = NSSize::new(640.0, 360.0);
/// How wide the list of the pages is.
const SIDE: f64 = 220.0;
/// The space around the page and between its groups.
const SPACE: f64 = 20.0;
/// The space around the rows of a group.
const INSET: f64 = 10.0;
/// How long the page marks what the search found.
const MARK: Duration = Duration::from_secs(3);

/// What the user does in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Open(&'static str),
    Find(String),
    /// Goes to something that the search found.
    Choose(usize),
    /// Ends the search, or closes the window without one.
    Leave,
    Set(&'static str, String),
    Turn(&'static str, bool),
    /// A text or a number that the user writes, and that it is done.
    Write(&'static str, String),
    WriteNumber(&'static str, String, RangeInclusive<i32>),
    Written(&'static str),
    Step(&'static str, i32, RangeInclusive<i32>),
    /// An action waits for keys, gets those, or has others.
    Record(&'static str),
    Recorded(String),
    Shortcuts(&'static str, Vec<String>),
    Closed,
}

fn wish(wish: Wish) {
    post::send(Mail::Settings(wish));
}

fn text(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// What the pages ask of macOS.
struct Around<'a> {
    mac: &'a Mac,
    /// Those that the window found once, as the search asks for them with each letter.
    fonts: &'a OnceCell<Vec<String>>,
    mtm: MainThreadMarker,
}

impl Surroundings for Around<'_> {
    fn services(&self) -> &dyn Services {
        self.mac
    }

    fn fonts(&self) -> Vec<String> {
        self.fonts.get_or_init(|| fixed(self.mtm)).clone()
    }

    /// None: the colors follow macOS.
    fn themes(&self) -> Vec<Choice> {
        Vec::new()
    }

    /// Nothing: the shortcuts are a page.
    fn shortcuts_text(&self) -> String {
        String::new()
    }

    /// Yakuake does not run on macOS.
    fn can_import(&self) -> bool {
        false
    }
}

/// The names of the fonts for text with a fixed width. Those of emojis have no letters.
fn fixed(mtm: MainThreadMarker) -> Vec<String> {
    let names = NSFontManager::sharedFontManager(mtm).availableFontNamesWithTraits(NSFontTraitMask::FixedPitchFontMask);
    let family = |name: Retained<NSString>| {
        let font = NSFont::fontWithName_size(&name, 12.0)?;
        let letters = font.coveredCharacterSet().characterIsMember(u16::from(b'a'));
        font.familyName().filter(|_| letters).map(|name| name.to_string())
    };
    let mut names: Vec<_> = names.map_or_default(|names| names.iter().filter_map(family).collect());
    // Those with a dot are for macOS itself.
    names.retain(|name| !name.starts_with('.'));
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// The symbol of a page, of those that macOS has.
fn symbol(page: &str) -> &'static str {
    match page {
        "window" => "macwindow",
        "behavior" => "gearshape",
        "appearance" => "paintpalette",
        "terminal" => "terminal",
        "terminal-behavior" => "cursorarrow",
        "security" => "lock",
        _ => "keyboard",
    }
}

/// An entry at the left: a page, or what the search found with its place.
struct Entry {
    title: String,
    place: String,
    page: Option<&'static str>,
}

/// The controls of a row, which show its setting.
enum Shows {
    Switch(Retained<NSSwitch>),
    Number {
        field: Retained<Field>,
        stepper: Retained<NSStepper>,
        range: RangeInclusive<i32>,
        /// What stands for 0.
        zero: String,
        /// The number of the setting, from which the stepper moves.
        now: Cell<i32>,
    },
    Slider(Retained<NSSlider>, Retained<NSTextField>),
    Choice(Retained<NSPopUpButton>, Vec<String>),
    Text(Retained<Field>),
    Lines(Retained<NSTextView>),
    Color(Retained<NSColorWell>, Option<Retained<NSSwitch>>),
    Nothing,
}

/// A row as it shows.
struct Shown {
    row: Row,
    shows: Shows,
    /// What is below its label.
    below: Retained<NSTextField>,
}

/// The row of a shortcut.
struct Keys {
    action: &'static str,
    /// It shows the keys, and waits for others.
    button: Retained<NSButton>,
    /// They remove the shortcut and bring back the usual one.
    others: Option<(Retained<NSButton>, Retained<NSButton>)>,
    usual: Vec<String>,
    below: Retained<NSTextField>,
}

#[derive(Default)]
pub struct Ivars {
    entries: RefCell<Vec<Entry>>,
    rows: RefCell<Vec<Shown>>,
    keys: RefCell<Vec<Keys>>,
    /// The list changes by itself, not by the user.
    quiet: Cell<bool>,
}

define_class!(
    /// It hears what the controls of the window tell. A control has the place of its row as its tag.
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Hears;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Hears {}

    impl Hears {
        #[unsafe(method(changed:))]
        fn changed(&self, control: &NSControl) {
            self.change(control);
        }

        #[unsafe(method(clicked:))]
        fn clicked(&self, list: &NSTableView) {
            // Return comes here as well.
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            let typed = event.is_some_and(|event| event.r#type() == NSEventType::KeyDown);
            self.click(if typed { list.selectedRow() } else { list.clickedRow() });
        }

        #[unsafe(method(record:))]
        fn record(&self, button: &NSButton) {
            if let Some(keys) = self.ivars().keys.borrow().get(place(button)) {
                wish(Wish::Record(keys.action));
            }
        }

        #[unsafe(method(remove:))]
        fn remove(&self, button: &NSButton) {
            if let Some(keys) = self.ivars().keys.borrow().get(place(button)) {
                wish(Wish::Shortcuts(keys.action, Vec::new()));
            }
        }

        #[unsafe(method(usual:))]
        fn usual(&self, button: &NSButton) {
            if let Some(keys) = self.ivars().keys.borrow().get(place(button)) {
                wish(Wish::Shortcuts(keys.action, keys.usual.clone()));
            }
        }
    }

    // SAFETY: the method has the type of the protocol.
    unsafe impl NSWindowDelegate for Hears {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            wish(Wish::Closed);
        }
    }

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSControlTextEditingDelegate for Hears {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let Some(field) = notification.object().and_then(|object| object.downcast::<NSTextField>().ok()) else {
                return;
            };
            let written = field.stringValue().to_string();
            if field.isKindOfClass(SearchField::class()) {
                wish(Wish::Find(written));
                return;
            }
            if let Some(Shown { row, shows, .. }) = self.ivars().rows.borrow().get(place(&field)) {
                wish(match shows {
                    Shows::Number { range, .. } => Wish::WriteNumber(row.key, written, range.clone()),
                    _ => Wish::Write(row.key, written),
                });
            }
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn control_text_did_end_editing(&self, notification: &NSNotification) {
            let field = notification.object().and_then(|object| object.downcast::<NSTextField>().ok());
            let Some(field) = field.filter(|field| !field.isKindOfClass(SearchField::class())) else {
                return;
            };
            if let Some(shown) = self.ivars().rows.borrow().get(place(&field)) {
                wish(Wish::Written(shown.row.key));
            }
        }

        /// Return in the search goes to the best match.
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, control: &NSControl, _: &NSTextView, command: Sel) -> Bool {
            let first = command == sel!(insertNewline:) && control.isKindOfClass(SearchField::class());
            if first {
                wish(Wish::Choose(0));
            }
            first.into()
        }
    }

    // SAFETY: nothing of it has rules beyond those above.
    unsafe impl NSTextFieldDelegate for Hears {}
    // SAFETY: as above.
    unsafe impl NSSearchFieldDelegate for Hears {}

    // SAFETY: the method has the type of the protocol.
    unsafe impl NSTextDelegate for Hears {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
            let view = notification.object().and_then(|object| object.downcast::<NSTextView>().ok());
            let rows = self.ivars().rows.borrow();
            let row = rows.iter().find(|shown| matches!(&shown.shows, Shows::Lines(lines) if Some(lines) == view.as_ref()));
            if let Some((view, shown)) = view.as_ref().zip(row) {
                wish(Wish::Set(shown.row.key, view.string().to_string().trim_end().to_owned()));
            }
        }
    }

    // SAFETY: nothing of it has rules beyond those above.
    unsafe impl NSTextViewDelegate for Hears {}

    // SAFETY: the method has the type of the protocol.
    unsafe impl NSTableViewDataSource for Hears {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> NSInteger {
            self.ivars().entries.borrow().len() as NSInteger
        }
    }

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSTableViewDelegate for Hears {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for(&self, _: &NSTableView, _: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<NSView>> {
            let entries = self.ivars().entries.borrow();
            let entry = usize::try_from(row).ok().and_then(|row| entries.get(row));
            entry.map(|entry| entry_view(entry, self.mtm()))
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn height_of(&self, _: &NSTableView, row: NSInteger) -> f64 {
            let entries = self.ivars().entries.borrow();
            let entry = usize::try_from(row).ok().and_then(|row| entries.get(row));
            if entry.is_some_and(|entry| !entry.place.is_empty()) { 40.0 } else { 28.0 }
        }

        /// The keys go through the pages. What the search found takes a click or Return.
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_did_change(&self, notification: &NSNotification) {
            if self.ivars().quiet.get() {
                return;
            }
            let list = notification.object().and_then(|object| object.downcast::<NSTableView>().ok());
            let row = list.and_then(|list| usize::try_from(list.selectedRow()).ok());
            let entries = self.ivars().entries.borrow();
            if let Some(page) = row.and_then(|row| entries.get(row)).and_then(|entry| entry.page) {
                wish(Wish::Open(page));
            }
        }
    }
);

/// The place of the row that a control is in.
fn place(control: &NSControl) -> usize {
    usize::try_from(control.tag()).unwrap_or(usize::MAX)
}

impl Hears {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    fn click(&self, row: NSInteger) {
        let entries = self.ivars().entries.borrow();
        let row = usize::try_from(row).ok().filter(|row| *row < entries.len());
        if let Some(row) = row
            && entries.get(row).is_some_and(|entry| entry.page.is_none())
        {
            wish(Wish::Choose(row));
        }
    }

    /// The user changed a control.
    fn change(&self, control: &NSControl) {
        let rows = self.ivars().rows.borrow();
        let Some(Shown { row, shows, .. }) = rows.get(place(control)) else {
            return;
        };
        let key = row.key;
        match shows {
            Shows::Switch(switch) => wish(Wish::Turn(key, switch.state() == NSControlStateValueOn)),
            Shows::Number {
                stepper, range, now, ..
            } => {
                let number = stepper.integerValue() as i32;
                wish(Wish::Step(key, number - now.replace(number), range.clone()));
            }
            Shows::Slider(slider, _) => wish(Wish::Set(key, (slider.doubleValue().round() as i32).to_string())),
            Shows::Choice(list, values) => {
                let value = usize::try_from(list.indexOfSelectedItem()).ok();
                if let Some(value) = value.and_then(|place| values.get(place)) {
                    wish(Wish::Set(key, value.clone()));
                }
            }
            Shows::Color(well, switch) => {
                if let Some(switch) = switch.as_ref().filter(|switch| switch.as_super() == control) {
                    wish(Wish::Turn(key, switch.state() == NSControlStateValueOn));
                } else if let Some(color) = look::hex(&well.color()) {
                    wish(Wish::Set(key, color));
                }
            }
            Shows::Text(_) | Shows::Lines(_) | Shows::Nothing => {}
        }
    }
}

define_class!(
    /// The window, which hears keys before its controls.
    // SAFETY: `NSWindow` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<bool>]
    struct Frame;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Frame {}

    impl Frame {
        /// Keys with Command come here first.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the method of `NSWindow` with its type.
            self.takes(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::KeyDown && self.takes(event) {
                return;
            }
            // SAFETY: as above.
            unsafe { msg_send![super(self), sendEvent: event] }
        }
    }
);

impl Frame {
    /// The window takes a key itself: for the action that waits for its shortcut, or as other windows of
    /// macOS do.
    fn takes(&self, event: &NSEvent) -> bool {
        let sequence = keys::sequence(event);
        let with = self.firstResponder();
        // A text that an input method composes takes its keys first.
        let lines = with.as_ref().and_then(|with| with.downcast_ref::<NSTextView>());
        if lines.is_some_and(NSTextInputClient::hasMarkedText) {
            return false;
        }
        if self.ivars().get() {
            // A modifier alone, or a key that cannot be one, is none.
            if let Some(sequence) = sequence {
                wish(Wish::Recorded(sequence));
            }
            return true;
        }
        match sequence.as_deref() {
            Some("Esc") => wish(Wish::Leave),
            Some("Meta+W") => self.performClose(None),
            Some("Meta+F") => {
                let field = self.contentView().and_then(|view| find_search(&view));
                self.makeFirstResponder(field.as_ref().map(|field| field.as_super().as_super().as_super()));
            }
            Some("Return") => {
                let Some(list) = with.as_ref().and_then(|with| with.downcast_ref::<NSTableView>()) else {
                    return false;
                };
                // SAFETY: the action of the list, for its own target.
                unsafe { list.sendAction_to(list.action(), list.target().as_deref()) };
            }
            _ => return lines.is_some() && fields::edit(event, self.mtm()),
        }
        true
    }
}

fn find_search(view: &NSView) -> Option<Retained<NSTextField>> {
    view.subviews().iter().find_map(|view| {
        if view.isKindOfClass(SearchField::class()) {
            return view.downcast::<NSTextField>().ok();
        }
        find_search(&view)
    })
}

define_class!(
    /// It has the page, which begins at the top.
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    struct Sheet;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Sheet {}

    impl Sheet {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

/// A row or a group of the page, which the search can find by its key.
struct Place {
    key: String,
    view: Retained<NSView>,
}

pub struct Settings {
    window: Retained<Frame>,
    hears: Retained<Hears>,
    search: Retained<SearchField>,
    list: Retained<NSTableView>,
    page: Retained<NSScrollView>,
    state: RefCell<Preferences>,
    fonts: OnceCell<Vec<String>>,
    places: RefCell<Vec<Place>>,
    /// The number of the latest mark, as an older one that ends leaves it.
    marks: Cell<u64>,
}

impl Settings {
    /// A window with a page, or with the first one. [`Self::present`] shows it.
    pub fn new(surface: &Surface<Mac>, open: Option<&str>, mtm: MainThreadMarker) -> Self {
        let hears = Hears::new(mtm);
        let frame = NSRect::new(NSPoint::ZERO, SIZE);
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let window = Frame::alloc(mtm).set_ivars(Cell::default());
        // SAFETY: the initializer of `NSWindow` with a style that it knows.
        let window: Retained<Frame> = unsafe {
            msg_send![super(window), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        // SAFETY: Kudari keeps the window until it is closed.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setMinSize(SMALLEST);
        window.setTitlebarAppearsTransparent(true);
        window.setDelegate(Some(ProtocolObject::from_ref(&*hears)));

        let search = SearchField::new(mtm, NSRect::ZERO);
        let find = text(&tr("@label:textbox", "Find a setting"));
        search.setPlaceholderString(Some(&find));
        // For VoiceOver, the placeholder is no name.
        search.setAccessibilityLabel(Some(&find));
        // SAFETY: the window has both, and closes before they go.
        unsafe { search.setDelegate(Some(ProtocolObject::from_ref(&*hears))) };
        let list = pages_list(&hears, mtm);
        let entries = scrolled(&list, mtm);
        let side = NSVisualEffectView::new(mtm);
        side.setMaterial(NSVisualEffectMaterial::Sidebar);
        let page = NSScrollView::new(mtm);
        page.setHasVerticalScroller(true);
        page.setDrawsBackground(false);
        page.setAutomaticallyAdjustsContentInsets(false);

        let whole = NSView::new(mtm);
        for view in [side.as_super(), page.as_super()] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            whole.addSubview(view);
        }
        for view in [search.as_super().as_super().as_super().as_super(), entries.as_super()] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            side.addSubview(view);
        }
        // Below the title and the buttons of the window.
        let free = whole.safeAreaLayoutGuide();
        let top = |view: &NSView, other: &NSView, by| {
            view.topAnchor()
                .constraintEqualToAnchor_constant(&other.topAnchor(), by)
        };
        let bottom = |view: &NSView, other: &NSView| view.bottomAnchor().constraintEqualToAnchor(&other.bottomAnchor());
        let left = |view: &NSView, other: &NSView, by| {
            view.leadingAnchor()
                .constraintEqualToAnchor_constant(&other.leadingAnchor(), by)
        };
        let right = |view: &NSView, other: &NSView, by| {
            view.trailingAnchor()
                .constraintEqualToAnchor_constant(&other.trailingAnchor(), by)
        };
        hold(&[
            top(&side, &whole, 0.0),
            bottom(&side, &whole),
            left(&side, &whole, 0.0),
            side.widthAnchor().constraintEqualToConstant(SIDE),
            page.topAnchor().constraintEqualToAnchor(&free.topAnchor()),
            bottom(&page, &whole),
            page.leadingAnchor().constraintEqualToAnchor(&side.trailingAnchor()),
            right(&page, &whole, 0.0),
            search
                .topAnchor()
                .constraintEqualToAnchor_constant(&free.topAnchor(), 4.0),
            left(&search, &side, 10.0),
            right(&search, &side, -10.0),
            entries
                .topAnchor()
                .constraintEqualToAnchor_constant(&search.bottomAnchor(), 8.0),
            bottom(&entries, &side),
            left(&entries, &side, 0.0),
            right(&entries, &side, 0.0),
        ]);
        window.setContentView(Some(&whole));
        window.setContentSize(SIZE);
        window.center();

        let settings = Self {
            window,
            hears,
            search,
            list,
            page,
            state: RefCell::new(Preferences::new(open)),
            fonts: OnceCell::new(),
            places: RefCell::default(),
            marks: Cell::default(),
        };
        settings.entries();
        settings.turned(surface);
        settings
    }

    /// Goes to a page, for the window that is open.
    pub fn turn(&self, surface: &mut Surface<Mac>, page: &str) {
        self.go(surface, |state| state.open(page));
        self.entries();
    }

    /// Shows the window above others. The terminals lose the keyboard and hear of it at once, so
    /// nothing may be borrowed.
    pub fn present(&self) {
        NSApplication::sharedApplication(self.window.mtm()).activate();
        self.window.makeKeyAndOrderFront(None);
        self.window.orderFrontRegardless();
    }

    /// Closes the window, with the same rule.
    pub fn close(&self) {
        self.window.performClose(None);
    }

    /// Whether the user searches.
    pub fn searches(&self) -> bool {
        !self.state.borrow().query().is_empty()
    }

    /// Does what the user wants, but for what closes the window: that is for its owner.
    pub fn hear(&self, wish: Wish, surface: &mut Surface<Mac>) {
        match wish {
            Wish::Open(page) => {
                if self.state.borrow().page() != page {
                    self.go(surface, |state| state.open(page));
                }
                return;
            }
            Wish::Find(query) => {
                let around = self.around(surface.runner.front());
                self.state.borrow_mut().search(query.trim().to_owned(), &around);
                self.entries();
                return;
            }
            Wish::Choose(hit) => {
                self.choose(hit, surface);
                return;
            }
            Wish::Leave => {
                self.search.setStringValue(&NSString::new());
                self.hear(Wish::Find(String::new()), surface);
                return;
            }
            Wish::Set(key, value) => surface.runner.set_setting(key, &value),
            Wish::Turn(key, on) => {
                let rows = self.hears.ivars().rows.borrow();
                let row = rows.iter().find(|shown| shown.row.key == key);
                let turned = row.map(|shown| Values::new(&surface.runner).turn(&shown.row, surface.runner.front()));
                if let Some((is_on, Some(turn))) = turned
                    && is_on != on
                {
                    Preferences::turn(turn, surface);
                }
            }
            // Its field shows it already, and nothing else changes before it is done.
            Wish::Write(key, written) => {
                self.state.borrow_mut().write(key, written);
                return;
            }
            Wish::WriteNumber(key, written, range) => {
                self.state.borrow_mut().write_number(key, &written, range);
                return;
            }
            Wish::Written(key) => self.state.borrow_mut().written(Some(key), surface),
            Wish::Step(key, by, range) => self.state.borrow_mut().step(key, by, range, surface),
            Wish::Record(action) => self.state.borrow_mut().record(action),
            Wish::Recorded(sequence) => {
                let mut state = self.state.borrow_mut();
                match state.records() {
                    // The same action again: it no longer waits.
                    Some(action) if sequence == "Esc" => state.record(action),
                    _ => state.recorded(sequence, surface),
                }
            }
            Wish::Shortcuts(action, sequences) => self.state.borrow_mut().set_shortcut(action, &sequences, surface),
            Wish::Closed => {}
        }
        self.refresh(surface);
    }

    /// Takes over what the user was writing, before the window or Kudari is gone.
    pub fn ends(&self, surface: &mut Surface<Mac>) {
        self.state.borrow_mut().written(None, surface);
    }

    /// The window closed, and the one for the colors goes with it. Nothing may be borrowed here either.
    pub fn closed(&self) {
        let mtm = self.window.mtm();
        if NSColorPanel::sharedColorPanelExists(mtm) {
            NSColorPanel::sharedColorPanel(mtm).close();
        }
    }

    fn around<'a>(&'a self, mac: &'a Mac) -> Around<'a> {
        Around {
            mac,
            fonts: &self.fonts,
            mtm: self.window.mtm(),
        }
    }

    /// Goes to a page that `opens` opens.
    fn go(&self, surface: &mut Surface<Mac>, opens: impl FnOnce(&mut Preferences)) {
        self.state.borrow_mut().written(None, surface);
        opens(&mut self.state.borrow_mut());
        self.turned(surface);
    }

    /// Opens the page with something that the search found, scrolls to it and marks it for a moment.
    fn choose(&self, hit: usize, surface: &mut Surface<Mac>) {
        if self.state.borrow().hits().get(hit).is_none() {
            return;
        }
        self.search.setStringValue(&NSString::new());
        self.go(surface, |state| state.choose(hit));
        self.entries();
        let found = self.state.borrow().found().map(str::to_owned);
        let places = self.places.borrow();
        let Some(place) = places.iter().find(|place| Some(&place.key) == found.as_ref()) else {
            return;
        };
        self.window.layoutIfNeeded();
        let view = &place.view;
        // With some of what is around it.
        let mut area = view.bounds();
        area.origin.y -= SPACE * 3.0;
        area.size.height += SPACE * 6.0;
        view.scrollRectToVisible(area);
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(6.0);
            let color = NSColor::controlAccentColor().colorWithAlphaComponent(0.25);
            layer.setBackgroundColor(Some(&color.CGColor()));
        }
        self.marks.set(self.marks.get() + 1);
        post::later(MARK, Wait::Mark, self.marks.get());
    }

    /// The user saw what was found.
    pub fn unmark(&self, number: u64) {
        if number != self.marks.get() {
            return;
        }
        self.state.borrow_mut().unmark();
        for place in self.places.borrow().iter() {
            if let Some(layer) = place.view.layer() {
                layer.setBackgroundColor(None);
            }
        }
    }

    /// Shows the pages at the left, or what the search found.
    fn entries(&self) {
        let state = self.state.borrow();
        let searches = !state.query().is_empty();
        let entries: Vec<Entry> = if searches {
            let hits = state.hits().iter();
            let hits = hits.map(|hit| Entry {
                title: hit.label.clone(),
                place: hit.place.clone(),
                page: None,
            });
            hits.collect()
        } else {
            let pages = Preferences::pages().into_iter();
            let pages = pages.map(|(id, title)| Entry {
                title,
                place: String::new(),
                page: Some(id),
            });
            pages.collect()
        };
        let open = entries.iter().position(|entry| entry.page == Some(state.page()));
        drop(state);
        self.hears.ivars().entries.replace(entries);
        self.hears.ivars().quiet.set(true);
        self.list.reloadData();
        if let Some(open) = open {
            self.list
                .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(open), false);
        }
        self.hears.ivars().quiet.set(false);
    }

    /// Another page is open.
    fn turned(&self, surface: &Surface<Mac>) {
        let mtm = self.window.mtm();
        let front = surface.runner.front();
        let id = self.state.borrow().page();
        let page = pages::page(id, &self.around(front));
        let ivars = self.hears.ivars();
        ivars.rows.take();
        ivars.keys.take();
        self.places.take();
        let groups = column(SPACE, mtm);
        if let Some(page) = page {
            for (number, group) in page.groups.into_iter().enumerate() {
                let title = label(&group.title, mtm);
                title.setFont(Some(&NSFont::boldSystemFontOfSize(NSFont::systemFontSize())));
                fill(&groups, &title, 0.0);
                groups.setCustomSpacing_afterView(8.0, &title);
                self.place(format!("group-{number}"), &title);
                let rows: Vec<_> = group.rows.into_iter().map(|row| self.row(row)).collect();
                fill(&groups, &boxed(&rows, mtm), 0.0);
            }
        } else {
            let (global, inside): (Vec<_>, Vec<_>) = preferences::shortcuts(front)
                .into_iter()
                .partition(|shortcut| shortcut.action == TOGGLE);
            for part in [global, inside].into_iter().filter(|part| !part.is_empty()) {
                let rows: Vec<_> = part.iter().map(|shortcut| self.shortcut(shortcut)).collect();
                fill(&groups, &boxed(&rows, mtm), 0.0);
            }
        }

        let sheet = Sheet::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSView`.
        let sheet: Retained<Sheet> = unsafe { msg_send![super(sheet), initWithFrame: NSRect::ZERO] };
        sheet.setTranslatesAutoresizingMaskIntoConstraints(false);
        groups.setTranslatesAutoresizingMaskIntoConstraints(false);
        sheet.addSubview(&groups);
        self.page.setDocumentView(Some(&sheet));
        let clip = self.page.contentView();
        clip.scrollToPoint(NSPoint::ZERO);
        hold(&[
            sheet.topAnchor().constraintEqualToAnchor(&clip.topAnchor()),
            sheet.leadingAnchor().constraintEqualToAnchor(&clip.leadingAnchor()),
            sheet.widthAnchor().constraintEqualToAnchor(&clip.widthAnchor()),
            groups
                .topAnchor()
                .constraintEqualToAnchor_constant(&sheet.topAnchor(), SPACE),
            groups
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&sheet.bottomAnchor(), -SPACE),
            groups
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&sheet.leadingAnchor(), SPACE),
            groups
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&sheet.trailingAnchor(), -SPACE),
        ]);
        let title = Preferences::pages().into_iter().find(|(known, _)| *known == id);
        let title = title.map_or_else(|| tr_plain("@title:menu", "Settings"), |(_, title)| title);
        self.window.setTitle(&text(&title));
        self.refresh(surface);
    }

    fn place(&self, key: impl Into<String>, view: &NSView) {
        self.places.borrow_mut().push(Place {
            key: key.into(),
            view: Retained::from(view),
        });
    }

    /// The settings changed, here or elsewhere.
    pub fn refresh(&self, surface: &Surface<Mac>) {
        let runner = &surface.runner;
        let values = Values::new(runner);
        let state = self.state.borrow();
        for Shown { row, shows, below } in self.hears.ivars().rows.borrow().iter() {
            show(row, shows, &values, &state, runner.front());
            tell(below, &values.below(row, runner.front()));
        }
        self.window.ivars().set(state.records().is_some());
        if state.page() == SHORTCUTS {
            self.show_shortcuts(&state, &preferences::shortcuts(runner.front()));
        }
    }

    fn show_shortcuts(&self, state: &Preferences, now: &[Shortcut]) {
        for keys in self.hears.ivars().keys.borrow().iter() {
            let Some(shortcut) = now.iter().find(|shortcut| shortcut.action == keys.action) else {
                continue;
            };
            let title = if state.records() == Some(keys.action) {
                tr("@action:button", "Press a shortcut…")
            } else if shortcut.sequences.is_empty() {
                tr("@info no keyboard shortcut", "None")
            } else {
                let shown: Vec<_> = shortcut.sequences.iter().map(|keys| keys::symbols(keys)).collect();
                shown.join(", ")
            };
            keys.button.setTitle(&text(&title));
            if let Some((remove, back)) = &keys.others {
                remove.setEnabled(!shortcut.sequences.is_empty());
                back.setEnabled(shortcut.usual.as_ref() != Some(&shortcut.sequences));
            }
            let refused = state.refused().filter(|_| keys.action == TOGGLE);
            tell(&keys.below, refused.unwrap_or_default());
        }
    }

    /// The row of a shortcut: a click on its keys, and the next ones become it.
    fn shortcut(&self, shortcut: &Shortcut) -> Retained<NSView> {
        let mtm = self.window.mtm();
        let number = self.hears.ivars().keys.borrow().len();
        let button = |title: &str, action: Sel| {
            // SAFETY: the window has the target, and the method takes the button.
            let button =
                unsafe { NSButton::buttonWithTitle_target_action(&text(title), Some(&self.hears), Some(action), mtm) };
            button.setTag(number as isize);
            button
        };
        let keys = button("", sel!(record:));
        let small = |symbol: &str, hint: &str, action: Sel| {
            let button = button("", action);
            let hint = text(hint);
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&text(symbol), Some(&hint));
            button.setImage(image.as_deref());
            button.setBezelStyle(NSBezelStyle::AccessoryBar);
            button.setToolTip(Some(&hint));
            button
        };
        let others = shortcut.usual.as_ref().map(|_| {
            (
                small(
                    "xmark.circle",
                    &tr("@info:tooltip", "Remove the shortcut"),
                    sel!(remove:),
                ),
                small(
                    "arrow.uturn.backward",
                    &tr("@info:tooltip", "Back to the default"),
                    sel!(usual:),
                ),
            )
        });
        let mut controls = vec![view_of(&keys)];
        if let Some((remove, back)) = &others {
            controls.extend([view_of(remove), view_of(back)]);
        }
        let (row, below) = beside(&shortcut.title, &controls, mtm);
        self.place(shortcut.action, &row);
        self.hears.ivars().keys.borrow_mut().push(Keys {
            action: shortcut.action,
            button: keys,
            others,
            usual: shortcut.usual.clone().unwrap_or_default(),
            below,
        });
        row
    }

    /// The row of a setting with its controls.
    fn row(&self, row: Row) -> Retained<NSView> {
        let mtm = self.window.mtm();
        let number = self.hears.ivars().rows.borrow().len();
        let hears = |control: &NSControl| {
            control.setTag(number as isize);
            // SAFETY: the window has the target, and the method takes the control.
            unsafe {
                control.setTarget(Some(&self.hears));
                control.setAction(Some(sel!(changed:)));
            }
        };
        let field = |width: f64| {
            let field = Field::new(mtm, NSRect::ZERO, "");
            field.setTag(number as isize);
            // SAFETY: the window has both, and closes before they go.
            unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*self.hears))) };
            wide(&field, width);
            field
        };
        let switch = || {
            let switch = NSSwitch::new(mtm);
            hears(&switch);
            switch
        };
        let mut wide_below = None;
        let mut controls = Vec::new();
        let shows = match &row.control {
            Control::Switch { .. } | Control::Autostart => {
                let switch = switch();
                controls.push(view_of(&switch));
                Shows::Switch(switch)
            }
            Control::Number {
                from,
                to,
                step,
                unit,
                zero,
            } => {
                // What stands for 0 may be longer than any number.
                let zero_width = label(zero, mtm).fittingSize().width;
                let field = field(72_f64.max(zero_width + 12.0));
                let stepper = NSStepper::new(mtm);
                stepper.setMinValue((*from).into());
                stepper.setMaxValue((*to).into());
                stepper.setIncrement((*step).into());
                stepper.setValueWraps(false);
                hears(&stepper);
                controls.push(view_of(&field));
                if !unit.is_empty() {
                    controls.push(view_of(&label(unit, mtm)));
                }
                controls.push(view_of(&stepper));
                Shows::Number {
                    field,
                    stepper,
                    range: *from..=*to,
                    zero: zero.clone(),
                    now: Cell::default(),
                }
            }
            Control::Slider { from, to } => {
                let slider = NSSlider::new(mtm);
                slider.setMinValue((*from).into());
                slider.setMaxValue((*to).into());
                slider.setContinuous(true);
                hears(&slider);
                wide(&slider, 200.0);
                let percent = label("", mtm);
                percent.setAlignment(NSTextAlignment::Right);
                wide(&percent, 48.0);
                controls.extend([view_of(&slider), view_of(&percent)]);
                Shows::Slider(slider, percent)
            }
            Control::Choice(choices) | Control::Radio(choices) => {
                let list = NSPopUpButton::new(mtm);
                if let Some(menu) = list.menu() {
                    // Added to the menu itself, as the button would drop a second choice with the same name.
                    for choice in choices {
                        let item = NSMenuItem::new(mtm);
                        item.setTitle(&text(&choice.text));
                        menu.addItem(&item);
                    }
                }
                hears(&list);
                hold(&[list.widthAnchor().constraintLessThanOrEqualToConstant(300.0)]);
                controls.push(view_of(&list));
                Shows::Choice(list, choices.iter().map(|choice| choice.value.clone()).collect())
            }
            Control::Text => {
                let field = field(220.0);
                controls.push(view_of(&field));
                Shows::Text(field)
            }
            Control::Lines => {
                let (area, lines) = lines(&self.hears, mtm);
                wide_below = Some(area);
                Shows::Lines(lines)
            }
            Control::Color | Control::OptionalColor { .. } => {
                let well = NSColorWell::new(mtm);
                hears(&well);
                wide(&well, 44.0);
                controls.push(view_of(&well));
                let switch = matches!(row.control, Control::OptionalColor { .. }).then(switch);
                controls.extend(switch.as_ref().map(|switch| view_of(switch)));
                Shows::Color(well, switch)
            }
            // The text says it all, the shortcuts are a page, and nothing can be taken over.
            Control::Info | Control::Shortcuts | Control::Import => Shows::Nothing,
        };
        for control in &controls {
            control.setAccessibilityLabel(Some(&text(row.title())));
        }
        let (mut shown, below) = beside(row.title(), &controls, mtm);
        if let Some(area) = wide_below {
            let both = column(8.0, mtm);
            fill(&both, &shown, 0.0);
            fill(&both, &area, 0.0);
            shown = view_of(&both);
        }
        self.place(row.key, &shown);
        self.hears.ivars().rows.borrow_mut().push(Shown { row, shows, below });
        shown
    }
}

/// Brings a row to what the settings say.
fn show(row: &Row, shows: &Shows, values: &Values, state: &Preferences, mac: &Mac) {
    let key = row.key;
    let works = values.works(key);
    let on = |on: bool| {
        if on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        }
    };
    let write = |field: &NSTextField, now: &str| {
        // What the user writes stays until it is done.
        if !state.writes(key) && field.stringValue().to_string() != now {
            field.setStringValue(&text(now));
        }
    };
    match shows {
        Shows::Switch(switch) => {
            let (is_on, turns) = values.turn(row, mac);
            switch.setState(on(is_on));
            enable(switch, turns.is_some());
        }
        Shows::Number {
            field,
            stepper,
            zero,
            now,
            ..
        } => {
            let number = values.number(key);
            write(field, &number_text(number, zero));
            stepper.setIntegerValue(number as isize);
            now.set(number);
            enable(field, works);
            enable(stepper, works);
        }
        Shows::Slider(slider, percent) => {
            let number = values.number(key);
            // The user may be further by now.
            let event = NSApplication::sharedApplication(slider.mtm()).currentEvent();
            if event.is_none_or(|event| event.r#type() != NSEventType::LeftMouseDragged) {
                slider.setDoubleValue(number.into());
            }
            percent.setStringValue(&text(&format!("{number} %")));
            enable(slider, works);
        }
        Shows::Choice(list, choices) => {
            let now = values.text(key);
            let place = choices.iter().position(|value| *value == now);
            list.selectItemAtIndex(place.unwrap_or_default() as isize);
            enable(list, works);
        }
        Shows::Text(field) => {
            write(field, &values.text(key));
            enable(field, works);
        }
        Shows::Lines(lines) => {
            let now = values.text(key);
            if lines.string().to_string().trim_end() != now {
                lines.setString(&text(&now));
            }
            lines.setEditable(works);
        }
        Shows::Color(well, switch) => {
            let now = look::color(&values.text(key));
            // One that is the same but for how it is written stays, as the user may be choosing it.
            if let Some(color) = &now
                && look::hex(&well.color()) != look::hex(color)
            {
                well.setColor(color);
            }
            well.setHidden(now.is_none() && switch.is_some());
            enable(well, works);
            if let Some(switch) = switch {
                switch.setState(on(values.turn(row, mac).0));
                enable(switch, works);
            }
        }
        Shows::Nothing => {}
    }
}

/// Lets a control work or not. One that already is that way stays untouched: the user may be writing in it.
fn enable(control: &NSControl, works: bool) {
    if control.isEnabled() != works {
        control.setEnabled(works);
    }
}

/// A number as its field shows it.
fn number_text(number: i32, zero: &str) -> String {
    if number == 0 && !zero.is_empty() {
        zero.to_owned()
    } else {
        number.to_string()
    }
}

/// Shows a text below a row, or nothing in its place.
fn tell(below: &NSTextField, now: &str) {
    below.setStringValue(&text(now));
    below.setHidden(now.is_empty());
}

fn view_of(view: &NSView) -> Retained<NSView> {
    Retained::from(view)
}

fn hold(all: &[Retained<NSLayoutConstraint>]) {
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(all));
}

fn wide(view: &NSView, width: f64) {
    hold(&[view.widthAnchor().constraintEqualToConstant(width)]);
}

fn label(title: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    NSTextField::labelWithString(&text(title), mtm)
}

/// Views below each other.
fn column(space: f64, mtm: MainThreadMarker) -> Retained<NSStackView> {
    let column = NSStackView::new(mtm);
    column.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    column.setAlignment(NSLayoutAttribute::Leading);
    column.setSpacing(space);
    column
}

/// Adds a view below the others, as wide as the column with `inset` at both sides.
fn fill(column: &NSStackView, view: &NSView, inset: f64) {
    column.addArrangedSubview(view);
    let width = column.widthAnchor();
    hold(&[view
        .widthAnchor()
        .constraintEqualToAnchor_constant(&width, -2.0 * inset)]);
}

/// A row with its label at the left and its controls at the right, and the text below the label.
fn beside(
    title: &str,
    controls: &[Retained<NSView>],
    mtm: MainThreadMarker,
) -> (Retained<NSView>, Retained<NSTextField>) {
    let name = NSTextField::wrappingLabelWithString(&text(title), mtm);
    let below = NSTextField::wrappingLabelWithString(&NSString::new(), mtm);
    below.setFont(Some(&NSFont::systemFontOfSize(NSFont::smallSystemFontSize())));
    below.setTextColor(Some(&NSColor::secondaryLabelColor()));
    let row = NSStackView::new(mtm);
    row.setSpacing(8.0);
    row.setDistribution(NSStackViewDistribution::Fill);
    let texts = column(2.0, mtm);
    for part in [&name, &below] {
        part.setSelectable(false);
        // The controls have what they need, and the text the rest.
        part.setContentCompressionResistancePriority_forOrientation(250.0, NSLayoutConstraintOrientation::Horizontal);
        texts.addArrangedSubview(part);
    }
    texts.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    row.addArrangedSubview(&texts);
    for control in controls {
        control.setContentHuggingPriority_forOrientation(750.0, NSLayoutConstraintOrientation::Horizontal);
        row.addArrangedSubview(control);
    }
    (view_of(&row), below)
}

/// The rows of a group in a box, with lines between them.
fn boxed(rows: &[Retained<NSView>], mtm: MainThreadMarker) -> Retained<NSView> {
    let inside = column(8.0, mtm);
    inside.setEdgeInsets(NSEdgeInsets {
        top: INSET,
        left: INSET,
        bottom: INSET,
        right: INSET,
    });
    for (number, row) in rows.iter().enumerate() {
        if number > 0 {
            let line = NSBox::new(mtm);
            line.setBoxType(NSBoxType::Separator);
            fill(&inside, &line, INSET);
        }
        fill(&inside, row, INSET);
    }
    let around = NSBox::new(mtm);
    around.setBoxType(NSBoxType::Custom);
    around.setCornerRadius(8.0);
    around.setBorderColor(&NSColor::separatorColor());
    around.setFillColor(&NSColor::quaternarySystemFillColor());
    let both = NSView::new(mtm);
    for part in [around.as_super(), inside.as_super()] {
        part.setTranslatesAutoresizingMaskIntoConstraints(false);
        both.addSubview(part);
        hold(&[
            part.topAnchor().constraintEqualToAnchor(&both.topAnchor()),
            part.bottomAnchor().constraintEqualToAnchor(&both.bottomAnchor()),
            part.leadingAnchor().constraintEqualToAnchor(&both.leadingAnchor()),
            part.trailingAnchor().constraintEqualToAnchor(&both.trailingAnchor()),
        ]);
    }
    both
}

/// A field for several lines, in a view that scrolls them.
fn lines(hears: &Hears, mtm: MainThreadMarker) -> (Retained<NSView>, Retained<NSTextView>) {
    let around = NSTextView::scrollableTextView(mtm);
    around.setTranslatesAutoresizingMaskIntoConstraints(false);
    hold(&[around.heightAnchor().constraintEqualToConstant(96.0)]);
    let lines = around
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok());
    let lines = lines.unwrap_or_else(|| NSTextView::new(mtm));
    around.setBorderType(NSBorderType::LineBorder);
    lines.setRichText(false);
    lines.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
    lines.setDelegate(Some(ProtocolObject::from_ref(hears)));
    (view_of(&around), lines)
}

/// The list at the left, as other windows of macOS have it.
fn pages_list(hears: &Hears, mtm: MainThreadMarker) -> Retained<NSTableView> {
    let list = NSTableView::new(mtm);
    list.setStyle(NSTableViewStyle::SourceList);
    list.setHeaderView(None);
    list.setBackgroundColor(&NSColor::clearColor());
    let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &text("page"));
    column.setWidth(SIDE - 2.0 * SPACE);
    list.addTableColumn(&column);
    // SAFETY: the window has the target with the list, and the method takes the list.
    unsafe {
        list.setDataSource(Some(ProtocolObject::from_ref(hears)));
        list.setDelegate(Some(ProtocolObject::from_ref(hears)));
        list.setTarget(Some(hears));
        list.setAction(Some(sel!(clicked:)));
    }
    list
}

fn scrolled(list: &NSTableView, mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let around = NSScrollView::new(mtm);
    around.setDocumentView(Some(list));
    around.setHasVerticalScroller(true);
    around.setDrawsBackground(false);
    around
}

/// An entry at the left: a page with its symbol, or what was found with its place below.
fn entry_view(entry: &Entry, mtm: MainThreadMarker) -> Retained<NSView> {
    let title = label(&entry.title, mtm);
    if let Some(page) = entry.page {
        let row = NSStackView::new(mtm);
        row.setSpacing(6.0);
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&text(symbol(page)), None);
        if let Some(image) = image {
            let image = NSImageView::imageViewWithImage(&image, mtm);
            wide(&image, 20.0);
            row.addArrangedSubview(&image);
        }
        row.addArrangedSubview(&title);
        return view_of(&row);
    }
    let both = column(1.0, mtm);
    let place = label(&entry.place, mtm);
    place.setFont(Some(&NSFont::systemFontOfSize(NSFont::smallSystemFontSize())));
    place.setTextColor(Some(&NSColor::secondaryLabelColor()));
    both.addArrangedSubview(&title);
    if !entry.place.is_empty() {
        both.addArrangedSubview(&place);
    }
    view_of(&both)
}

#[cfg(test)]
pub mod stage;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_shows_what_0_means() {
        assert_eq!(number_text(80, ""), "80");
        assert_eq!(number_text(0, ""), "0");
        assert_eq!(number_text(0, "Never"), "Never");
        assert_eq!(number_text(12, "Off"), "12");
    }

    #[test]
    fn every_page_has_a_symbol_of_macos() {
        for (page, _) in Preferences::pages() {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&text(symbol(page)), None);
            assert!(image.is_some(), "{page}");
        }
    }
}
