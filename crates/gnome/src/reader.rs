// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What screen readers know of the terminals. Each terminal in front has a part of the widget with
//! its text, and the one that takes the keys has the keyboard. The parts show nothing.

use gtk::prelude::*;
use gtk::subclass::prelude::ObjectSubclassIsExt;
use gtk::{gio, glib};
use kudari_core::reader::{Change, Reading};
use kudari_core::render::Rect;

/// Who knows whether a screen reader runs.
const BUS: &str = "org.a11y.Bus";
const STATUS: &str = "org.a11y.Status";

glib::wrapper! {
    pub struct Part(ObjectSubclass<imp::Part>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleText, gtk::Buildable, gtk::ConstraintTarget;
}

impl Part {
    /// A part whose text comes from `read` as long as nobody listens.
    pub fn new(read: impl Fn() -> Option<Reading> + 'static) -> Self {
        let part: Self = glib::Object::new();
        let _ = part.imp().read.set(Box::new(read));
        part
    }

    pub fn name(&self, title: &str) {
        if *self.imp().title.borrow() != title {
            self.imp().title.replace(title.to_owned());
            self.update_property(&[gtk::accessible::Property::Label(title)]);
        }
    }

    /// Where it lies in the widget. Gives whether that is another place than before.
    pub fn place(&self, place: Rect) -> bool {
        self.imp().place.replace(place) != place
    }

    pub fn allocate(&self) {
        let Rect { x, y, width, height } = self.imp().place.get();
        let [x, y, width, height] = [x, y, width, height].map(|side| side.round() as i32);
        // The toolkit wants to be asked before.
        let _ = self.measure(gtk::Orientation::Horizontal, -1);
        self.size_allocate(&gtk::Allocation::new(x, y, width.max(0), height.max(0)), -1);
    }

    /// From now on, the text is the one that [`Self::show`] got last.
    pub fn listen(&self, listens: bool) {
        if listens {
            self.imp().renew();
        }
        self.imp().listens.set(listens);
    }

    /// Tells a screen reader what is another text than before.
    pub fn show(&self, reading: Reading) {
        let before = self.imp().reading.borrow().clone();
        if before == reading {
            return;
        }
        let echo = reading.echo(&before);
        let tell = |change, start: usize, count: usize| {
            if count > 0 {
                self.update_contents(change, start as u32, (start + count) as u32);
            }
        };
        let caret = |reading: &Reading| reading.cursor.map(|place| reading.offset(place));
        let (moved, selects) = (caret(&before) != caret(&reading), before.selection != reading.selection);
        // The toolkit reads what goes before it is gone, and what comes once it is there.
        if let Some(Change { start, removed, .. }) = echo {
            tell(gtk::AccessibleTextContentChange::Remove, start, removed);
        }
        self.imp().reading.replace(reading);
        if let Some(Change { start, inserted, .. }) = echo {
            tell(gtk::AccessibleTextContentChange::Insert, start, inserted);
        }
        if moved {
            self.update_caret_position();
        }
        if selects {
            self.update_selection_bound();
        }
    }
}

/// Tells `then` whether a screen reader listens, now and each time that it changes.
pub fn watch(then: impl Fn(bool) + 'static) {
    glib::spawn_future_local(async move {
        let flags = gio::DBusProxyFlags::NONE;
        let path = "/org/a11y/bus";
        let status = gio::DBusProxy::for_bus_future(gio::BusType::Session, flags, None, BUS, path, STATUS).await;
        // Without a bus for them, there are none.
        let Ok(status) = status else { return };
        let (changes, mut changed) = futures_channel::mpsc::unbounded();
        status.connect_g_properties_changed(move |_, _, _| {
            let _ = changes.unbounded_send(());
        });
        loop {
            let is_on = |name| {
                let value = status.cached_property(name);
                value.and_then(|value| value.get::<bool>()).unwrap_or(false)
            };
            then(is_on("IsEnabled") || is_on("ScreenReaderEnabled"));
            if changed.recv().await.is_err() {
                return;
            }
        }
    });
}

mod imp {
    use std::cell::{Cell, OnceCell, RefCell};

    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk::{AccessibleTextGranularity as Granularity, AccessibleTextRange as Range};
    use gtk::{glib, graphene};
    use kudari_core::reader::{Reading, Unit};
    use kudari_core::render::Rect;

    #[derive(Default)]
    pub struct Part {
        pub read: OnceCell<Box<dyn Fn() -> Option<Reading>>>,
        pub listens: Cell<bool>,
        pub reading: RefCell<Reading>,
        pub title: RefCell<String>,
        pub place: Cell<Rect>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Part {
        const NAME: &'static str = "KudariTerminal";
        type Type = super::Part;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::AccessibleText,);

        fn class_init(class: &mut Self::Class) {
            class.set_accessible_role(gtk::AccessibleRole::Terminal);
        }
    }

    impl ObjectImpl for Part {
        fn constructed(&self) {
            self.parent_constructed();
            let widget = self.obj();
            widget.set_focusable(true);
            // The mouse is for the widget with all of them.
            widget.set_can_target(false);
        }
    }

    impl WidgetImpl for Part {}

    impl Part {
        /// Takes the text as it is now.
        pub fn renew(&self) {
            if let Some(reading) = self.read.get().and_then(|read| read()) {
                self.reading.replace(reading);
            }
        }

        /// Does something with the text, as somebody asks for it.
        fn with<R>(&self, action: impl FnOnce(&Reading) -> R) -> R {
            if !self.listens.get() {
                self.renew();
            }
            action(&self.reading.borrow())
        }
    }

    impl AccessibleTextImpl for Part {
        fn attributes(&self, _: u32) -> Vec<(Range, glib::GString, glib::GString)> {
            Vec::new()
        }

        /// Never without any: the toolkit reads the list even if there is none, and crashes.
        fn default_attributes(&self) -> Vec<(glib::GString, glib::GString)> {
            let (style, normal) = (gtk::ACCESSIBLE_ATTRIBUTE_STYLE, gtk::ACCESSIBLE_ATTRIBUTE_STYLE_NORMAL);
            vec![(style.into(), normal.into())]
        }

        fn caret_position(&self) -> u32 {
            self.with(|reading| reading.cursor.map_or(0, |place| reading.offset(place)) as u32)
        }

        fn contents(&self, start: u32, end: u32) -> Option<glib::Bytes> {
            let text = self.with(|reading| reading.slice(start as usize, end as usize));
            Some(glib::Bytes::from_owned(text))
        }

        fn contents_at(&self, offset: u32, granularity: Granularity) -> Option<(u32, u32, glib::Bytes)> {
            let unit = match granularity {
                Granularity::Character => Unit::Character,
                Granularity::Word => Unit::Word,
                // A terminal knows no longer ones.
                _ => Unit::Line,
            };
            Some(self.with(|reading| {
                let (start, end) = reading.unit(offset as usize, unit);
                let text = glib::Bytes::from_owned(reading.slice(start, end));
                (start as u32, end as u32, text)
            }))
        }

        fn selection(&self) -> Vec<Range> {
            let range = |reading: &Reading| {
                let (start, end) = reading.selection?;
                let start = reading.offset(start);
                Some(Range::new(start, reading.offset(end).saturating_sub(start)))
            };
            self.with(|reading| range(reading).into_iter().collect())
        }

        fn extents(&self, start: u32, end: u32) -> Option<graphene::Rect> {
            let Rect { x, y, width, height } = self.with(|reading| reading.area(start as usize, end as usize));
            let place = self.place.get();
            let [x, y, width, height] = [x - place.x, y - place.y, width, height].map(|side| side as f32);
            Some(graphene::Rect::new(x, y, width, height))
        }

        fn offset(&self, point: &graphene::Point) -> Option<u32> {
            let place = self.place.get();
            let (x, y) = (f64::from(point.x()) + place.x, f64::from(point.y()) + place.y);
            Some(self.with(|reading| reading.at((x, y))) as u32)
        }
    }
}
