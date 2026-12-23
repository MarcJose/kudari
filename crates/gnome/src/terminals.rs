// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The widget with the terminals of the tab in front: what GTK reports goes to the surface of the
//! core, and what that gives back is drawn here.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::ObjectSubclassIsExt;
use gtk::{gdk, glib, graphene};
use kudari_core::i18n::tr;
use kudari_core::reader::Reading;
use kudari_core::sessions::TerminalId;
use kudari_core::surface::Surface;
use serde_json::Value;

use crate::reader;
use crate::services::Gnome;

/// The terminals. All of them live on the thread of the window.
pub type Terminals = Rc<RefCell<Surface<Gnome>>>;

glib::wrapper! {
    pub struct View(ObjectSubclass<imp::View>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl View {
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Shows `terminals` from now on. `then` runs after each event that they got, when nothing
    /// borrows them, and `menu` with a menu that has to open at a place, and whether that follows a
    /// click.
    pub fn connect(
        &self,
        terminals: Terminals,
        then: impl Fn() + 'static,
        menu: impl Fn(&Value, (f64, f64), bool) + 'static,
    ) {
        let _ = self.imp().terminals.set(terminals);
        let _ = self.imp().then.set(Box::new(then));
        let _ = self.imp().menu.set(Box::new(menu));
        let view = self.downgrade();
        reader::watch(move |listens| {
            if let Some(view) = view.upgrade() {
                view.imp().listen(listens);
            }
        });
    }

    /// Runs `then` when GNOME shows texts in another size or with another smoothing.
    pub fn connect_texts(&self, then: impl Fn() + 'static) {
        let _ = self.imp().texts.set(Box::new(then));
    }

    /// Shows what an event changed: the pointer, where an input method composes, and a frame.
    pub fn refresh(&self) {
        self.imp().refresh();
    }

    /// Runs the shortcut of a key that something else of the window gets, as the field of the search.
    pub fn shortcut(&self, key: gdk::Key, code: u32, state: gdk::ModifierType) -> bool {
        self.imp().shortcut(key, code, state)
    }

    /// Frees the frames, once nobody has seen them for long.
    pub fn release(&self) {
        self.imp().panes.take();
    }
}

/// The text of a terminal for screen readers, which is the reason if its program did not start.
fn read(surface: &Surface<Gnome>, id: TerminalId) -> Option<Reading> {
    let failed = surface.failed().filter(|_| surface.active() == Some(id));
    let Some(reason) = failed else {
        return surface.reading(id);
    };
    let text = format!("{} {reason}", tr("@info", "The shell could not start."));
    Some(Reading {
        columns: vec![(0..=text.chars().count()).collect()],
        lines: vec![text],
        cursor: Some((0, 0)),
        ..Reading::default()
    })
}

/// Where a point of the window lies in `widget`.
fn within(widget: &View, (x, y): (f64, f64)) -> Option<(f64, f64)> {
    let native = widget.native()?;
    let (left, top) = native.surface_transform();
    let place = graphene::Point::new((x - left) as f32, (y - top) as f32);
    let place = native.compute_point(widget, &place)?;
    Some((place.x().into(), place.y().into()))
}

mod imp {
    use std::cell::{Cell, OnceCell, RefCell};
    use std::time::Instant;

    use gtk::subclass::prelude::*;
    use gtk::{gio, gsk, pango};
    use kudari_core::colors;
    use kudari_core::input::{Key, Modifiers, MouseButton};
    use kudari_core::menus;
    use kudari_core::render::Rect;
    use kudari_core::surface::{Drawn, Motion, Pointer, Shape, Wheel};
    use kudari_core::view::{Physical, WHEEL_NOTCH};

    use super::{TerminalId, Terminals, Value, gdk, glib, graphene, read, within};
    use crate::fonts::Choice;
    use crate::keys;
    use crate::picture::{area, color};
    use crate::reader::Part;
    use gtk::prelude::*;

    /// A terminal as the last frame has it.
    pub struct Pane {
        place: Rect,
        node: gsk::RenderNode,
    }

    /// Opens a menu at a place.
    type Opens = Box<dyn Fn(&Value, (f64, f64), bool)>;

    #[derive(Default)]
    pub struct View {
        pub terminals: OnceCell<Terminals>,
        pub then: OnceCell<Box<dyn Fn()>>,
        pub menu: OnceCell<Opens>,
        pub texts: OnceCell<Box<dyn Fn()>>,
        pub panes: RefCell<Vec<Pane>>,
        /// What screen readers know of the terminals in front.
        parts: RefCell<Vec<(TerminalId, Part)>>,
        /// What composes texts, as with a dead key or for Chinese.
        method: gtk::IMMulticontext,
        /// The text that it gave for the key that it got, while it has one.
        typed: RefCell<Option<String>>,
        /// It composes a text that shows already.
        composes: Cell<bool>,
        /// The last place of the pointer, as a wheel does not tell it.
        pointer: Cell<Option<(f64, f64)>>,
        /// What the touchpad moved and no whole pixel yet.
        rest: Cell<f64>,
        /// The selected text on its way to another place.
        carried: RefCell<Option<gdk::Drag>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for View {
        const NAME: &'static str = "KudariTerminals";
        type Type = super::View;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for View {
        fn constructed(&self) {
            self.parent_constructed();
            let widget = self.obj();
            widget.set_hexpand(true);
            widget.set_vexpand(true);
            widget.set_overflow(gtk::Overflow::Hidden);
            self.listen_to_the_keyboard();
            self.listen_to_the_mouse();
            self.listen_to_the_method();
            self.take_drops();
        }

        fn dispose(&self) {
            for (_, part) in self.parts.take() {
                part.unparent();
            }
        }
    }

    impl WidgetImpl for View {
        fn realize(&self) {
            self.parent_realize();
            self.method.set_client_widget(Some(&*self.obj()));
        }

        fn unrealize(&self) {
            self.method.set_client_widget(None::<&gtk::Widget>);
            self.parent_unrealize();
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            for (_, part) in &*self.parts.borrow() {
                part.allocate();
            }
        }

        /// The part of the active terminal has the keyboard. Its keys come here as well.
        fn grab_focus(&self) -> bool {
            self.divide();
            self.active_part().is_some_and(|part| part.grab_focus())
        }

        fn system_setting_changed(&self, setting: &gtk::SystemSetting) {
            self.parent_system_setting_changed(setting);
            if matches!(setting, gtk::SystemSetting::Dpi | gtk::SystemSetting::FontConfig)
                && let Some(texts) = self.texts.get()
            {
                texts();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.paint();
            self.draw(snapshot);
            // The app may have something to do after a frame, and another one may be due.
            let widget = self.obj().downgrade();
            glib::idle_add_local_once(move || {
                if let Some(widget) = widget.upgrade() {
                    widget.imp().after();
                }
            });
        }
    }

    impl View {
        /// Draws the frames that are due.
        fn paint(&self) {
            let widget = self.obj();
            let Some(mut surface) = self.terminals.get().map(|terminals| terminals.borrow_mut()) else {
                return;
            };
            let window = widget.native().and_then(|native| native.surface());
            let ratio = window.map_or(1.0, |window| window.scale());
            surface.set_sides(widget.width().into(), widget.height().into(), ratio);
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
                        node: sheet.node(),
                    });
                },
            );
            self.panes.replace(panes);
        }

        fn draw(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let Some(surface) = self.terminals.get().map(|terminals| terminals.borrow()) else {
                return;
            };
            let opacity = surface.runner.settings().opacity.clamp(0, 100) as f32 / 100.0;
            let all = graphene::Rect::new(0.0, 0.0, widget.width() as f32, widget.height() as f32);
            snapshot.append_color(&color(colors::active().background, opacity), &all);
            for Pane { place, node } in &*self.panes.borrow() {
                snapshot.save();
                snapshot.push_clip(&area(place));
                snapshot.translate(&graphene::Point::new(place.x as f32, place.y as f32));
                snapshot.append_node(node);
                snapshot.pop();
                snapshot.restore();
            }
            for shape in surface.shapes() {
                draw_shape(snapshot, &shape);
            }
        }

        /// Runs what follows an event.
        fn after(&self) {
            if let Some(then) = self.then.get() {
                then();
            }
        }

        fn active_part(&self) -> Option<Part> {
            let active = self.terminals.get()?.try_borrow().ok()?.active()?;
            let parts = self.parts.borrow();
            let (_, part) = parts.iter().find(|(id, _)| *id == active)?;
            Some(part.clone())
        }

        /// Gives each terminal in front its part, and the keyboard to the one of the active terminal
        /// if another one has it, or nothing.
        fn divide(&self) {
            let Some(terminals) = self.terminals.get() else {
                return;
            };
            // It comes again after what happens now.
            let Ok(surface) = terminals.try_borrow() else {
                return;
            };
            let tabs = surface.model().map_or_default(|model| model.tabs.as_slice());
            let title = tabs.iter().find(|tab| tab.selected).map(|tab| tab.title.clone());
            let shown = surface.shown().filter_map(|id| Some((id, surface.area(id)?)));
            let (shown, listens): (Vec<_>, _) = (shown.collect(), surface.listens());
            drop(surface);
            let widget = self.obj();
            let mut before = self.parts.take();
            let mut moved = false;
            let mut parts = Vec::new();
            for (id, place) in shown {
                let known = before.iter().position(|(known, _)| *known == id);
                let part = known.map_or_else(
                    || {
                        let terminals = terminals.clone();
                        let part =
                            Part::new(move || terminals.try_borrow().ok().and_then(|surface| read(&surface, id)));
                        part.set_parent(&*widget);
                        part.listen(listens);
                        part
                    },
                    |known| before.swap_remove(known).1,
                );
                part.name(title.as_deref().unwrap_or_default());
                moved |= part.place(place);
                parts.push((id, part));
            }
            self.parts.replace(parts);
            if moved {
                widget.queue_allocate();
            }
            let holder = widget.root().and_then(|root| root.focus());
            // A menu of the terminals is in the widget as well, and keeps it.
            let ours = holder.as_ref().is_none_or(glib::object::ObjectExt::is::<Part>);
            if let Some(part) = self
                .active_part()
                .filter(|part| ours && holder.as_ref() != Some(part.upcast_ref()))
            {
                part.grab_focus();
                // A screen reader says the line of the cursor, but not which terminal it is in.
                if let Some(title) = title.filter(|_| listens && holder.is_some()) {
                    part.announce(&title, gtk::AccessibleAnnouncementPriority::Medium);
                }
            }
            // Only now, as the window would lose the keyboard for a moment.
            for (_, part) in before {
                part.unparent();
            }
        }

        /// A screen reader came or went.
        pub fn listen(&self, listens: bool) {
            let Some(terminals) = self.terminals.get() else {
                return;
            };
            if terminals.borrow().listens() == listens {
                return;
            }
            terminals.borrow_mut().listen(listens);
            for (_, part) in &*self.parts.borrow() {
                part.listen(listens);
            }
            self.after();
        }

        /// Tells a screen reader what changed, and has it say new output.
        fn tell(&self) {
            let Some(terminals) = self.terminals.get().filter(|terminals| terminals.borrow().listens()) else {
                return;
            };
            let said = terminals.borrow_mut().heard(Instant::now());
            let parts = self.parts.borrow().clone();
            for (id, part) in parts {
                let reading = read(&terminals.borrow(), id);
                if let Some(reading) = reading {
                    part.show(reading);
                }
            }
            if let Some((part, said)) = self.active_part().zip(said) {
                part.announce(&said, gtk::AccessibleAnnouncementPriority::Medium);
            }
        }

        pub fn refresh(&self) {
            self.divide();
            self.tell();
            let Some(surface) = self.terminals.get().map(|terminals| terminals.borrow()) else {
                return;
            };
            let widget = self.obj();
            widget.set_cursor_from_name(Some(match surface.pointer() {
                Pointer::Arrow => "default",
                Pointer::Text => "text",
                Pointer::Hand => "pointer",
                Pointer::LeftRight => "col-resize",
                Pointer::UpDown => "row-resize",
            }));
            if let Some(cursor) = surface.cursor() {
                let place = [cursor.x, cursor.y, cursor.width, cursor.height].map(|side| side.round() as i32);
                let [x, y, width, height] = place;
                self.method
                    .set_cursor_location(&gdk::Rectangle::new(x, y, width, height));
            }
            if surface.redraw() {
                widget.queue_draw();
            }
        }

        fn listen_to_the_keyboard(&self) {
            let widget = self.obj();
            let keyboard = gtk::EventControllerKey::new();
            keyboard.connect_key_pressed(glib::clone!(
                #[weak(rename_to = view)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |keyboard, key, code, held| {
                    view.key_down(keyboard, key, code, held);
                    glib::Propagation::Stop
                }
            ));
            keyboard.connect_key_released(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_, key, _, held| {
                    let held = held - keys::modifier(key).unwrap_or(gdk::ModifierType::empty());
                    if let Some(terminals) = view.terminals.get() {
                        terminals.borrow_mut().key_up(keys::modifiers(held));
                    }
                    view.after();
                }
            ));
            widget.add_controller(keyboard);

            let focus = gtk::EventControllerFocus::new();
            focus.connect_enter(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_| view.focus(true)
            ));
            focus.connect_leave(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_| view.focus(false)
            ));
            widget.add_controller(focus);
        }

        /// The terminals got the keyboard, or something else of Kudari has it now.
        fn focus(&self, focused: bool) {
            if focused {
                self.method.focus_in();
            } else {
                self.method.focus_out();
            }
            if let Some(terminals) = self.terminals.get() {
                terminals.borrow_mut().focus(focused);
            }
            self.after();
        }

        fn key_down(&self, keyboard: &gtk::EventControllerKey, key: gdk::Key, code: u32, state: gdk::ModifierType) {
            let Some(terminals) = self.terminals.get() else {
                return;
            };
            if let Some(modifier) = keys::modifier(key) {
                let held = keys::modifiers(state | modifier);
                if held != keys::modifiers(state) {
                    let nothing = Physical::default();
                    terminals.borrow_mut().key(Key::Other, nothing, held, "");
                }
                self.after();
                return;
            }
            let held = keys::modifiers(state);
            let event = keyboard.current_event();
            let event = event.and_then(|event| event.downcast::<gdk::KeyEvent>().ok());
            // An input method gets no shortcut, but every key while it composes.
            let types = !held.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
            let key = if types { key } else { self.latin(key, code, state) };
            let own = keys::text(key, held);
            let mut text = own.clone();
            if let Some(event) = &event
                && (types || self.composes.get())
            {
                self.typed.replace(Some(String::new()));
                let taken = self.method.filter_keypress(event);
                let typed = self.typed.take().unwrap_or_default();
                if taken && (typed.is_empty() || typed != own) {
                    let mut surface = terminals.borrow_mut();
                    // A text of its own, or nothing, as for a dead key or one that moves in a list.
                    if typed.is_empty() {
                        surface.touched(held);
                    } else {
                        surface.commit(&typed);
                    }
                    drop(surface);
                    self.after();
                    return;
                }
                if taken {
                    text = typed;
                }
            }
            let plain = event.and_then(|event| {
                let layout = i32::try_from(event.layout()).ok()?;
                let nothing = gdk::ModifierType::empty();
                Some(self.obj().display().translate_key(code, nothing, layout)?.0)
            });
            let (name, keypad) = keys::key(key);
            let with = if keypad { held | Modifiers::KEYPAD } else { held };
            terminals
                .borrow_mut()
                .key(name, keys::physical(code, plain), with, &text);
            self.after();
        }

        pub fn shortcut(&self, key: gdk::Key, code: u32, state: gdk::ModifierType) -> bool {
            let held = keys::modifiers(state);
            let (name, _) = keys::key(self.latin(key, code, state));
            let runs = self
                .terminals
                .get()
                .is_some_and(|terminals| terminals.borrow_mut().shortcut_beside(name, held, keys::character(key)));
            if runs {
                self.after();
            }
            runs
        }

        /// The key as a keyboard with Latin letters has it, where this one has others: Ctrl+C is on
        /// the same key in Greek as well, if the user has such a keyboard besides.
        fn latin(&self, key: gdk::Key, code: u32, state: gdk::ModifierType) -> gdk::Key {
            let is_latin = |key: &gdk::Key| keys::character(*key).is_some_and(|character| character.is_ascii());
            if keys::character(key).is_none() || is_latin(&key) {
                return key;
            }
            let level = i32::from(state.contains(gdk::ModifierType::SHIFT_MASK));
            let all = self.obj().display().map_keycode(code).unwrap_or_default();
            let found = all
                .into_iter()
                .find(|(place, other)| place.level() == level && is_latin(other));
            found.map_or(key, |(_, other)| other)
        }

        fn listen_to_the_method(&self) {
            self.method.connect_commit(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_, text| {
                    if let Some(typed) = &mut *view.typed.borrow_mut() {
                        typed.push_str(text);
                        return;
                    }
                    // Not for a key, as from a panel with emoji.
                    if let Some(terminals) = view.terminals.get() {
                        terminals.borrow_mut().commit(text);
                    }
                    view.after();
                }
            ));
            self.method.connect_preedit_changed(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |method| {
                    let (text, ..) = method.preedit_string();
                    view.composes.set(!text.is_empty());
                    if let Some(terminals) = view.terminals.get() {
                        terminals.borrow_mut().compose(&text);
                    }
                    // After the key that it comes with.
                    if view.typed.borrow().is_none() {
                        view.after();
                    }
                }
            ));
        }

        fn listen_to_the_mouse(&self) {
            let mouse = gtk::EventControllerLegacy::new();
            mouse.connect_event(glib::clone!(
                #[weak(rename_to = view)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, event| view.mouse(event)
            ));
            // GTK asks the last one first: the end of a swipe comes with the last bit of its way, which
            // would hold the history afterwards.
            self.listen_to_the_touchpad();
            self.obj().add_controller(mouse);
        }

        fn mouse(&self, event: &gdk::Event) -> glib::Propagation {
            let Some(terminals) = self.terminals.get() else {
                return glib::Propagation::Proceed;
            };
            let widget = self.obj();
            if event.event_type() == gdk::EventType::LeaveNotify {
                self.pointer.set(None);
                terminals.borrow_mut().left();
                self.after();
                return glib::Propagation::Proceed;
            }
            let place = event.position().and_then(|place| within(&widget, place));
            if place.is_some() {
                self.pointer.set(place);
            }
            let Some((x, y)) = self.pointer.get() else {
                return glib::Propagation::Proceed;
            };
            let held = keys::modifiers(event.modifier_state());
            let motion = Motion { x, y, held };
            let button = event.downcast_ref::<gdk::ButtonEvent>().map(gdk::ButtonEvent::button);
            let button = match button {
                Some(gdk::BUTTON_PRIMARY) => Some(MouseButton::Left),
                Some(gdk::BUTTON_MIDDLE) => Some(MouseButton::Middle),
                Some(gdk::BUTTON_SECONDARY) => Some(MouseButton::Right),
                _ => None,
            };
            match (event.event_type(), button) {
                (gdk::EventType::MotionNotify, _) => {
                    terminals.borrow_mut().moved(motion);
                    let carried = terminals.borrow_mut().take_carried();
                    if let Some(text) = carried {
                        self.carry(event, &text);
                    }
                }
                (gdk::EventType::ButtonPress, Some(button)) => {
                    widget.grab_focus();
                    terminals.borrow_mut().pressed(motion, button);
                }
                (gdk::EventType::ButtonRelease, Some(_)) => {
                    let opens = terminals.borrow_mut().released(motion);
                    self.after();
                    if opens {
                        let menu = terminals.borrow_mut().menu((x, y), &menus::SIGNALS);
                        self.open(&menu, (x, y), true);
                    }
                    return glib::Propagation::Stop;
                }
                (gdk::EventType::Scroll, _) => {
                    let wheel = event
                        .downcast_ref::<gdk::ScrollEvent>()
                        .and_then(|event| self.wheel(event));
                    if let Some(wheel) = wheel {
                        terminals.borrow_mut().turned(motion, wheel);
                    }
                    self.after();
                    // What waits for the end of a swipe hears it next.
                    return glib::Propagation::Proceed;
                }
                _ => return glib::Propagation::Proceed,
            }
            self.after();
            glib::Propagation::Stop
        }

        /// After the fingers left it, the history scrolls on, as everything does in GNOME.
        fn listen_to_the_touchpad(&self) {
            let flags = gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::KINETIC;
            let scrolls = gtk::EventControllerScroll::new(flags);
            scrolls.connect_scroll_begin(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_| {
                    if let Some(terminals) = view.terminals.get() {
                        terminals.borrow_mut().touched_pad();
                    }
                }
            ));
            scrolls.connect_decelerate(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |scrolls, _, down| {
                    let touchpad = scrolls.unit() == gdk::ScrollUnit::Surface;
                    if let Some(((x, y), terminals)) = view.pointer.get().zip(view.terminals.get()).filter(|_| touchpad)
                    {
                        let held = keys::modifiers(scrolls.current_event_state());
                        terminals.borrow_mut().flung(Motion { x, y, held }, -down * TOUCHPAD);
                    }
                    view.after();
                }
            ));
            self.obj().add_controller(scrolls);
        }

        fn open(&self, menu: &Value, place: (f64, f64), clicked: bool) {
            if let Some(open) = self.menu.get() {
                open(menu, place, clicked);
            }
        }

        /// Lets the user drag selected text away. GNOME has the mouse from here on.
        fn carry(&self, event: &gdk::Event, text: &str) {
            let Some((window, device)) = event.surface().zip(event.device()) else {
                return;
            };
            let content = gdk::ContentProvider::for_value(&text.to_value());
            let Some(drag) = gdk::Drag::begin(&window, &device, &content, gdk::DragAction::COPY, 0.0, 0.0) else {
                return;
            };
            let icon = gtk::DragIcon::for_drag(&drag);
            if let Ok(icon) = icon.downcast::<gtk::DragIcon>() {
                // Enough to know it by.
                let start: String = text.chars().take(200).collect();
                let label = gtk::Label::builder()
                    .label(start)
                    .lines(3)
                    .wrap(true)
                    .max_width_chars(40);
                icon.set_child(Some(&label.ellipsize(pango::EllipsizeMode::End).build()));
            }
            let ends = |view: &Self| {
                view.carried.take();
            };
            drag.connect_dnd_finished(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_| ends(&view)
            ));
            drag.connect_cancel(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_, _| ends(&view)
            ));
            self.carried.replace(Some(drag));
        }

        /// Files and text from other programs, or from a terminal here.
        fn take_drops(&self) {
            let drops = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
            drops.set_types(&[gdk::FileList::static_type(), String::static_type()]);
            drops.connect_drop(glib::clone!(
                #[weak(rename_to = view)]
                self,
                #[upgrade_or]
                false,
                move |_, dropped, x, y| view.dropped(dropped, (x, y))
            ));
            self.obj().add_controller(drops);
        }

        fn dropped(&self, dropped: &glib::Value, place: (f64, f64)) -> bool {
            let Some(terminals) = self.terminals.get() else {
                return false;
            };
            if let Ok(files) = dropped.get::<gdk::FileList>() {
                // One without a path is an address, as of a page from a browser.
                let path = |file: gio::File| {
                    let path = file.path().map(|path| path.to_string_lossy().into_owned());
                    path.unwrap_or_else(|| file.uri().into())
                };
                let paths = files.files().into_iter().map(path).collect();
                let menu = terminals.borrow_mut().drop_files(place, paths);
                self.after();
                if let Some(menu) = menu {
                    self.open(&menu, place, false);
                }
                return true;
            }
            let Ok(text) = dropped.get::<String>() else {
                return false;
            };
            terminals.borrow_mut().drop_text(place, text);
            self.after();
            true
        }

        /// How far a wheel or a touchpad moved. GTK counts down, the core up.
        fn wheel(&self, event: &gdk::ScrollEvent) -> Option<Wheel> {
            let notch = WHEEL_NOTCH;
            let (by, pixels) = match event.direction() {
                gdk::ScrollDirection::Up => (notch, false),
                gdk::ScrollDirection::Down => (-notch, false),
                gdk::ScrollDirection::Smooth => {
                    let (_, down) = event.deltas();
                    match event.unit() {
                        gdk::ScrollUnit::Surface => (-down * TOUCHPAD, true),
                        _ => (-down * notch, false),
                    }
                }
                _ => return None,
            };
            let all = self.rest.get() + by;
            self.rest.set(all.fract());
            let whole = all.trunc() as i32;
            (whole != 0).then_some(if pixels {
                Wheel::Pixels(whole)
            } else {
                Wheel::Angle(whole)
            })
        }
    }

    /// How far GTK scrolls for each pixel of a touchpad.
    const TOUCHPAD: f64 = 2.5;

    fn draw_shape(snapshot: &gtk::Snapshot, shape: &Shape<Choice>) {
        match shape {
            Shape::Fill {
                rect,
                radius,
                color: ink,
                alpha,
            } => {
                let place = area(rect);
                let rounded = gsk::RoundedRect::from_rect(place, *radius as f32);
                snapshot.push_rounded_clip(&rounded);
                snapshot.append_color(&color(*ink, *alpha as f32), &place);
                snapshot.pop();
            }
            Shape::Frame { rect, color: ink } => {
                let ink = color(*ink, 1.0);
                let sides = gsk::RoundedRect::from_rect(area(rect), 0.0);
                snapshot.append_border(&sides, &[1.0; 4], &[ink; 4]);
            }
            Shape::Text {
                text,
                place,
                color: ink,
                choice,
            } => {
                let layout: pango::Layout = choice.layout(text);
                snapshot.save();
                snapshot.translate(&graphene::Point::new(place.0 as f32, place.1 as f32));
                snapshot.append_layout(&layout, &color(*ink, 1.0));
                snapshot.restore();
            }
        }
    }
}
