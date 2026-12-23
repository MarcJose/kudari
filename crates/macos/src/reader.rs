// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What `VoiceOver` knows of what Kudari draws itself: the text of the terminals and the tabs. AppKit
//! knows the buttons and fields.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use kudari_core::reader::{Reading, Unit};
use kudari_core::render::Rect;
use kudari_core::sessions::SessionId;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityElement, NSAccessibilityFocusedUIElementChangedNotification, NSAccessibilityPostNotification,
    NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey, NSAccessibilityPriorityLevel,
    NSAccessibilityRadioButtonRole, NSAccessibilitySelectedTextChangedNotification, NSAccessibilityTabButtonSubrole,
    NSAccessibilityTextAreaRole, NSAccessibilityValueChangedNotification, NSView, NSWindow, NSWorkspace,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSDictionary, NSInteger, NSKeyValueObservingOptions, NSNotFound, NSNumber,
    NSObjectNSKeyValueObserverRegistration, NSPoint, NSRange, NSRect, NSString, ns_string,
};

use crate::bar::Bar;
use crate::picture::area;
use crate::post::{self, Mail};

/// AppKit counts the units of UTF-16, and the core counts characters.
fn units(text: &str, characters: usize) -> usize {
    text.chars().take(characters).map(char::len_utf16).sum()
}

/// The characters before a place in units. One in the middle of a character is after that.
fn characters(text: &str, units: usize) -> usize {
    let mut at = 0;
    let before = text.chars().take_while(|letter| {
        let begins = at;
        at += letter.len_utf16();
        begins < units
    });
    before.count()
}

/// From one character to another, as AppKit writes that.
fn range(text: &str, start: usize, end: usize) -> NSRange {
    let start = units(text, start);
    NSRange::new(start, units(text, end).saturating_sub(start))
}

/// The characters that a range of AppKit begins and ends with.
fn span(text: &str, range: NSRange) -> (usize, usize) {
    let end = range.location.saturating_add(range.length);
    (characters(text, range.location), characters(text, end))
}

/// What is selected, or the place of the cursor as an empty selection.
fn selected(reading: &Reading) -> (usize, usize) {
    let (start, end) = reading
        .selection
        .or(reading.cursor.map(|place| (place, place)))
        .unwrap_or_default();
    (reading.offset(start), reading.offset(end))
}

/// What `VoiceOver` hears of, now that the text is another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct News {
    /// The echo of a key.
    value: bool,
    /// The user moved the cursor or selected something.
    selection: bool,
}

/// Output is announced on its own, and would come twice if this told of it as well.
fn news(before: &Reading, now: &Reading) -> News {
    let moved = now.typed && before.cursor != now.cursor;
    News {
        value: now.echo(before).is_some(),
        selection: moved || before.selection != now.selection,
    }
}

/// An area of a view as `VoiceOver` counts, from below on the screen.
fn on_screen(view: &NSView, area: NSRect) -> NSRect {
    let place = view.convertRect_toView(area, None);
    view.window()
        .map_or(NSRect::ZERO, |window| window.convertRectToScreen(place))
}

type Read = Box<dyn Fn() -> Option<(Reading, Rect)>>;

pub struct Text {
    /// Gives the text and where the terminal is in the view.
    read: Read,
    has_keyboard: Box<dyn Fn() -> bool>,
    view: Weak<NSView>,
    /// What `VoiceOver` knows.
    known: RefCell<Reading>,
}

define_class!(
    /// A terminal.
    // SAFETY: `NSAccessibilityElement` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSAccessibilityElement, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Text]
    pub struct Part;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Part {}

    impl Part {
        #[unsafe(method_id(accessibilityValue))]
        fn value(&self) -> Option<Retained<AnyObject>> {
            Some(NSString::from_str(&self.reading().text()).into())
        }

        #[unsafe(method(accessibilityNumberOfCharacters))]
        fn number_of_characters(&self) -> NSInteger {
            units(&self.reading().text(), usize::MAX) as NSInteger
        }

        #[unsafe(method(accessibilityVisibleCharacterRange))]
        fn visible_range(&self) -> NSRange {
            NSRange::new(0, units(&self.reading().text(), usize::MAX))
        }

        #[unsafe(method(accessibilitySelectedTextRange))]
        fn selected_range(&self) -> NSRange {
            let reading = self.reading();
            let (start, end) = selected(&reading);
            range(&reading.text(), start, end)
        }

        #[unsafe(method(isAccessibilityFocused))]
        fn is_focused(&self) -> bool {
            (self.ivars().has_keyboard)()
        }

        #[unsafe(method_id(accessibilitySelectedText))]
        fn selected_text(&self) -> Option<Retained<NSString>> {
            let reading = self.reading();
            let (start, end) = selected(&reading);
            Some(NSString::from_str(&reading.slice(start, end)))
        }

        #[unsafe(method(accessibilityInsertionPointLineNumber))]
        fn cursor_line(&self) -> NSInteger {
            self.reading().cursor.map_or(0, |(line, _)| line as NSInteger)
        }

        #[unsafe(method_id(accessibilityStringForRange:))]
        fn string_for(&self, range: NSRange) -> Option<Retained<NSString>> {
            Some(NSString::from_str(&self.piece(range)))
        }

        #[unsafe(method_id(accessibilityAttributedStringForRange:))]
        fn attributed_for(&self, range: NSRange) -> Option<Retained<NSAttributedString>> {
            Some(NSAttributedString::from_nsstring(&NSString::from_str(&self.piece(range))))
        }

        #[unsafe(method(accessibilityLineForIndex:))]
        fn line_for(&self, index: NSInteger) -> NSInteger {
            let reading = self.reading();
            let offset = characters(&reading.text(), index.max(0) as usize);
            reading.place(offset).0 as NSInteger
        }

        #[unsafe(method(accessibilityRangeForLine:))]
        fn range_for_line(&self, line: NSInteger) -> NSRange {
            let reading = self.reading();
            let line = usize::try_from(line).ok().filter(|line| *line < reading.lines.len());
            line.map_or(NSRange::new(NSNotFound as usize, 0), |line| {
                let (start, end) = reading.unit(reading.offset((line, 0)), Unit::Line);
                range(&reading.text(), start, end)
            })
        }

        /// The character at a point of the screen.
        #[unsafe(method(accessibilityRangeForPosition:))]
        fn range_for_position(&self, point: NSPoint) -> NSRange {
            let reading = self.reading();
            let place = self.ivars().view.load().and_then(|view| {
                let point = view.window()?.convertPointFromScreen(point);
                Some(view.convertPoint_fromView(point, None))
            });
            let offset = place.map_or(0, |place| reading.at((place.x, place.y)));
            let (start, end) = reading.unit(offset, Unit::Character);
            range(&reading.text(), start, end)
        }

        #[unsafe(method(accessibilityRangeForIndex:))]
        fn range_for_index(&self, index: NSInteger) -> NSRange {
            let reading = self.reading();
            let text = reading.text();
            let (start, end) = reading.unit(characters(&text, index.max(0) as usize), Unit::Character);
            range(&text, start, end)
        }

        #[unsafe(method(accessibilityFrameForRange:))]
        fn frame_for(&self, range: NSRange) -> NSRect {
            let reading = self.reading();
            let (start, end) = span(&reading.text(), range);
            let view = self.ivars().view.load();
            view.map_or(NSRect::ZERO, |view| on_screen(&view, area(&reading.area(start, end))))
        }

        #[unsafe(method(accessibilityFrame))]
        fn frame(&self) -> NSRect {
            let (place, view) = ((self.ivars().read)(), self.ivars().view.load());
            place.zip(view).map_or(NSRect::ZERO, |((_, place), view)| on_screen(&view, area(&place)))
        }
    }
);

impl Part {
    /// The terminal in `view` whose text and place `read` gives, and which knows whether the keys go
    /// to it.
    pub fn new(
        mtm: MainThreadMarker,
        view: &NSView,
        read: impl Fn() -> Option<(Reading, Rect)> + 'static,
        has_keyboard: impl Fn() -> bool + 'static,
    ) -> Retained<Self> {
        let known = read().map_or_default(|(reading, _)| reading);
        let part = Self::alloc(mtm).set_ivars(Text {
            read: Box::new(read),
            has_keyboard: Box::new(has_keyboard),
            view: Weak::new(view),
            known: RefCell::new(known),
        });
        // SAFETY: the initializer of `NSObject`.
        let part: Retained<Self> = unsafe { msg_send![super(part), init] };
        part.setAccessibilityElement(true);
        // SAFETY: a name that AppKit gives, and the view is one that has parts.
        unsafe {
            part.setAccessibilityRole(Some(NSAccessibilityTextAreaRole));
            part.setAccessibilityParent(Some(view));
        }
        part
    }

    pub fn name(&self, title: &str) {
        self.setAccessibilityLabel(Some(&NSString::from_str(title)));
    }

    /// The text as it is now, or the last one while the terminals are in use.
    fn reading(&self) -> Reading {
        (self.ivars().read)().map_or_else(|| self.ivars().known.borrow().clone(), |(reading, _)| reading)
    }

    fn piece(&self, range: NSRange) -> String {
        let reading = self.reading();
        let (start, end) = span(&reading.text(), range);
        reading.slice(start, end)
    }

    /// Tells `VoiceOver` what the user changed since the last time.
    pub fn tell(&self) {
        let now = self.reading();
        let before = self.ivars().known.replace(now.clone());
        let news = news(&before, &now);
        // SAFETY: names that AppKit gives, for something that VoiceOver knows.
        unsafe {
            if news.value {
                NSAccessibilityPostNotification(self, NSAccessibilityValueChangedNotification);
            }
            if news.selection {
                NSAccessibilityPostNotification(self, NSAccessibilitySelectedTextChangedNotification);
            }
        }
    }

    /// The terminal got the keyboard from another one.
    pub fn focused(&self) {
        // SAFETY: as above.
        unsafe { NSAccessibilityPostNotification(self, NSAccessibilityFocusedUIElementChangedNotification) };
    }
}

pub struct Knob {
    session: SessionId,
    bar: Weak<Bar>,
    selected: Cell<bool>,
}

define_class!(
    /// A tab, which the bar draws.
    // SAFETY: `NSAccessibilityElement` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSAccessibilityElement, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Knob]
    pub struct Tab;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Tab {}

    impl Tab {
        /// Tabs are radio buttons for AppKit, and one is on.
        #[unsafe(method_id(accessibilityValue))]
        fn value(&self) -> Option<Retained<AnyObject>> {
            Some(NSNumber::new_bool(self.ivars().selected.get()).into())
        }

        #[unsafe(method(accessibilityFrame))]
        fn frame(&self) -> NSRect {
            let bar = self.ivars().bar.load();
            let place = bar.and_then(|bar| Some(on_screen(&bar, bar.tab_area(self.ivars().session)?)));
            place.unwrap_or(NSRect::ZERO)
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let bar = self.ivars().bar.load();
            bar.map(|bar| bar.raise(self.ivars().session)).is_some()
        }

        #[unsafe(method(accessibilityPerformShowMenu))]
        fn show_menu(&self) -> bool {
            let bar = self.ivars().bar.load();
            bar.map(|bar| bar.show_menu(self.ivars().session)).is_some()
        }
    }
);

impl Tab {
    pub fn new(mtm: MainThreadMarker, bar: &Bar, session: SessionId) -> Retained<Self> {
        let tab = Self::alloc(mtm).set_ivars(Knob {
            session,
            bar: Weak::new(bar),
            selected: Cell::default(),
        });
        // SAFETY: the initializer of `NSObject`.
        let tab: Retained<Self> = unsafe { msg_send![super(tab), init] };
        tab.setAccessibilityElement(true);
        // SAFETY: names that AppKit gives, and the bar is the view with the tabs.
        unsafe {
            tab.setAccessibilityRole(Some(NSAccessibilityRadioButtonRole));
            tab.setAccessibilitySubrole(Some(NSAccessibilityTabButtonSubrole));
            tab.setAccessibilityParent(Some(bar));
        }
        tab
    }

    pub fn session(&self) -> SessionId {
        self.ivars().session
    }

    pub fn update(&self, title: &str, selected: bool) {
        self.setAccessibilityLabel(Some(&NSString::from_str(title)));
        if self.ivars().selected.replace(selected) != selected {
            // SAFETY: a name that AppKit gives, for something that VoiceOver knows.
            unsafe { NSAccessibilityPostNotification(self, NSAccessibilityValueChangedNotification) };
        }
    }
}

/// Has `VoiceOver` say `text` in a window: at once, or once it is done with what it says.
pub fn announce(window: &NSWindow, text: &str, at_once: bool) {
    let level = if at_once {
        NSAccessibilityPriorityLevel::High
    } else {
        NSAccessibilityPriorityLevel::Medium
    };
    let (text, level) = (NSString::from_str(text), NSNumber::new_isize(level.0));
    // SAFETY: names that AppKit gives, each with a value of its type.
    unsafe {
        let names = [NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey];
        let values: [&AnyObject; 2] = [&text, &level];
        let words = NSDictionary::from_slices(&names, &values);
        let what = NSAccessibilityAnnouncementRequestedNotification;
        NSAccessibilityPostNotificationWithUserInfo(window, what, Some(&words));
    }
}

define_class!(
    /// It hears of `VoiceOver` coming and going.
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    pub struct Watch;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Watch {}

    impl Watch {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn changed(&self, _: Option<&NSString>, _: Option<&AnyObject>, _: Option<&NSDictionary>, _: *mut c_void) {
            post::send(Mail::Listens);
        }
    }
);

/// Sends `Mail::Listens` now and each time that `VoiceOver` starts or ends, for as long as Kudari runs.
pub fn watch() {
    let watch = Watch::alloc().set_ivars(());
    // SAFETY: the initializer of `NSObject`.
    let watch: Retained<Watch> = unsafe { msg_send![super(watch), init] };
    // SAFETY: the observer has the method for it, and is never freed.
    unsafe {
        NSWorkspace::sharedWorkspace().addObserver_forKeyPath_options_context(
            &watch,
            ns_string!("voiceOverEnabled"),
            NSKeyValueObservingOptions::Initial,
            std::ptr::null_mut(),
        );
    }
    std::mem::forget(watch);
}

/// Whether `VoiceOver` runs.
pub fn listens() -> bool {
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(lines: &[&str], cursor: (usize, usize)) -> Reading {
        let columns = |line: &&str| (0..=line.chars().count()).collect();
        Reading {
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            columns: lines.iter().map(columns).collect(),
            cursor: Some(cursor),
            typed: true,
            ..Reading::default()
        }
    }

    #[test]
    fn units_become_characters_and_back() {
        let text = "a😀b";
        assert_eq!([0, 1, 2, 3, 9].map(|at| units(text, at)), [0, 1, 3, 4, 4]);
        assert_eq!([0, 1, 2, 3, 4, 9].map(|at| characters(text, at)), [0, 1, 2, 2, 3, 3]);
        assert_eq!(range(text, 1, 2), NSRange::new(1, 2));
        assert_eq!(span(text, NSRange::new(1, 2)), (1, 2));
        assert_eq!(span(text, NSRange::new(1, usize::MAX)), (1, 3));
    }

    #[test]
    fn only_what_the_user_does_is_news() {
        let before = reading(&["one", "$ ab"], (1, 4));
        let told = |now: &Reading| {
            let News { value, selection } = news(&before, now);
            (value, selection)
        };
        assert_eq!(told(&before), (false, false));
        assert_eq!(told(&reading(&["one", "$ abc"], (1, 5))), (true, true), "a key");
        assert_eq!(told(&reading(&["one", "$ ab"], (1, 3))), (false, true), "an arrow");
        let output = Reading {
            typed: false,
            ..reading(&["$ ab", "two", "$ "], (2, 2))
        };
        assert_eq!(told(&output), (false, false), "output is announced");
        let selection = Some(((0, 0), (0, 3)));
        let marked = Reading {
            selection,
            ..before.clone()
        };
        assert_eq!(told(&marked), (false, true));
        assert_eq!((selected(&marked), selected(&before)), ((0, 3), (8, 8)));
    }
}

/// What `VoiceOver` asks for, for `stage.rs`.
#[cfg(test)]
#[allow(dead_code)]
pub mod stage {
    use std::error::Error;
    use std::rc::Rc;

    use objc2_app_kit::{NSBackingStoreType, NSWindowStyleMask};
    use objc2_foundation::NSSize;

    use super::*;

    pub fn run(mtm: MainThreadMarker) -> Result<(), Box<dyn Error>> {
        let frame = NSRect::new(NSPoint::new(50.0, 60.0), NSSize::new(300.0, 100.0));
        // SAFETY: the initializer of `NSWindow` with a style that it knows.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: the window belongs to this function.
        unsafe { window.setReleasedWhenClosed(false) };
        let view = window.contentView().ok_or("no view")?;
        let text = Rc::new(RefCell::new(Reading {
            lines: vec!["a😀b".to_owned(), "$ ls".to_owned()],
            columns: vec![vec![0, 1, 3, 4], vec![0, 1, 2, 3, 4]],
            cursor: Some((1, 4)),
            cell: (10.0, 20.0),
            size: (300.0, 100.0),
            ..Reading::default()
        }));
        let place = Rect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 100.0,
        };
        let source = text.clone();
        let part = Part::new(mtm, &view, move || Some((source.borrow().clone(), place)), || true);
        part.name("Shell");

        // As VoiceOver does, through the methods of AppKit.
        let element: &NSAccessibilityElement = &part;
        let value = element.accessibilityValue().ok_or("no value")?;
        let value = value.downcast_ref::<NSString>().ok_or("no text")?.to_string();
        assert_eq!(value, "a😀b\n$ ls");
        assert_eq!(element.accessibilityLabel().ok_or("no name")?.to_string(), "Shell");
        assert_eq!(element.accessibilityNumberOfCharacters(), 9);
        assert_eq!(
            element.accessibilitySelectedTextRange(),
            NSRange::new(9, 0),
            "the cursor"
        );
        assert_eq!(element.accessibilityInsertionPointLineNumber(), 1);
        assert!(element.isAccessibilityFocused(), "it has the keyboard");
        assert_eq!(element.accessibilityRangeForLine(0), NSRange::new(0, 5));
        assert_eq!(element.accessibilityRangeForLine(1), NSRange::new(5, 4));
        assert_eq!(element.accessibilityRangeForLine(7).location, NSNotFound as usize);
        assert_eq!(element.accessibilityLineForIndex(6), 1);
        assert_eq!(element.accessibilityRangeForIndex(1), NSRange::new(1, 2), "the face");
        let piece = element
            .accessibilityStringForRange(NSRange::new(5, 4))
            .ok_or("no line")?;
        assert_eq!(piece.to_string(), "$ ls");
        assert_eq!(element.accessibilityFrame(), frame, "on the screen");
        let face = element.accessibilityFrameForRange(NSRange::new(1, 2));
        assert_eq!((face.origin.x, face.size.width), (60.0, 20.0));

        text.borrow_mut().selection = Some(((1, 2), (1, 4)));
        part.tell();
        assert_eq!(
            element.accessibilitySelectedText().ok_or("no selection")?.to_string(),
            "ls"
        );
        Ok(())
    }
}
