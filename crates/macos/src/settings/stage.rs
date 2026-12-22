// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window on the main thread, for the program of `src/stage.rs`.

// The other tests have it as well, but do not run it.
#![allow(dead_code)]

use std::error::Error;
use std::rc::Rc;

use kudari_core::runner::Runner;
use objc2_app_kit::NSEventModifierFlags;
use objc2_foundation::{NSNotFound, NSRange};

use super::*;
use crate::testing::{picture, settle};

struct Stage {
    settings: Rc<Settings>,
    surface: Rc<RefCell<Surface<Mac>>>,
}

impl Stage {
    /// Goes to a page as a click at the left does.
    fn open(&self, page: &str) {
        self.settings.turn(&mut self.surface.borrow_mut(), page);
        settle();
        self.settings.window.layoutIfNeeded();
    }

    fn now(&self, key: &str) -> String {
        Values::new(&self.surface.borrow().runner).text(key)
    }

    /// Does something with the controls of a row, and what follows from it.
    fn with(&self, key: &str, action: impl FnOnce(&Shows, &Frame)) {
        let found = {
            let rows = self.settings.hears.ivars().rows.borrow();
            let shown = rows.iter().find(|shown| shown.row.key == key);
            shown.map(|shown| action(&shown.shows, &self.settings.window)).is_some()
        };
        assert!(found, "{key} is on the page");
        settle();
    }
}

/// Everything on the page has a size, and nothing is outside of the page.
fn fits(view: &NSView, page: &NSView, name: &str) {
    for part in view.subviews() {
        if part.isHidden() {
            continue;
        }
        let area = part.convertRect_toView(part.bounds(), Some(page));
        let whole = page.bounds().size;
        assert!(
            area.size.width > 0.0 && area.size.height > 0.0,
            "{name}: {part:?} at {area:?}"
        );
        assert!(
            area.origin.x >= -1.0 && area.origin.x + area.size.width <= whole.width + 1.0,
            "{name}: {part:?} at {area:?} in {whole:?}"
        );
        // What a control has inside is its own.
        if part.downcast_ref::<NSControl>().is_none() && part.downcast_ref::<NSScrollView>().is_none() {
            fits(&part, page, name);
        }
    }
}

pub fn run(mtm: MainThreadMarker) -> Result<(), Box<dyn Error>> {
    let surface = Rc::new(RefCell::new(Surface::new(Runner::new(Mac::default()))));
    let settings = Rc::new(Settings::new(&surface.borrow(), None, mtm));
    let stage = Stage {
        settings: settings.clone(),
        surface: surface.clone(),
    };
    post::open(move |mails| {
        for mail in mails {
            if let Mail::Settings(wish) = mail {
                settings.hear(wish, &mut surface.borrow_mut());
            }
        }
    });
    stage.settings.present();
    settle();

    for scheme in ["light", "dark"] {
        look::set_scheme(scheme, mtm);
        for (page, _) in Preferences::pages() {
            stage.open(page);
            let sheet = stage.settings.page.documentView().ok_or("no page")?;
            let height = sheet.bounds().size.height;
            // The whole page, with the title.
            stage
                .settings
                .window
                .setContentSize(NSSize::new(SIZE.width, height.max(SIZE.height - 28.0) + 28.0));
            settle();
            let content = stage.settings.window.contentView().ok_or("no content")?;
            // SAFETY: the view above that of the window, which draws its frame, lives as long.
            let whole = unsafe { content.superview() }.ok_or("no frame")?;
            picture(&whole, &format!("settings-{page}-{scheme}"))?;
            stage.settings.window.setContentSize(SIZE);
            settle();
            assert!(height > 100.0, "{page} has rows");
            fits(&sheet, &sheet, page);
            // Each group has the whole width.
            let groups = sheet.subviews().firstObject().ok_or("no groups")?;
            for group in groups.subviews() {
                let wide =
                    group.alignmentRectForFrame(group.frame()).size.width - (sheet.bounds().size.width - 2.0 * SPACE);
                assert!(wide.abs() < 1.0, "{page}: {group:?} is {wide} too wide");
            }
            for shown in stage.settings.hears.ivars().rows.borrow().iter() {
                if let Shows::Number { field, .. } = &shown.shows {
                    let needs = field.cell().map_or_default(|cell| cell.cellSize().width);
                    assert!(needs <= field.bounds().size.width, "{} is cut off", shown.row.key);
                }
            }
        }
    }

    // The keys go through the pages at the left.
    stage.open("window");
    stage
        .settings
        .list
        .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(1), false);
    settle();
    assert_eq!(stage.settings.state.borrow().page(), "behavior");

    // The controls change the settings, and show what those are.
    stage.open("window");
    assert_eq!(stage.now("ShowTabBar"), "true");
    stage.with("ShowTabBar", |shows, _| {
        let Shows::Switch(switch) = shows else {
            panic!("a switch")
        };
        assert_eq!(switch.state(), NSControlStateValueOn);
        // SAFETY: the button is of AppKit, and any sender will do.
        unsafe { switch.performClick(None) };
    });
    assert_eq!(stage.now("ShowTabBar"), "false");
    stage.with("Width", |shows, _| {
        let Shows::Number { stepper, .. } = shows else {
            panic!("a number")
        };
        stepper.setIntegerValue(stepper.integerValue() - 1);
        // SAFETY: the action of the control, for its own target.
        unsafe { stepper.sendAction_to(stepper.action(), stepper.target().as_deref()) };
    });
    let width: i32 = stage.now("Width").parse()?;
    stage.with("Width", |shows, _| {
        let Shows::Number { field, stepper, .. } = shows else {
            panic!("a number")
        };
        assert_eq!(field.stringValue().to_string(), width.to_string());
        assert_eq!(stepper.integerValue(), width as isize);
    });

    // A text counts once its field loses the keyboard.
    let page = Preferences::pages().into_iter().find(|(page, _)| {
        stage.open(page);
        let rows = stage.settings.hears.ivars().rows.borrow();
        rows.iter().any(|shown| shown.row.key == "Command")
    });
    assert!(page.is_some(), "a page has the command");
    stage.with("Command", |shows, window| {
        let Shows::Text(field) = shows else { panic!("a text") };
        assert!(window.makeFirstResponder(Some(field)));
        let editor = field
            .currentEditor()
            .and_then(|editor| editor.downcast::<NSTextView>().ok());
        // SAFETY: a text for a field that is written in.
        unsafe {
            editor
                .unwrap()
                .insertText_replacementRange(&text("/bin/sh"), NSRange::new(NSNotFound as usize, 0));
        }
    });
    stage.with("Command", |shows, _| {
        let Shows::Text(field) = shows else { panic!("a text") };
        assert!(field.currentEditor().is_some(), "the user still writes");
        assert_eq!(field.stringValue().to_string(), "/bin/sh");
    });
    assert_eq!(stage.now("Command"), "");
    stage.with("Command", |_, window| assert!(window.makeFirstResponder(None)));
    assert_eq!(stage.now("Command"), "/bin/sh");

    // A shortcut takes the next key, which does nothing else then.
    stage.open(SHORTCUTS);
    wish(Wish::Record("edit_find_next"));
    settle();
    let key = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::ZERO,
        NSEventModifierFlags::Command,
        0.0,
        stage.settings.window.windowNumber(),
        None,
        &text("w"),
        &text("w"),
        false,
        0x0d,
    );
    assert!(stage.settings.window.performKeyEquivalent(&*key.ok_or("no event")?));
    settle();
    let keys = preferences::shortcuts(stage.surface.borrow().runner.front());
    let next = keys.iter().find(|shortcut| shortcut.action == "edit_find_next");
    assert_eq!(next.ok_or("no shortcut")?.sequences, ["Meta+W"]);
    assert!(stage.settings.window.isVisible());

    // The search shows what it found, and goes there.
    wish(Wish::Find("tab bar".to_owned()));
    settle();
    assert!(stage.settings.list.numberOfRows() > 0);
    let whole = stage.settings.window.contentView().ok_or("no content")?;
    picture(&whole, "settings-search")?;
    wish(Wish::Choose(0));
    settle();
    assert_eq!(stage.settings.state.borrow().page(), "window");
    assert!(!stage.settings.searches());
    assert_eq!(stage.settings.list.numberOfRows(), Preferences::pages().len() as isize);
    picture(&whole, "settings-found")?;
    Ok(())
}
