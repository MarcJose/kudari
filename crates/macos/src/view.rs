// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The view with the terminals of the tab in front: what AppKit reports goes to the surface of the
//! core, and what that gives back is drawn here.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use kudari_core::colors;
use kudari_core::fonts::{Face, Source};
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::render::Rect;
use kudari_core::sessions::TerminalId;
use kudari_core::surface::{Drawn, Motion, Pointer, Shape, Surface, Wheel};
use kudari_core::view::{Physical, WHEEL_NOTCH};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibilityUnignoredChildren, NSCursor, NSDragOperation, NSDraggingContext, NSDraggingInfo, NSDraggingSession,
    NSDraggingSource, NSEvent, NSEventModifierFlags, NSEventPhase, NSGraphicsContext, NSHorizontalDirections,
    NSResponder, NSTextInputClient, NSTrackingArea, NSTrackingAreaOptions, NSVerticalDirections, NSView,
};
use objc2_core_foundation::CGFloat;
use objc2_core_graphics::CGContext;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSAttributedString, NSAttributedStringKey, NSNotFound, NSPoint, NSRange, NSRangePointer,
    NSRect, NSString, NSUInteger,
};

use crate::carry;
use crate::fields;
use crate::fonts::{self, MacFonts};
use crate::keys;
use crate::picture::{Scene, area, color};
use crate::post::{self, Mail};
use crate::reader::{self, Part};
use crate::services::Mac;

/// The terminals. All of them live on the main thread.
pub type Terminals = Rc<RefCell<Surface<Mac>>>;

/// Pixels of a touchpad for each pixel that the history moves.
const TOUCHPAD: f64 = 1.0;

/// A terminal as the last frame has it.
struct Pane {
    place: Rect,
    scene: Scene,
}

/// What the input method made of a key, while it has it.
#[derive(Default)]
struct Typed {
    text: String,
    /// It does what the key stands for, as a new line for Return, which is no text.
    command: bool,
}

#[derive(Default)]
pub struct Ivars {
    terminals: OnceCell<Terminals>,
    panes: RefCell<Vec<Pane>>,
    typed: RefCell<Option<Typed>>,
    /// The text that the input method composes, as with a dead key or for Chinese.
    marked: RefCell<String>,
    /// Where the cursor of the active terminal is, for the window of the input method.
    cursor: Cell<Option<Rect>>,
    /// The mouse is over the view.
    inside: Cell<bool>,
    /// The modifiers that were held at the last change of them.
    held: Cell<Modifiers>,
    /// The terminals in front as `VoiceOver` knows them, and the one of them with the keyboard.
    parts: RefCell<Vec<(TerminalId, Retained<Part>)>>,
    spoken: Cell<Option<TerminalId>>,
    /// What the touchpad moved and no whole pixel yet.
    rest: Cell<f64>,
}

define_class!(
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct TerminalView;

    impl TerminalView {
        /// Lines go down, as in the core.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// The terminals, and what covers them.
        #[unsafe(method_id(accessibilityChildren))]
        fn children(&self) -> Option<Retained<NSArray>> {
            Some(self.accessible())
        }

        /// The one that takes the keys.
        #[unsafe(method_id(accessibilityFocusedUIElement))]
        fn focused_element(&self) -> Retained<AnyObject> {
            self.divide();
            self.active_part().map_or_else(|| self.retain().into(), |(_, part)| part.into())
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        /// A click into a window behind others goes to the terminal as well.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            self.focus(true);
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            self.focus(false);
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.paint();
            self.draw();
            // The app may have something to do after a frame, and another one may be due.
            post::send(Mail::React);
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.setNeedsDisplay(true);
        }

        /// macOS became light or dark, or the accent color is another one.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            post::send(Mail::Look);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.key(event);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            if let Some(terminals) = self.ivars().terminals.get() {
                terminals.borrow_mut().key_up(keys::modifiers(event.modifierFlags()));
            }
            self.after();
        }

        /// A modifier went down or up.
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            let Some(terminals) = self.ivars().terminals.get() else {
                return;
            };
            let held = keys::modifiers(event.modifierFlags());
            let before = self.ivars().held.replace(held);
            if held.contains(before) && held != before {
                terminals.borrow_mut().key(Key::Other, Physical::default(), held, "");
            } else {
                terminals.borrow_mut().key_up(held);
            }
            self.after();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.pressed(event, MouseButton::Left);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.pressed(event, MouseButton::Right);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            if event.buttonNumber() == 2 {
                self.pressed(event, MouseButton::Middle);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.released(event);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            self.released(event);
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            self.released(event);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.moved(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.moved(event);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            self.moved(event);
        }

        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, event: &NSEvent) {
            self.moved(event);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _: &NSEvent) {
            self.ivars().inside.set(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.ivars().inside.set(false);
            if let Some(terminals) = self.ivars().terminals.get() {
                terminals.borrow_mut().left();
            }
            NSCursor::arrowCursor().set();
            self.after();
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.turned(event);
        }

        /// The mouse brings something that the terminals take.
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let load = carry::read(&info.draggingPasteboard());
            let NSPoint { x, y } = self.convertPoint_fromView(info.draggingLocation(), None);
            let taken = load.map(|load| post::send(Mail::Dropped(x, y, load)));
            taken.is_some()
        }
    }

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for TerminalView {}

    // SAFETY: the method has the type of the protocol.
    unsafe impl NSDraggingSource for TerminalView {
        /// Text that leaves the terminals stays in them as well.
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn carried(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }
    }

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSTextInputClient for TerminalView {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insert_text(&self, string: &AnyObject, _: NSRange) {
            self.insert(&text_of(string));
        }

        #[unsafe(method(doCommandBySelector:))]
        unsafe fn do_command(&self, _: Sel) {
            if let Some(typed) = &mut *self.ivars().typed.borrow_mut() {
                typed.command = true;
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn set_marked_text(&self, string: &AnyObject, _: NSRange, _: NSRange) {
            self.mark(text_of(string));
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            self.mark(String::new());
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            nothing()
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let marked = self.ivars().marked.borrow();
            if marked.is_empty() {
                return nothing();
            }
            NSRange::new(0, marked.encode_utf16().count())
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            !self.ivars().marked.borrow().is_empty()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn attributed_substring(
            &self,
            _: NSRange,
            _: NSRangePointer,
        ) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        /// Where the window of the input method goes: below the cursor, on the screen.
        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn first_rect(&self, _: NSRange, _: NSRangePointer) -> NSRect {
            let Some(cursor) = self.ivars().cursor.get() else {
                return NSRect::ZERO;
            };
            let place = self.convertRect_toView(area(&cursor), None);
            self.window().map_or(NSRect::ZERO, |window| window.convertRectToScreen(place))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index(&self, _: NSPoint) -> NSUInteger {
            nothing().location
        }
    }
);

/// No range of the text, as AppKit names it.
fn nothing() -> NSRange {
    NSRange::new(NSNotFound as NSUInteger, 0)
}

/// The text of a string that may have attributes.
fn text_of(string: &AnyObject) -> String {
    if let Some(attributed) = string.downcast_ref::<NSAttributedString>() {
        return attributed.string().to_string();
    }
    string.downcast_ref::<NSString>().map_or_default(NSString::to_string)
}

/// The text of an event, which may have none.
fn characters(text: Option<Retained<NSString>>) -> String {
    text.map_or_default(|text| text.to_string())
}

impl TerminalView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let view = Self::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: the initializer of `NSView`.
        let view: Retained<Self> = unsafe { msg_send![super(view), initWithFrame: frame] };
        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the view owns the area, and the area is in the view; nothing more is given.
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&view),
                None,
            )
        };
        view.addTrackingArea(&tracking);
        view.registerForDraggedTypes(&carry::types());
        view
    }

    /// Shows `terminals` from now on.
    pub fn connect(&self, terminals: Terminals) {
        let _ = self.ivars().terminals.set(terminals);
    }

    /// Lets the app do what follows an event, once AppKit is done with it.
    #[expect(clippy::unused_self, reason = "said where it happens, as in the other interfaces")]
    fn after(&self) {
        post::send(Mail::React);
    }

    /// Shows what an event changed: the pointer, where an input method composes, and a frame.
    pub fn refresh(&self) {
        self.tell();
        let Some(surface) = self
            .ivars()
            .terminals
            .get()
            .and_then(|terminals| terminals.try_borrow().ok())
        else {
            return;
        };
        if self.ivars().inside.get() {
            let cursor = match surface.pointer() {
                Pointer::Arrow => NSCursor::arrowCursor(),
                Pointer::Text => NSCursor::IBeamCursor(),
                Pointer::Hand => NSCursor::pointingHandCursor(),
                Pointer::LeftRight => NSCursor::columnResizeCursorInDirections(NSHorizontalDirections::All),
                Pointer::UpDown => NSCursor::rowResizeCursorInDirections(NSVerticalDirections::All),
            };
            cursor.set();
        }
        self.ivars().cursor.set(surface.cursor());
        if surface.redraw() {
            self.setNeedsDisplay(true);
        }
    }

    /// Has a part for each terminal in front, which it keeps while that is there.
    fn divide(&self) {
        let Some(terminals) = self.ivars().terminals.get() else {
            return;
        };
        let Ok(surface) = terminals.try_borrow() else {
            return;
        };
        let tabs = surface.model().map_or_default(|model| model.tabs.as_slice());
        let title = tabs.iter().find(|tab| tab.selected).map(|tab| tab.title.clone());
        let shown: Vec<_> = surface.shown().collect();
        drop(surface);
        let mut before = self.ivars().parts.take();
        let parts = shown.into_iter().map(|id| {
            let known = before.iter().position(|(known, _)| *known == id);
            let part = known.map_or_else(
                || {
                    let terminals = terminals.clone();
                    let read = move || {
                        let surface = terminals.try_borrow().ok()?;
                        Some((surface.reading(id)?, surface.area(id)?))
                    };
                    let view = Weak::new(self);
                    let has_keyboard = move || view.load().is_some_and(|view| view.has_keyboard(id));
                    Part::new(self.mtm(), self, read, has_keyboard)
                },
                |known| before.swap_remove(known).1,
            );
            part.name(title.as_deref().unwrap_or_default());
            (id, part)
        });
        let parts = parts.collect();
        self.ivars().parts.replace(parts);
    }

    fn active_part(&self) -> Option<(TerminalId, Retained<Part>)> {
        let active = self.ivars().terminals.get()?.try_borrow().ok()?.active()?;
        let parts = self.ivars().parts.borrow();
        parts.iter().find(|(id, _)| *id == active).cloned()
    }

    /// Whether the keys go to this terminal.
    fn has_keyboard(&self, id: TerminalId) -> bool {
        let first = self.window().filter(|window| window.isKeyWindow());
        let first = first.and_then(|window| window.firstResponder());
        let here = first.is_some_and(|first| *first == ***self);
        let terminals = self.ivars().terminals.get();
        let active = terminals.and_then(|terminals| terminals.try_borrow().ok()?.active());
        here && active == Some(id)
    }

    fn accessible(&self) -> Retained<NSArray> {
        // A view over the terminals has the place of theirs.
        let views = self.subviews();
        let covers = views.iter().filter(|view| !view.isHidden()).map(Into::into);
        let mut children: Vec<Retained<AnyObject>> = covers.collect();
        if children.is_empty() {
            self.divide();
            children.extend(self.ivars().parts.borrow().iter().map(|(_, part)| part.clone().into()));
        }
        let children = NSArray::from_retained_slice(&children);
        // SAFETY: they are views and elements.
        unsafe { NSAccessibilityUnignoredChildren(&children) }
    }

    /// Tells `VoiceOver` what changed, and has it say new output.
    fn tell(&self) {
        let Some(terminals) = self.ivars().terminals.get() else {
            return;
        };
        let said = {
            let Ok(mut surface) = terminals.try_borrow_mut() else {
                return;
            };
            if !surface.listens() {
                return;
            }
            surface.heard(Instant::now())
        };
        self.divide();
        for (_, part) in &*self.ivars().parts.borrow() {
            part.tell();
        }
        let active = self.active_part();
        let spoken = active.as_ref().map(|(id, _)| *id);
        if self.ivars().spoken.replace(spoken) != spoken
            && let Some((_, part)) = active
        {
            part.focused();
        }
        if let Some((window, said)) = self.window().zip(said) {
            reader::announce(&window, &said, false);
        }
    }

    /// The terminals got the keyboard, or something else has it now.
    fn focus(&self, focused: bool) {
        if !focused && !self.ivars().marked.borrow().is_empty() {
            self.mark(String::new());
        }
        if let Some(terminals) = self.ivars().terminals.get() {
            terminals.borrow_mut().focus(focused);
        }
        self.after();
    }

    /// Draws the frames that are due.
    fn paint(&self) {
        let Some(mut surface) = self
            .ivars()
            .terminals
            .get()
            .and_then(|terminals| terminals.try_borrow_mut().ok())
        else {
            return;
        };
        let bounds = self.bounds();
        let ratio = self.window().map_or(1.0, |window| window.backingScaleFactor());
        surface.set_sides(bounds.size.width, bounds.size.height, ratio);
        let now = Instant::now();
        if surface.next(now).is_some_and(|due| due <= now) {
            surface.tick(now);
        }
        if !surface.take_redraw() {
            return;
        }
        let mut panes = Vec::new();
        surface.frame(
            u32::MAX,
            |Drawn {
                 sheet, place, corner, ..
             }| {
                let Some(sheet) = sheet else {
                    return;
                };
                // On a whole pixel of the screen, as the cells are.
                let whole = |at: f64| (at * ratio).round() / ratio;
                panes.push(Pane {
                    place: Rect {
                        x: whole(corner.0),
                        y: whole(corner.1),
                        width: place.width,
                        height: place.height,
                    },
                    scene: sheet.scene(),
                });
            },
        );
        self.ivars().panes.replace(panes);
    }

    fn draw(&self) {
        let Some(context) = NSGraphicsContext::currentContext() else {
            return;
        };
        let context = context.CGContext();
        let Some(surface) = self
            .ivars()
            .terminals
            .get()
            .and_then(|terminals| terminals.try_borrow().ok())
        else {
            return;
        };
        let opacity = f64::from(surface.runner.settings().opacity.clamp(0, 100)) / 100.0;
        let all = self.bounds();
        CGContext::set_fill_color_with_color(Some(&context), Some(&color(colors::active().background, opacity)));
        CGContext::fill_rect(Some(&context), all);
        for Pane { place, scene } in &*self.ivars().panes.borrow() {
            CGContext::save_g_state(Some(&context));
            CGContext::clip_to_rect(Some(&context), area(place));
            CGContext::translate_ctm(Some(&context), place.x, place.y);
            scene.draw(&context);
            CGContext::restore_g_state(Some(&context));
        }
        for shape in surface.shapes() {
            draw_shape(&context, &shape);
        }
    }

    fn key(&self, event: &NSEvent) {
        let Some(terminals) = self.ivars().terminals.get() else {
            return;
        };
        let code = event.keyCode();
        let held = keys::modifiers(event.modifierFlags());
        let all = characters(event.characters());
        let text = keys::text(&all);
        let unshifted = characters(event.charactersIgnoringModifiers());
        let base = characters(event.charactersByApplyingModifiers(NSEventModifierFlags::empty()));
        // An input method gets no shortcut, but every key while it composes.
        let shortcut = held.intersects(Modifiers::CONTROL | Modifiers::META);
        if !shortcut || !self.ivars().marked.borrow().is_empty() {
            self.ivars().typed.replace(Some(Typed::default()));
            self.interpretKeyEvents(&NSArray::from_slice(&[event]));
            let typed = self.ivars().typed.take().unwrap_or_default();
            eprintln!(
                "key {code:#x} text {text:?} typed {:?} command {} marked {:?}",
                typed.text,
                typed.command,
                self.ivars().marked.borrow()
            );
            if !typed.command && (typed.text.is_empty() || typed.text != text) {
                let mut surface = terminals.borrow_mut();
                // A text of its own, or nothing, as for a dead key or one that moves in a list.
                if typed.text.is_empty() {
                    surface.touched(held);
                } else {
                    surface.commit(&typed.text);
                }
                drop(surface);
                self.after();
                return;
            }
        }
        // A key that types what it says, a shortcut, or one without a text.
        let typing = keys::typed(held, text, &unshifted);
        let (key, keypad) = keys::key(code, if typing == held { &unshifted } else { text });
        let text = keys::text(keys::signed(held, text, &unshifted));
        let with = if keypad { typing | Modifiers::KEYPAD } else { typing };
        let physical = keys::physical(code, &base);
        let mut surface = terminals.borrow_mut();
        if held.contains(Modifiers::META) {
            // Command types nothing, whether it has a shortcut or not.
            surface.touched(held);
            let runs = surface.shortcut(key, with, text.chars().next())
                || keys::digit(held, physical).is_some_and(|digit| surface.shortcut(digit, held, None));
            if !runs {
                surface.type_key(key, physical, with, "");
            }
        } else {
            surface.key(key, physical, with, text);
        }
        drop(surface);
        self.after();
    }

    /// Runs the shortcut of a key while a field beside the terminals has the keyboard.
    pub fn shortcut_beside(&self, event: &NSEvent) -> bool {
        let Some(terminals) = self.ivars().terminals.get() else {
            return false;
        };
        let held = keys::modifiers(event.modifierFlags());
        let all = characters(event.characters());
        let text = keys::text(&all);
        let unshifted = characters(event.charactersIgnoringModifiers());
        let typing = keys::typed(held, text, &unshifted);
        let (key, _) = keys::key(event.keyCode(), if typing == held { &unshifted } else { text });
        if keys::writes(typing, key) || fields::does(event) {
            return false;
        }
        let text = keys::text(keys::signed(held, text, &unshifted));
        let runs = terminals.borrow_mut().shortcut_beside(key, typing, text.chars().next());
        if runs {
            self.after();
        }
        runs
    }

    /// The input method typed `text`.
    fn insert(&self, text: &str) {
        if !self.ivars().marked.borrow().is_empty() {
            self.mark(String::new());
        }
        if let Some(typed) = &mut *self.ivars().typed.borrow_mut() {
            typed.text.push_str(text);
            return;
        }
        // Not for a key, as from the panel with emoji.
        if let Some(terminals) = self.ivars().terminals.get() {
            terminals.borrow_mut().commit(text);
        }
        self.after();
    }

    /// The input method composes `text`, or nothing any more.
    fn mark(&self, text: String) {
        if let Some(terminals) = self.ivars().terminals.get() {
            terminals.borrow_mut().compose(&text);
        }
        self.ivars().marked.replace(text);
        self.after();
    }

    /// Where `event` happened in the view, with the modifiers held.
    fn motion(&self, event: &NSEvent) -> Motion {
        let place = self.convertPoint_fromView(event.locationInWindow(), None);
        Motion {
            x: place.x,
            y: place.y,
            held: keys::modifiers(event.modifierFlags()),
        }
    }

    fn pressed(&self, event: &NSEvent, button: MouseButton) {
        if let Some(window) = self.window() {
            window.makeFirstResponder(Some(self));
        }
        if let Some(terminals) = self.ivars().terminals.get() {
            terminals.borrow_mut().pressed(self.motion(event), button);
        }
        self.after();
    }

    fn released(&self, event: &NSEvent) {
        if let Some(terminals) = self.ivars().terminals.get() {
            let motion = self.motion(event);
            let (x, y) = (motion.x, motion.y);
            if terminals.borrow_mut().released(motion) {
                post::send(Mail::TerminalMenu(x, y));
            }
        }
        self.after();
    }

    fn moved(&self, event: &NSEvent) {
        if let Some(terminals) = self.ivars().terminals.get() {
            let carried = {
                let mut terminals = terminals.borrow_mut();
                terminals.moved(self.motion(event));
                terminals.take_carried()
            };
            if let Some(text) = carried {
                carry::begin(self, ProtocolObject::from_ref(self), event, &text);
            }
        }
        self.after();
    }

    /// A wheel or a touchpad moved: AppKit counts up as the core does.
    fn turned(&self, event: &NSEvent) {
        let Some(terminals) = self.ivars().terminals.get() else {
            return;
        };
        let motion = self.motion(event);
        let wheel = if event.hasPreciseScrollingDeltas() {
            if event.phase() == NSEventPhase::Began {
                terminals.borrow_mut().touched_pad();
                self.ivars().rest.set(0.0);
            }
            let moved = event.scrollingDeltaY() * TOUCHPAD + self.ivars().rest.get();
            let whole = moved.trunc();
            self.ivars().rest.set(moved - whole);
            Wheel::Pixels(whole as i32)
        } else {
            Wheel::Angle((event.scrollingDeltaY() * WHEEL_NOTCH).round() as i32)
        };
        if wheel != Wheel::Pixels(0) && wheel != Wheel::Angle(0) {
            terminals.borrow_mut().turned(motion, wheel);
        }
        self.after();
    }
}

/// Draws what the surface writes over the terminals.
fn draw_shape(context: &CGContext, shape: &Shape<crate::fonts::Choice>) {
    match shape {
        Shape::Fill {
            rect,
            color: ink,
            alpha,
            ..
        } => {
            CGContext::set_fill_color_with_color(Some(context), Some(&color(*ink, *alpha)));
            CGContext::fill_rect(Some(context), area(rect));
        }
        Shape::Frame { rect, color: ink } => {
            CGContext::set_fill_color_with_color(Some(context), Some(&color(*ink, 1.0)));
            let Rect { x, y, width, height } = *rect;
            for side in [
                Rect { height: 1.0, ..*rect },
                Rect {
                    y: y + height - 1.0,
                    height: 1.0,
                    ..*rect
                },
                Rect { width: 1.0, ..*rect },
                Rect {
                    x: x + width - 1.0,
                    width: 1.0,
                    ..*rect
                },
            ] {
                CGContext::fill_rect(Some(context), area(&side));
            }
        }
        Shape::Text {
            text,
            place,
            color: ink,
            choice,
        } => {
            let fonts = MacFonts::new(choice);
            let ascent: CGFloat = choice.cell(0, 1.0).ascent;
            let ink = color(*ink, 1.0);
            for piece in fonts.shape(Face::Regular, text) {
                let (glyphs, places): (Vec<u16>, Vec<[f64; 2]>) = piece
                    .glyphs
                    .iter()
                    .filter_map(|(glyph, (right, down))| {
                        let glyph = u16::try_from(*glyph).ok()?;
                        Some((glyph, [place.0 + right, place.1 + ascent + down]))
                    })
                    .unzip();
                fonts::draw(context, &piece.font.0, &glyphs, &places, &ink, fonts.smooth());
            }
        }
    }
}
