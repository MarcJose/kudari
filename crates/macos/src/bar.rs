// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The bar below the terminals: new tabs, the tabs, and the buttons of the window. macOS has tabs only
//! for windows with a title, so Kudari draws its own in the same way, with the colors of the system.

use std::cell::{Cell, OnceCell, RefCell};

use kudari_core::app::Tab;
use kudari_core::i18n::tr;
use kudari_core::sessions::SessionId;
use kudari_core::settings::Settings;
use kudari_core::tabs::{self, Inks, Turns};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityUnignoredChildren, NSAutoresizingMaskOptions, NSBezelStyle, NSBezierPath, NSButton,
    NSButtonType, NSColor, NSCompositingOperation, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSFont,
    NSFontAttributeName, NSForegroundColorAttributeName, NSImage, NSLineBreakMode, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSRectFill, NSResponder, NSStringDrawing, NSTextAlignment, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSData, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use crate::look;
use crate::post::{self, Mail};
use crate::reader;

/// How high the bar is.
pub const HEIGHT: f64 = 36.0;
/// How wide its buttons are, and how high.
pub const BUTTON: f64 = 28.0;
/// The space at the ends of the bar, and that around a tab.
pub const GAP: f64 = 4.0;
/// A tab is not wider than this, however few there are.
const WIDEST: f64 = 200.0;
/// Nor narrower than this: more of them reach out of the bar.
const NARROWEST: f64 = 64.0;
/// How large the pictures in a tab are.
const PICTURE: f64 = 16.0;
/// A tab that the mouse moves by less than this was only clicked.
const DRAG: f64 = 5.0;

/// What the user does in the bar. Points are those of the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// An action of the core, and whether it is on.
    Trigger(&'static str, bool),
    /// Ends the access of the AI agents.
    EndAgents,
    Raise(SessionId),
    Close(SessionId),
    Rename(SessionId),
    /// A tab goes before the one at a place, or to the end.
    Move(SessionId, Option<usize>),
    /// The wheel goes on by so many tabs, or back where that is negative.
    Turn(i32),
    TabMenu(SessionId, NSPoint),
    SessionMenu(NSPoint),
    MainMenu(NSPoint),
}

/// Where the tabs are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Row {
    width: f64,
    /// How far the first tab is moved out of the bar, so that the one in front shows.
    offset: f64,
    count: usize,
}

impl Row {
    fn new(count: usize, front: usize, room: f64) -> Self {
        let width = (room / count.max(1) as f64).clamp(NARROWEST, WIDEST);
        let out = (width * count as f64 - room).max(0.0);
        // The one in front is in the middle, unless the row ends there.
        let offset = (width * (front as f64 + 0.5) - room / 2.0).clamp(0.0, out);
        Self { width, offset, count }
    }

    fn left(&self, place: usize) -> f64 {
        self.width * place as f64 - self.offset
    }

    /// The tab at a distance from the left.
    fn at(&self, x: f64) -> Option<usize> {
        let place = ((x + self.offset) / self.width).floor();
        (place >= 0.0 && place < self.count as f64).then_some(place as usize)
    }

    /// The place of the tab that the one from the place `from` goes before if it is dropped with
    /// its middle at `x`: none for the end, and nothing at all where it stays.
    #[expect(clippy::option_option, reason = "the end is a place as well")]
    fn target(&self, from: usize, x: f64) -> Option<Option<usize>> {
        let last = self.count.checked_sub(1)?;
        let to = (((x + self.offset) / self.width).floor().max(0.0) as usize).min(last);
        // Behind its old place, the others move up by one.
        let before = if to > from { to + 1 } else { to };
        (to != from).then_some(Some(before).filter(|before| *before <= last))
    }
}

/// The tab that the mouse holds.
#[derive(Clone, Copy)]
struct Held {
    place: usize,
    from: f64,
    /// How far it moved, once that is more than a click.
    moved: Option<f64>,
}

#[derive(Default)]
pub struct Ivars {
    buttons: OnceCell<Buttons>,
    tabs: RefCell<Vec<Tab>>,
    /// The tabs as `VoiceOver` knows them.
    parts: RefCell<Vec<Retained<reader::Tab>>>,
    /// The color of the settings for output that nobody saw.
    activity: RefCell<String>,
    visible: Cell<bool>,
    /// Where the mouse is in the bar.
    mouse: Cell<Option<NSPoint>>,
    held: Cell<Option<Held>>,
    /// The cross of this tab was pressed.
    closes: Cell<Option<usize>>,
    turns: Cell<Turns>,
}

struct Buttons {
    new: Retained<NSButton>,
    sessions: Retained<NSButton>,
    /// Shows while an AI agent has access.
    agents: Retained<NSButton>,
    keep: Retained<NSButton>,
    menu: Retained<NSButton>,
    quit: Retained<NSButton>,
}

define_class!(
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Bar;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Bar {}

    impl Bar {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// The buttons, and the tabs between them.
        #[unsafe(method_id(accessibilityChildren))]
        fn children(&self) -> Option<Retained<NSArray>> {
            Some(self.accessible())
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.draw();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.point(event);
            let Some(place) = self.tab_at(point) else {
                if event.clickCount() == 2 {
                    act(Act::Trigger("new-session", false));
                }
                return;
            };
            if self.closing(point) == Some(place) {
                self.ivars().closes.set(Some(place));
                self.setNeedsDisplay(true);
                return;
            }
            if let Some(tab) = self.session(place) {
                self.ivars().held.set(Some(Held { place, from: point.x, moved: None }));
                act(Act::Raise(tab));
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let point = self.point(event);
            self.ivars().mouse.set(Some(point));
            if let Some(held) = self.ivars().held.get() {
                let by = point.x - held.from;
                if held.moved.is_some() || by.abs() >= DRAG {
                    self.ivars().held.set(Some(Held { moved: Some(by), ..held }));
                }
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let point = self.point(event);
            self.setNeedsDisplay(true);
            if let Some(place) = self.ivars().closes.take() {
                if self.closing(point) == Some(place) && let Some(tab) = self.session(place) {
                    act(Act::Close(tab));
                }
                return;
            }
            let Some(held) = self.ivars().held.take() else {
                return;
            };
            let Some(tab) = self.session(held.place) else {
                return;
            };
            if let Some(by) = held.moved {
                let row = self.row();
                let middle = row.left(held.place) + row.width / 2.0 + by;
                if let Some(target) = row.target(held.place, middle) {
                    act(Act::Move(tab, target));
                }
            } else if event.clickCount() == 2 {
                act(Act::Rename(tab));
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            if event.buttonNumber() == 2
                && let Some(tab) = self.tab_at(self.point(event)).and_then(|place| self.session(place))
            {
                act(Act::Close(tab));
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let point = self.point(event);
            let tab = self.tab_at(point).and_then(|place| self.session(place));
            act(tab.map_or(Act::SessionMenu(point), |tab| Act::TabMenu(tab, point)));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let point = self.point(event);
            let before = self.ivars().mouse.replace(Some(point)).and_then(|point| self.tab_at(point));
            let now = self.tab_at(point);
            if before != now {
                self.hint(now);
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.ivars().mouse.set(None);
            self.hint(None);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let mut turns = self.ivars().turns.get();
            // AppKit counts up, and the tabs go on for down.
            let by = if event.hasPreciseScrollingDeltas() {
                turns.pixels(-event.scrollingDeltaY())
            } else {
                turns.notches(-event.scrollingDeltaY().signum())
            };
            self.ivars().turns.set(turns);
            if by != 0 {
                act(Act::Turn(by));
            }
        }

        #[unsafe(method(pressed:))]
        fn pressed(&self, button: &NSButton) {
            let Some(buttons) = self.ivars().buttons.get() else {
                return;
            };
            let below = NSPoint::new(button.frame().origin.x, HEIGHT);
            if *button == *buttons.new {
                act(Act::Trigger("new-session", false));
            } else if *button == *buttons.sessions {
                act(Act::SessionMenu(below));
            } else if *button == *buttons.agents {
                act(Act::EndAgents);
            } else if *button == *buttons.keep {
                act(Act::Trigger("keep-open", button.state() == NSControlStateValueOn));
            } else if *button == *buttons.menu {
                act(Act::MainMenu(below));
            } else if *button == *buttons.quit {
                act(Act::Trigger("file_quit", false));
            }
        }
    }
);

fn act(act: Act) {
    post::send(Mail::Bar(act));
}

impl Bar {
    /// The bar for the lower edge of a window that is `width` wide.
    pub fn new(mtm: MainThreadMarker, width: f64) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(width, HEIGHT));
        let bar = Self::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: the initializer of `NSView`.
        let bar: Retained<Self> = unsafe { msg_send![super(bar), initWithFrame: frame] };
        bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let right = |place: f64| width - GAP - BUTTON * place;
        let buttons = Buttons {
            new: button(&bar, "plus", &tr("@action", "New Session"), GAP, false),
            sessions: button(
                &bar,
                "chevron.down",
                &tr("@title:menu", "New Session With"),
                GAP + BUTTON,
                false,
            ),
            agents: button(
                &bar,
                "eye",
                &tr(
                    "@info:tooltip",
                    "An AI agent has access to your terminals. Click to end its access.",
                ),
                right(4.0),
                true,
            ),
            keep: button(
                &bar,
                "pin",
                &tr("@info:tooltip", "Keep open when the focus moves elsewhere"),
                right(3.0),
                true,
            ),
            menu: button(
                &bar,
                "line.3.horizontal",
                &tr("@info:tooltip", "Open Menu"),
                right(2.0),
                true,
            ),
            quit: button(
                &bar,
                "xmark",
                &tr("@info:tooltip Quits the application", "Quit"),
                right(1.0),
                true,
            ),
        };
        buttons.agents.setHidden(true);
        buttons.keep.setButtonType(NSButtonType::PushOnPushOff);
        let _ = bar.ivars().buttons.set(buttons);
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
                Some(&bar),
                None,
            )
        };
        bar.addTrackingArea(&tracking);
        bar
    }

    /// Shows the tabs and the settings as the app has them now.
    pub fn update(&self, tabs: Vec<Tab>, settings: &Settings) {
        let ivars = self.ivars();
        if let Some(buttons) = ivars.buttons.get() {
            buttons.keep.setState(if settings.keep_open {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
        let session = |held: &Held, tabs: &[Tab]| tabs.get(held.place).map(|tab| tab.id);
        // One that the mouse holds may have gone or moved meanwhile.
        if let Some(held) = ivars.held.get()
            && session(&held, &ivars.tabs.borrow()) != session(&held, &tabs)
        {
            ivars.held.set(None);
        }
        ivars.visible.set(settings.show_tab_bar);
        settings.tab_activity_color.clone_into(&mut ivars.activity.borrow_mut());
        self.name_tabs(&tabs);
        ivars.tabs.replace(tabs);
        self.setNeedsDisplay(true);
    }

    /// Gives `VoiceOver` the tabs. One that stays is the same for it.
    fn name_tabs(&self, tabs: &[Tab]) {
        let mut before = self.ivars().parts.take();
        let shown = if self.ivars().visible.get() { tabs } else { &[] };
        let parts = shown.iter().map(|tab| {
            let known = before.iter().position(|part| part.session() == tab.id);
            let part = known.map_or_else(
                || reader::Tab::new(self.mtm(), self, tab.id),
                |known| before.swap_remove(known),
            );
            part.update(&tab.title, tab.selected);
            part
        });
        let parts = parts.collect();
        self.ivars().parts.replace(parts);
    }

    fn accessible(&self) -> Retained<NSArray> {
        let mut children: Vec<Retained<AnyObject>> = Vec::new();
        if let Some(buttons) = self.ivars().buttons.get() {
            let Buttons {
                new,
                sessions,
                agents,
                keep,
                menu,
                quit,
            } = buttons;
            children.extend([new, sessions].map(|button| button.clone().into()));
            children.extend(self.ivars().parts.borrow().iter().map(|tab| tab.clone().into()));
            let right = [agents, keep, menu, quit]
                .into_iter()
                .filter(|button| !button.isHidden());
            children.extend(right.map(|button| button.clone().into()));
        }
        let children = NSArray::from_retained_slice(&children);
        // For macOS, the element of a button is its cell.
        // SAFETY: they are views and elements.
        unsafe { NSAccessibilityUnignoredChildren(&children) }
    }

    /// Where a tab is, as far as it shows.
    pub fn tab_area(&self, session: SessionId) -> Option<NSRect> {
        let place = self.ivars().tabs.borrow().iter().position(|tab| tab.id == session)?;
        let (room, row) = (self.room(), self.row());
        let left = row.left(place).clamp(0.0, room.size.width);
        let right = (row.left(place) + row.width).clamp(0.0, room.size.width);
        let corner = NSPoint::new(room.origin.x + left, 0.0);
        Some(NSRect::new(corner, NSSize::new(right - left, HEIGHT)))
    }

    /// Brings a tab to the front, as a click does.
    #[expect(clippy::unused_self, reason = "said to the bar with the tab")]
    pub fn raise(&self, session: SessionId) {
        act(Act::Raise(session));
    }

    /// Opens the menu of a tab, as a click with the right button does.
    pub fn show_menu(&self, session: SessionId) {
        act(Act::TabMenu(session, self.menu_place(session)));
    }

    /// Whether an AI agent has access to the terminals.
    pub fn show_agents(&self, access: bool) {
        if let Some(buttons) = self.ivars().buttons.get() {
            buttons.agents.setHidden(!access);
        }
        self.setNeedsDisplay(true);
    }

    /// Where the menu of the window opens from the keyboard: at its button.
    pub fn main_menu_place(&self) -> NSPoint {
        let button = self.ivars().buttons.get().map(|buttons| buttons.menu.frame().origin.x);
        NSPoint::new(button.unwrap_or_default(), HEIGHT)
    }

    /// Where the menu of a tab opens from the keyboard.
    pub fn menu_place(&self, session: SessionId) -> NSPoint {
        let place = self.ivars().tabs.borrow().iter().position(|tab| tab.id == session);
        let left = place.map_or(0.0, |place| self.row().left(place).max(0.0));
        NSPoint::new(self.room().origin.x + left, HEIGHT)
    }

    fn point(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    /// What the tabs have of the bar.
    fn room(&self) -> NSRect {
        let left = GAP * 2.0 + BUTTON * 2.0;
        let agents = self
            .ivars()
            .buttons
            .get()
            .is_some_and(|buttons| !buttons.agents.isHidden());
        let right = GAP * 2.0 + BUTTON * if agents { 4.0 } else { 3.0 };
        let width = (self.bounds().size.width - left - right).max(0.0);
        NSRect::new(NSPoint::new(left, 0.0), NSSize::new(width, HEIGHT))
    }

    fn row(&self) -> Row {
        let tabs = self.ivars().tabs.borrow();
        let front = tabs.iter().position(|tab| tab.selected).unwrap_or_default();
        Row::new(tabs.len(), front, self.room().size.width)
    }

    fn session(&self, place: usize) -> Option<SessionId> {
        self.ivars().tabs.borrow().get(place).map(|tab| tab.id)
    }

    fn tab_at(&self, point: NSPoint) -> Option<usize> {
        let room = self.room();
        let x = point.x - room.origin.x;
        let inside = self.ivars().visible.get() && (0.0..room.size.width).contains(&x);
        inside.then(|| self.row().at(x)).flatten()
    }

    /// The tab whose cross is at `point`, at its left as in the tabs of macOS.
    fn closing(&self, point: NSPoint) -> Option<usize> {
        let place = self.tab_at(point)?;
        let left = self.room().origin.x + self.row().left(place);
        let closable = self.ivars().tabs.borrow().get(place)?.closable;
        (closable && point.x - left < GAP * 2.0 + PICTURE).then_some(place)
    }

    /// The whole title of the tab at the mouse, which may be too long for it.
    fn hint(&self, place: Option<usize>) {
        let tabs = self.ivars().tabs.borrow();
        let title = place
            .and_then(|place| tabs.get(place))
            .map(|tab| NSString::from_str(&tab.title));
        self.setToolTip(title.as_deref());
    }

    fn draw(&self) {
        let ivars = self.ivars();
        NSColor::windowBackgroundColor().setFill();
        NSRectFill(self.bounds());
        NSColor::separatorColor().setFill();
        NSRectFill(NSRect::new(NSPoint::ZERO, NSSize::new(self.bounds().size.width, 1.0)));
        if !ivars.visible.get() {
            return;
        }
        let (room, row) = (self.room(), self.row());
        NSBezierPath::clipRect(room);
        let over = ivars.mouse.get().and_then(|point| self.tab_at(point));
        let held = ivars.held.get().and_then(|held| Some((held.place, held.moved?)));
        let tabs = ivars.tabs.borrow();
        let area = |place: usize, by: f64| {
            NSRect::new(
                NSPoint::new(room.origin.x + row.left(place) + by + GAP / 2.0, GAP + 1.0),
                NSSize::new(row.width - GAP, HEIGHT - 2.0 * GAP - 1.0),
            )
        };
        for (place, tab) in tabs.iter().enumerate() {
            if held.is_none_or(|(held, _)| held != place) {
                self.draw_tab(tab, area(place, 0.0), over == Some(place) && held.is_none());
            }
        }
        // The one that the mouse moves is above the others.
        if let Some((place, by)) = held
            && let Some(tab) = tabs.get(place)
        {
            NSColor::windowBackgroundColor().setFill();
            rounded(area(place, by));
            self.draw_tab(tab, area(place, by), false);
        }
    }

    fn draw_tab(&self, tab: &Tab, area: NSRect, over: bool) {
        let ground = match (tab.selected, over) {
            (true, _) => Some(NSColor::secondarySystemFillColor()),
            (false, true) => Some(NSColor::quaternarySystemFillColor()),
            (false, false) => None,
        };
        if let Some(ground) = ground {
            ground.setFill();
            rounded(area);
        }
        let ink = if tab.selected {
            NSColor::labelColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        let middle = area.origin.y + (area.size.height - PICTURE) / 2.0;
        let place = NSRect::new(NSPoint::new(area.origin.x + GAP, middle), NSSize::new(PICTURE, PICTURE));
        // The cross takes the place of the picture while the mouse is over the tab.
        let image = if over && tab.closable {
            cross(&ink)
        } else {
            let inks = Inks {
                text: &hex(&ink),
                accent: &hex(&NSColor::controlAccentColor()),
            };
            tabs::picture(tab, &self.ivars().activity.borrow(), inks).and_then(|picture| image(&picture))
        };
        if let Some(image) = image {
            // SAFETY: there are no hints of a wrong type.
            unsafe {
                image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                    place,
                    NSRect::ZERO,
                    NSCompositingOperation::SourceOver,
                    1.0,
                    true,
                    None,
                );
            }
        }
        // As much space at the right as the picture has, so that the title is in the middle.
        let side = GAP * 2.0 + PICTURE;
        let width = (area.size.width - 2.0 * side).max(0.0);
        draw_title(&tab.title, &ink, area, side, width);
    }
}

/// A button with a symbol of macOS. At the right, it stays with that end of the bar
/// `view`, whose method `pressed:` it calls.
pub fn button(view: &NSView, symbol: &str, hint: &str, x: f64, right: bool) -> Retained<NSButton> {
    let hint = NSString::from_str(hint);
    let name = NSString::from_str(symbol);
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, Some(&hint)).unwrap_or_default();
    // SAFETY: `view` has its buttons and the method, and the method takes the button.
    let button =
        unsafe { NSButton::buttonWithImage_target_action(&image, Some(view), Some(sel!(pressed:)), view.mtm()) };
    button.setBezelStyle(NSBezelStyle::AccessoryBar);
    button.setShowsBorderOnlyWhileMouseInside(true);
    // The keyboard stays with the terminals.
    button.setRefusesFirstResponder(true);
    button.setToolTip(Some(&hint));
    button.setAccessibilityLabel(Some(&hint));
    button.setFrame(NSRect::new(
        NSPoint::new(x, (HEIGHT - BUTTON) / 2.0),
        NSSize::new(BUTTON, BUTTON),
    ));
    if right {
        button.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
    }
    view.addSubview(&button);
    button
}

fn rounded(area: NSRect) {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, 6.0, 6.0).fill();
}

fn draw_title(title: &str, ink: &NSColor, area: NSRect, side: f64, width: f64) {
    let style = NSMutableParagraphStyle::new();
    style.setAlignment(NSTextAlignment::Center);
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let font = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
    // SAFETY: names that AppKit gives.
    let names = unsafe {
        [
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSParagraphStyleAttributeName,
        ]
    };
    let values: [&AnyObject; 3] = [&font, ink, &style];
    let looks = NSDictionary::from_slices(&names, &values);
    let title = NSString::from_str(title);
    // SAFETY: each attribute has a value of its type.
    unsafe {
        let height = title.sizeWithAttributes(Some(&looks)).height;
        let top = area.origin.y + (area.size.height - height) / 2.0;
        let place = NSRect::new(NSPoint::new(area.origin.x + side, top), NSSize::new(width, height));
        title.drawInRect_withAttributes(place, Some(&looks));
    }
}

/// The picture that the core gives for a tab.
fn image(picture: &str) -> Option<Retained<NSImage>> {
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(picture.as_bytes()))
}

/// The cross that closes a tab.
fn cross(ink: &NSColor) -> Option<Retained<NSImage>> {
    let ink = hex(ink);
    image(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M4.5 4.5l7 7m0-7l-7 7" fill="none" stroke="{ink}" stroke-width="1.5"/></svg>"#
    ))
}

/// A color for the pictures.
fn hex(color: &NSColor) -> String {
    look::hex(color).unwrap_or_else(|| "#808080".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_share_the_bar_and_the_one_in_front_shows() {
        // Few are as wide as they may be, more of them share the bar.
        assert!((Row::new(2, 0, 1000.0).width - WIDEST).abs() < f64::EPSILON);
        assert!((Row::new(10, 0, 1000.0).width - 100.0).abs() < f64::EPSILON);
        for front in 0..50 {
            let row = Row::new(50, front, 1000.0);
            let left = row.left(front);
            assert!(left >= 0.0 && left + row.width <= 1000.0, "tab {front}");
            assert_eq!(row.at(left + 1.0), Some(front));
        }
        assert_eq!(Row::new(2, 0, 1000.0).at(500.0), None);
        assert_eq!(Row::new(0, 0, 1000.0).at(5.0), None);
    }

    #[test]
    fn a_tab_goes_where_it_is_dropped() {
        let row = Row::new(3, 0, 300.0);
        assert_eq!(row.target(0, 60.0), None);
        assert_eq!(row.target(0, 150.0), Some(Some(2)));
        assert_eq!(row.target(0, 900.0), Some(None));
        assert_eq!(row.target(2, 150.0), Some(Some(1)));
        assert_eq!(row.target(2, -50.0), Some(Some(0)));
    }

    #[test]
    fn macos_reads_the_pictures_of_the_tabs() {
        let tab = Tab {
            id: 1,
            title: String::new(),
            selected: false,
            closable: false,
            color: "#102030".into(),
            activity: true,
        };
        let inks = Inks {
            text: "#000000",
            accent: "#0000ff",
        };
        let picture = image(&tabs::picture(&tab, "", inks).unwrap()).unwrap();
        assert_eq!(picture.size(), NSSize::new(PICTURE, PICTURE));
        assert!(cross(&NSColor::blackColor()).is_some());
    }
}
