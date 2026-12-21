// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The settings in a window of their own, laid out as those of GNOME: the pages and the search on
//! the left, one page on the right. What is on the pages comes from the core.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib, pango};
use kudari_core::dialogs::Dialog;
use kudari_core::i18n::{tr, tr_plain};
use kudari_core::pages::{self, Choice, Control, Group, Row, Surroundings};
use kudari_core::preferences::{self, Preferences, Shortcut, TOGGLE, Values};
use kudari_core::runner::Front;
use kudari_core::search::SHORTCUTS;
use kudari_core::services::Services;
use kudari_core::shortcuts;
use kudari_core::surface::Surface;

use crate::dialogs::{self, hex, rgba};
use crate::keys;
use crate::later::Later;
use crate::services::Gnome;
use crate::window::Kudari;

/// How long the page marks what the search found.
const MARK: Duration = Duration::from_secs(3);
const SIZE: (i32, i32) = (900, 660);
const SMALLEST: (i32, i32) = (360, 300);
/// How many letters the label of a field may have, and a choice beside its label. Longer ones would be
/// cut off.
const LONG_LABEL: usize = 55;
const LONG_CHOICE: usize = 20;

/// What the window looks like beyond what the toolkit gives it.
pub const STYLE: &str = "
.kudari-found { background: color-mix(in srgb, var(--accent-bg-color) 25%, transparent); transition: background 200ms; }
dropdown.kudari-choice > button { font-weight: normal; }
.kudari-lines { background: color-mix(in srgb, currentColor 10%, transparent); border-radius: 9px; }
.kudari-lines textview { background: none; padding: 9px; }
";

/// What the pages ask of GNOME.
struct Around<'a> {
    gnome: &'a Gnome,
    /// Those that the window found once, as the search asks for them with each letter.
    fonts: &'a OnceCell<Vec<String>>,
}

impl Surroundings for Around<'_> {
    fn services(&self) -> &dyn Services {
        self.gnome
    }

    fn fonts(&self) -> Vec<String> {
        self.fonts.get_or_init(|| fixed(&self.gnome.look.texts())).clone()
    }

    /// None: the colors follow GNOME.
    fn themes(&self) -> Vec<Choice> {
        Vec::new()
    }

    /// Nothing: the shortcuts are a page.
    fn shortcuts_text(&self) -> String {
        String::new()
    }

    fn can_import(&self) -> bool {
        self.gnome.can_import()
    }
}

/// The names of the fonts for text with a fixed width. Those of emojis have no letters.
fn fixed(texts: &pango::Context) -> Vec<String> {
    let has_letters = |name: &str| {
        let mut font = pango::FontDescription::new();
        font.set_family(name);
        font.set_size(12 * pango::SCALE);
        texts.load_font(&font).is_some_and(|font| font.has_char('a'))
    };
    let families = texts.list_families();
    let fixed = families.iter().filter(|family| family.is_monospace());
    let names = fixed.map(pango::prelude::FontFamilyExt::name);
    let mut names: Vec<String> = names.filter(|name| has_letters(name)).map(Into::into).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// Brings a row to what the settings say.
type Shows = Box<dyn Fn(&Settings, &Values, &Gnome)>;

/// A row or a group of the page, which the search can find by its key.
struct Place {
    key: String,
    widget: gtk::Widget,
}

/// The row of a shortcut.
struct Keys {
    action: &'static str,
    row: adw::ActionRow,
    label: gtk::Label,
    /// The buttons that remove the shortcut and bring back the usual one.
    others: Option<(gtk::Button, gtk::Button)>,
}

pub struct Settings {
    kudari: Weak<Kudari>,
    window: adw::Window,
    split: adw::NavigationSplitView,
    list: gtk::ListBox,
    search: gtk::SearchEntry,
    /// What is below the search: the pages, what it found, or that it found nothing.
    below: gtk::Stack,
    hits: gtk::ListBox,
    side: adw::NavigationPage,
    body: adw::Bin,
    state: RefCell<Preferences>,
    fonts: OnceCell<Vec<String>>,
    shows: RefCell<Vec<Shows>>,
    shortcuts: RefCell<Vec<Keys>>,
    places: RefCell<Vec<Place>>,
    /// The controls change by themselves, not by the user.
    quiet: Cell<bool>,
    mark: RefCell<Option<Later>>,
}

/// The picture of a page, of those that GNOME has.
fn picture(page: &str) -> &'static str {
    match page {
        "window" => "focus-windows-symbolic",
        "behavior" => "preferences-system-symbolic",
        "appearance" => "preferences-desktop-appearance-symbolic",
        "terminal" => "utilities-terminal-symbolic",
        "terminal-behavior" => "input-mouse-symbolic",
        "security" => "security-high-symbolic",
        _ => "input-keyboard-symbolic",
    }
}

impl Settings {
    /// Opens the window on a page, or on the first one.
    pub fn open(kudari: &Rc<Kudari>, page: Option<&str>) -> Rc<Self> {
        let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        for (id, title) in Preferences::pages() {
            list.append(&entry(picture(id), &title));
        }
        let hits = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .selection_mode(gtk::SelectionMode::None)
            .build();
        let none = adw::StatusPage::builder()
            .title(tr("@info:placeholder", "No matching settings"))
            .icon_name("system-search-symbolic")
            .css_classes(["compact"])
            .build();
        let below = gtk::Stack::new();
        for (name, widget) in [("pages", list.upcast_ref::<gtk::Widget>()), ("hits", hits.upcast_ref())] {
            let scrolled = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(widget)
                .build();
            below.add_named(&scrolled, Some(name));
        }
        below.add_named(&none, Some("none"));

        let find = tr("@label:textbox", "Find a setting");
        let search = gtk::SearchEntry::builder()
            .placeholder_text(&find)
            .margin_start(6)
            .margin_end(6)
            .margin_bottom(6)
            .build();
        search.update_property(&[gtk::accessible::Property::Label(&find)]);
        let bars = adw::ToolbarView::builder().content(&below).build();
        bars.add_top_bar(&adw::HeaderBar::new());
        bars.add_top_bar(&search);
        let sidebar = adw::NavigationPage::new(&bars, &tr_plain("@title:menu", "Settings"));

        let body = adw::Bin::new();
        let bars = adw::ToolbarView::builder().content(&body).build();
        bars.add_top_bar(&adw::HeaderBar::new());
        let side = adw::NavigationPage::new(&bars, "Kudari");
        let split = adw::NavigationSplitView::builder()
            .sidebar(&sidebar)
            .content(&side)
            .min_sidebar_width(240.0)
            .show_content(true)
            .build();

        let window = adw::Window::builder()
            .application(kudari.app())
            .title(tr_plain("@title:menu", "Settings"))
            .default_width(SIZE.0)
            .default_height(SIZE.1)
            .width_request(SMALLEST.0)
            .height_request(SMALLEST.1)
            .content(&split)
            .build();
        // On a narrow window, the pages and the page take turns.
        let narrow = adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            620.0,
            adw::LengthUnit::Sp,
        );
        let narrow = adw::Breakpoint::new(narrow);
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);
        search.set_key_capture_widget(Some(&window));

        let settings = Rc::new(Self {
            kudari: Rc::downgrade(kudari),
            window,
            split,
            list,
            search,
            below,
            hits,
            side,
            body,
            state: RefCell::new(Preferences::new(page)),
            fonts: OnceCell::new(),
            shows: RefCell::default(),
            shortcuts: RefCell::default(),
            places: RefCell::default(),
            quiet: Cell::default(),
            mark: RefCell::default(),
        });
        settings.connect();
        settings.turned();
        settings.window.present();
        settings
    }

    /// Shows a page, or the one that is open, above other windows.
    pub fn present(self: &Rc<Self>, page: Option<&str>) {
        if let Some(page) = page {
            self.go(|state| state.open(page));
        }
        self.window.present();
    }

    /// Lets `then` run with the window, as long as it is there.
    fn later<A>(self: &Rc<Self>, then: impl Fn(&Rc<Self>, A) + 'static) -> impl Fn(A) + 'static {
        let weak = Rc::downgrade(self);
        move |given| {
            if let Some(settings) = weak.upgrade() {
                then(&settings, given);
            }
        }
    }

    /// The same for something that the user changes, which is not to hear of its own changes.
    fn hears<A>(self: &Rc<Self>, then: impl Fn(&Rc<Self>, A) + 'static) -> impl Fn(A) + 'static {
        self.later(move |settings, given| {
            if !settings.quiet.get() {
                then(settings, given);
            }
        })
    }

    fn connect(self: &Rc<Self>) {
        let go = self.later(|settings, place: i32| {
            let page = usize::try_from(place).ok();
            let page = page.and_then(|page| Preferences::pages().into_iter().nth(page));
            if let Some((page, _)) = page {
                settings.go(|state| state.open(page));
                settings.split.set_show_content(true);
            }
        });
        self.list.connect_row_activated(move |_, row| go(row.index()));
        let choose = self.later(|settings, place: i32| settings.choose(usize::try_from(place).unwrap_or(usize::MAX)));
        self.hits.connect_row_activated(move |_, row| choose(row.index()));
        let find = self.later(|settings, ()| settings.find());
        self.search.connect_search_changed(move |_| find(()));
        let first = self.later(|settings, ()| {
            // The search itself waits a moment for more letters.
            settings.find();
            settings.choose(0);
        });
        self.search.connect_activate(move |_| first(()));
        let stop = self.later(|settings, ()| settings.leave());
        self.search.connect_stop_search(move |_| stop(()));
        // What the user types elsewhere in the window begins a search as well, and goes on in its field.
        self.search.connect_search_started(|search| {
            search.grab_focus();
        });

        // Before the widgets, as the shortcut may be one of theirs.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, held| {
            let taken = weak.upgrade().is_some_and(|settings| settings.records(key, held));
            if taken {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.window.add_controller(keys);
        let shortcuts = gtk::ShortcutController::new();
        let shortcut = |keys: &str, then: fn(&Rc<Self>)| {
            let weak = Rc::downgrade(self);
            let action = gtk::CallbackAction::new(move |_, _| {
                if let Some(settings) = weak.upgrade() {
                    then(&settings);
                }
                glib::Propagation::Stop
            });
            let shortcut = gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string(keys), Some(action));
            shortcuts.add_shortcut(shortcut);
        };
        shortcut("Escape", |settings| settings.leave());
        shortcut("<Control>w", |settings| settings.window.close());
        shortcut("<Control>f", |settings| {
            settings.split.set_show_content(false);
            settings.search.grab_focus();
        });
        self.window.add_controller(shortcuts);

        let closes = self.later(|settings, ()| {
            settings.ends();
            if let Some(kudari) = settings.kudari.upgrade() {
                kudari.settings_closed();
            }
        });
        self.window.connect_close_request(move |_| {
            closes(());
            glib::Propagation::Proceed
        });
    }

    /// Ends the search, or closes the window without one.
    fn leave(&self) {
        if self.search.text().is_empty() {
            self.window.close();
        } else {
            self.search.set_text("");
        }
    }

    /// Takes over what the user was writing, before the window or Kudari is gone.
    pub fn ends(&self) {
        // A field counts as done once it loses the keyboard.
        gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        self.change(|state, surface| state.written(None, surface));
    }

    /// Lets the state of the window and the app do something together.
    fn change(&self, action: impl FnOnce(&mut Preferences, &mut Surface<Gnome>)) {
        if let Some(kudari) = self.kudari.upgrade() {
            kudari.with(|surface| action(&mut self.state.borrow_mut(), surface));
            self.refresh();
        }
    }

    /// Goes to a page that `opens` opens.
    fn go(self: &Rc<Self>, opens: impl FnOnce(&mut Preferences)) {
        self.ends();
        opens(&mut self.state.borrow_mut());
        self.turned();
    }

    fn find(self: &Rc<Self>) {
        let Some(kudari) = self.kudari.upgrade() else {
            return;
        };
        let query = self.search.text();
        let mut state = self.state.borrow_mut();
        kudari.look_at(|runner| state.search(query.trim().to_owned(), &self.around(runner.front())));
        self.hits.remove_all();
        for hit in state.hits() {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&hit.label)
                .subtitle(&hit.place)
                .activatable(true)
                .build();
            self.hits.append(&row);
        }
        let shows = match (state.query().is_empty(), state.hits().is_empty()) {
            (true, _) => "pages",
            (false, true) => "none",
            (false, false) => "hits",
        };
        self.below.set_visible_child_name(shows);
    }

    /// Opens the page with a hit, scrolls to it and marks it for a moment.
    fn choose(self: &Rc<Self>, hit: usize) {
        if self.state.borrow().hits().get(hit).is_none() {
            return;
        }
        self.go(|state| state.choose(hit));
        self.search.set_text("");
        self.below.set_visible_child_name("pages");
        self.split.set_show_content(true);
        let found = self.state.borrow().found().map(str::to_owned);
        let places = self.places.borrow();
        let place = places.iter().find(|place| Some(&place.key) == found.as_ref());
        let Some(widget) = place.map(|place| place.widget.clone()) else {
            return;
        };
        widget.add_css_class("kudari-found");
        let unmark = self.later(|settings, ()| {
            if let Some(mut later) = settings.mark.take() {
                later.came();
            }
            settings.state.borrow_mut().unmark();
            for place in settings.places.borrow().iter() {
                place.widget.remove_css_class("kudari-found");
            }
        });
        self.mark.replace(Some(Later::new(MARK, move || unmark(()))));
        // The page has a size only with the next frame.
        widget.grab_focus();
        widget.add_tick_callback(|widget, _| {
            let view = widget.ancestor(gtk::Viewport::static_type());
            let Some(view) = view.and_downcast::<gtk::Viewport>().filter(|view| view.height() > 0) else {
                return glib::ControlFlow::Continue;
            };
            // A third below the upper edge.
            let place = widget.compute_point(&view, &gtk::graphene::Point::zero());
            if let Some((bar, place)) = view.vadjustment().zip(place) {
                bar.set_value(bar.value() + f64::from(place.y()) - f64::from(view.height()) / 3.0);
            }
            glib::ControlFlow::Break
        });
    }

    fn around<'a>(&'a self, gnome: &'a Gnome) -> Around<'a> {
        Around {
            gnome,
            fonts: &self.fonts,
        }
    }

    /// Another page is open.
    fn turned(self: &Rc<Self>) {
        let Some(kudari) = self.kudari.upgrade() else {
            return;
        };
        let id = self.state.borrow().page();
        let (page, keys) = kudari.look_at(|runner| {
            let front = runner.front();
            (pages::page(id, &self.around(front)), preferences::shortcuts(front))
        });
        self.shows.take();
        self.shortcuts.take();
        self.places.take();
        self.mark.take();
        let shown = adw::PreferencesPage::new();
        if let Some(page) = &page {
            for (place, group) in page.groups.iter().enumerate() {
                shown.add(&self.group(place, group));
            }
        } else {
            let (global, inside): (Vec<_>, Vec<_>) = keys.iter().partition(|shortcut| shortcut.action == TOGGLE);
            for part in [global, inside].into_iter().filter(|part| !part.is_empty()) {
                let group = adw::PreferencesGroup::new();
                for shortcut in part {
                    group.add(&self.shortcut(shortcut));
                }
                shown.add(&group);
            }
        }
        self.body.set_child(Some(&shown));
        let pages = Preferences::pages();
        let (place, title) = (0..)
            .zip(pages)
            .find(|(_, (known, _))| *known == id)
            .map_or_else(Default::default, |(place, (_, title))| (place, title));
        self.side.set_title(&title);
        self.list.select_row(self.list.row_at_index(place).as_ref());
        self.refresh();
    }

    /// The settings changed, here or elsewhere.
    pub fn refresh(&self) {
        let Some(kudari) = self.kudari.upgrade() else {
            return;
        };
        self.quiet.set(true);
        kudari.look_at(|runner| {
            let values = Values::new(runner);
            for show in self.shows.borrow().iter() {
                show(self, &values, runner.front());
            }
            if self.state.borrow().page() == SHORTCUTS {
                self.show_shortcuts(&preferences::shortcuts(runner.front()));
            }
        });
        self.quiet.set(false);
    }

    fn show(&self, show: impl Fn(&Self, &Values, &Gnome) + 'static) {
        self.shows.borrow_mut().push(Box::new(show));
    }

    fn place(&self, key: impl Into<String>, widget: &impl IsA<gtk::Widget>) {
        self.places.borrow_mut().push(Place {
            key: key.into(),
            widget: widget.clone().upcast(),
        });
    }

    fn set(&self, key: &'static str, value: &str) {
        self.change(|_, surface| surface.runner.set_setting(key, value));
    }

    fn group(self: &Rc<Self>, place: usize, group: &Group) -> adw::PreferencesGroup {
        let shown = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(&group.title))
            .build();
        self.place(format!("group-{place}"), &shown);
        for row in &group.rows {
            let widget = self.row(row);
            self.place(row.key, &widget);
            shown.add(&widget);
        }
        shown
    }

    fn row(self: &Rc<Self>, row: &Row) -> gtk::Widget {
        let key = row.key;
        let widget = match &row.control {
            Control::Switch { .. } | Control::Autostart => self.switch(row),
            Control::Number {
                from,
                to,
                step,
                unit,
                zero,
            } => self.number(row, (*from, *to, *step), unit, zero),
            Control::Slider { from, to } => self.slider(row, *from, *to),
            Control::Choice(choices) | Control::Radio(choices) => self.choice(row, choices),
            Control::Text => self.text(row),
            Control::Lines => self.lines(row),
            Control::Color => self.color(row, false),
            Control::OptionalColor { .. } => self.color(row, true),
            Control::Import => self.import(),
            // The text says it all, and the shortcuts are a page.
            Control::Info | Control::Shortcuts => adw::ActionRow::new().upcast(),
        };
        if let Some(named) = widget.downcast_ref::<adw::PreferencesRow>() {
            named.set_use_markup(false);
            named.set_title(row.title());
        }
        let shown = widget.clone();
        let autostart = row.control == Control::Autostart;
        let described = row.clone();
        self.show(move |_, values, gnome| {
            let choice = shown
                .downcast_ref::<adw::ComboRow>()
                .is_some_and(ComboRowExt::uses_subtitle);
            if let Some(shown) = shown.downcast_ref::<adw::ActionRow>().filter(|_| !choice) {
                shown.set_subtitle(&values.below(&described, gnome));
            }
            if !autostart {
                shown.set_sensitive(values.works(key));
            }
        });
        widget
    }

    /// Asks before the settings of Yakuake replace these.
    fn import(self: &Rc<Self>) -> gtk::Widget {
        let shown = adw::ActionRow::builder().activatable(true).build();
        shown.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let asks = self.later(|settings, ()| {
            let imports = settings.later(|settings, answer: Option<Dialog>| {
                if answer.is_some() {
                    settings.change(|_, surface| surface.runner.import());
                    settings.turned();
                }
            });
            dialogs::show(&Dialog::import(), &settings.window, imports);
        });
        shown.connect_activated(move |_| asks(()));
        shown.upcast()
    }

    fn switch(self: &Rc<Self>, row: &Row) -> gtk::Widget {
        let shown = adw::SwitchRow::new();
        let turned = row.clone();
        let turns = self.hears(move |settings, on: bool| settings.turn(&turned, on));
        shown.connect_active_notify(move |shown| turns(shown.is_active()));
        let (control, turned) = (shown.clone(), row.clone());
        self.show(move |_, values, gnome| {
            let (is_on, turns) = values.turn(&turned, gnome);
            control.set_active(is_on);
            control.set_sensitive(turns.is_some());
        });
        shown.upcast()
    }

    /// Turns the switch of a row, unless it is that way already.
    fn turn(&self, row: &Row, on: bool) {
        self.change(|_, surface| {
            let (is_on, turns) = Values::new(&surface.runner).turn(row, surface.runner.front());
            if let Some(turns) = turns.filter(|_| is_on != on) {
                Preferences::turn(turns, surface);
            }
        });
    }

    fn number(
        self: &Rc<Self>,
        row: &Row,
        (from, to, step): (i32, i32, i32),
        unit: &'static str,
        zero: &str,
    ) -> gtk::Widget {
        let step = f64::from(step);
        // The usual role of such a row hides it from screen readers, together with the number in it.
        let shown = adw::SpinRow::builder()
            .accessible_role(gtk::AccessibleRole::ListItem)
            .adjustment(&gtk::Adjustment::new(
                from.into(),
                from.into(),
                to.into(),
                step,
                step * 10.0,
                0.0,
            ))
            .build();
        // Otherwise the row takes no unit.
        shown.set_numeric(false);
        // What 0 means shows instead of it.
        let (zero, none) = (zero.to_owned(), zero.to_owned());
        shown.connect_output(move |shown| {
            let text = number_text(shown.value() as i32, unit, &zero);
            if shown.text() != text {
                shown.set_text(&text);
            }
            true
        });
        shown.connect_input(move |shown| {
            let number = typed(&shown.text(), from, &none);
            Some(Ok(number.unwrap_or_else(|| shown.value())))
        });
        let key = row.key;
        let sets = self.hears(move |settings, value: f64| settings.set(key, &value.to_string()));
        shown.connect_value_notify(move |shown| sets(shown.value()));
        let control = shown.clone();
        self.show(move |_, values, _| control.set_value(values.number(key).into()));
        shown.upcast()
    }

    fn slider(self: &Rc<Self>, row: &Row, from: i32, to: i32) -> gtk::Widget {
        let key = row.key;
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, from.into(), to.into(), 1.0);
        scale.set_width_request(220);
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Left);
        scale.set_format_value_func(|_, value| format!("{value:.0} %"));
        scale.update_property(&[gtk::accessible::Property::Label(row.title())]);
        let sets = self.hears(move |settings, value: f64| settings.set(key, &value.round().to_string()));
        scale.connect_value_changed(move |scale| sets(scale.value()));
        let shown = adw::ActionRow::new();
        shown.add_suffix(&scale);
        self.show(move |_, values, _| scale.set_value(values.number(key).into()));
        shown.upcast()
    }

    fn choice(self: &Rc<Self>, row: &Row, choices: &[Choice]) -> gtk::Widget {
        let key = row.key;
        let names: Vec<_> = choices.iter().map(|choice| choice.text.as_str()).collect();
        let model = gtk::StringList::new(&names);
        let text = gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string");
        let is_long = names.iter().any(|name| name.chars().count() > LONG_CHOICE);
        let values: Rc<[String]> = choices.iter().map(|choice| choice.value.clone()).collect();
        let chosen = values.clone();
        let sets = self.hears(move |settings, place: u32| {
            let value = usize::try_from(place).ok().and_then(|place| chosen.get(place));
            if let Some(value) = value {
                settings.set(key, value);
            }
        });
        let place = move |now: &Values| {
            let now = now.text(key);
            let place = (0..).zip(values.iter()).find(|(_, value)| **value == now);
            place.map_or(0, |(place, _)| place)
        };
        // A long choice goes below the label, or, where a text is there, into a list that never cuts it off.
        if is_long && !(row.description.is_empty() && row.notes.is_empty()) {
            let list = gtk::DropDown::builder()
                .model(&model)
                .valign(gtk::Align::Center)
                .css_classes(["flat", "kudari-choice"])
                .build();
            list.update_property(&[gtk::accessible::Property::Label(row.title())]);
            list.connect_selected_notify(move |list| sets(list.selected()));
            let shown = adw::ActionRow::builder().activatable_widget(&list).build();
            shown.add_suffix(&list);
            self.show(move |_, now, _| list.set_selected(place(now)));
            return shown.upcast();
        }
        let shown = adw::ComboRow::builder()
            .expression(&text)
            .model(&model)
            .use_subtitle(is_long)
            .build();
        // Enough of them that a letter finds one sooner than the eye.
        if choices.len() > 8 {
            shown.set_enable_search(true);
            shown.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
        }
        shown.connect_selected_notify(move |shown| sets(shown.selected()));
        let control = shown.clone();
        self.show(move |_, now, _| control.set_selected(place(now)));
        shown.upcast()
    }

    /// A line of text, with the label in the field while that is empty.
    fn text(self: &Rc<Self>, row: &Row) -> gtk::Widget {
        if row.title().chars().count() > LONG_LABEL {
            let field = gtk::Entry::new();
            field.update_property(&[gtk::accessible::Property::Label(row.title())]);
            self.field(row.key, &field);
            return below(row, &field);
        }
        let shown = adw::EntryRow::new();
        self.field(row.key, &shown);
        shown.upcast()
    }

    /// Lets a field write the text of a setting, which counts once the user leaves it.
    fn field(self: &Rc<Self>, key: &'static str, field: &(impl IsA<gtk::Widget> + IsA<gtk::Editable>)) {
        let writes = self.hears(move |settings, text: String| settings.state.borrow_mut().write(key, text));
        field.connect_changed(move |field| writes(field.text().into()));
        let done = self.later(move |settings, ()| settings.change(|state, surface| state.written(Some(key), surface)));
        let done = Rc::new(done);
        let entered = done.clone();
        if let Some(row) = field.dynamic_cast_ref::<adw::EntryRow>() {
            row.connect_entry_activated(move |_| entered(()));
        } else if let Some(entry) = field.dynamic_cast_ref::<gtk::Entry>() {
            entry.connect_activate(move |_| entered(()));
        }
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(move |_| done(()));
        field.add_controller(focus);
        let control = field.clone();
        self.show(move |settings, values, _| {
            let text = settings.state.borrow().text(key, values);
            if control.text() != text {
                control.set_text(&text);
            }
        });
    }

    /// Several lines of text, below their label. Nothing tells when such a field is done.
    fn lines(self: &Rc<Self>, row: &Row) -> gtk::Widget {
        let key = row.key;
        let text = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .build();
        text.update_property(&[gtk::accessible::Property::Label(row.title())]);
        let sets = self.hears(move |settings, text: glib::GString| settings.set(key, text.trim_end()));
        let buffer = text.buffer();
        let whole = |buffer: &gtk::TextBuffer| buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        buffer.connect_changed(move |buffer| sets(whole(buffer)));
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&text)
            .min_content_height(80)
            .max_content_height(200)
            .propagate_natural_height(true)
            .css_classes(["kudari-lines"])
            .build();
        self.show(move |_, values, _| {
            let now = values.text(key);
            if whole(&buffer).trim_end() != now {
                buffer.set_text(&now);
            }
        });
        below(row, &scrolled)
    }

    /// A color, with a switch where there may be none.
    fn color(self: &Rc<Self>, row: &Row, optional: bool) -> gtk::Widget {
        let key = row.key;
        let shown = adw::ActionRow::new();
        let dialog = gtk::ColorDialog::builder().title(row.title()).with_alpha(false).build();
        let button = gtk::ColorDialogButton::builder()
            .dialog(&dialog)
            .valign(gtk::Align::Center)
            .build();
        button.update_property(&[gtk::accessible::Property::Label(row.title())]);
        let sets = self.hears(move |settings, color: gdk::RGBA| settings.set(key, &hex(color)));
        button.connect_rgba_notify(move |button| sets(button.rgba()));
        shown.add_suffix(&button);
        let color = button.clone();
        self.show(move |_, values, _| {
            let now = rgba(&values.text(key));
            color.set_visible(now.is_some() || !optional);
            if let Some(now) = now {
                color.set_rgba(&now);
            }
        });
        if !optional {
            shown.set_activatable_widget(Some(&button));
            return shown.upcast();
        }
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        switch.update_property(&[gtk::accessible::Property::Label(row.title())]);
        let turned = row.clone();
        let turns = self.hears(move |settings, on: bool| settings.turn(&turned, on));
        switch.connect_active_notify(move |switch| turns(switch.is_active()));
        shown.add_suffix(&switch);
        shown.set_activatable_widget(Some(&switch));
        let turned = row.clone();
        self.show(move |_, values, gnome| switch.set_active(values.turn(&turned, gnome).0));
        shown.upcast()
    }

    fn shortcut(self: &Rc<Self>, shortcut: &Shortcut) -> adw::ActionRow {
        let action = shortcut.action;
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(&shortcut.title)
            .activatable(true)
            .build();
        let label = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).build();
        row.add_suffix(&label);
        let record = self.later(move |settings, ()| {
            settings.state.borrow_mut().record(action);
            settings.refresh();
        });
        row.connect_activated(move |_| record(()));
        let small = |picture: &str, hint: String, sequences: Vec<String>| {
            let button = gtk::Button::builder()
                .icon_name(picture)
                .tooltip_text(hint)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let sets = self.later(move |settings, ()| {
                settings.change(|state, surface| state.set_shortcut(action, &sequences, surface));
            });
            button.connect_clicked(move |_| sets(()));
            row.add_suffix(&button);
            button
        };
        let others = shortcut.usual.clone().map(|usual| {
            let remove = small(
                "edit-clear-symbolic",
                tr("@info:tooltip", "Remove the shortcut"),
                Vec::new(),
            );
            let back = small("edit-undo-symbolic", tr("@info:tooltip", "Back to the default"), usual);
            (remove, back)
        });
        self.place(action, &row);
        self.shortcuts.borrow_mut().push(Keys {
            action,
            row: row.clone(),
            label,
            others,
        });
        row
    }

    fn show_shortcuts(&self, now: &[Shortcut]) {
        let state = self.state.borrow();
        for shown in self.shortcuts.borrow().iter() {
            let Some(shortcut) = now.iter().find(|shortcut| shortcut.action == shown.action) else {
                continue;
            };
            let records = state.records() == Some(shown.action);
            let text = if records {
                tr("@action:button", "Press a shortcut…")
            } else if shortcut.sequences.is_empty() {
                tr("@info no keyboard shortcut", "None")
            } else {
                shortcut.sequences.join(", ")
            };
            shown.label.set_text(&text);
            shown
                .label
                .set_css_classes(&[if records { "accent" } else { "dimmed" }]);
            if let Some((remove, back)) = &shown.others {
                remove.set_sensitive(!shortcut.sequences.is_empty());
                back.set_sensitive(shortcut.usual.as_ref() != Some(&shortcut.sequences));
            }
            let refused = state.refused().filter(|_| shown.action == TOGGLE);
            shown.row.set_subtitle(refused.unwrap_or_default());
        }
    }

    /// Gives a pressed key to the action that waits for its shortcut. Returns whether one does.
    fn records(&self, key: gdk::Key, held: gdk::ModifierType) -> bool {
        let Some(action) = self.state.borrow().records() else {
            return false;
        };
        match shortcuts::sequence(keys::modifiers(held), keys::key(key).0) {
            Some(sequence) if sequence == "Esc" => {
                self.state.borrow_mut().record(action);
                self.refresh();
            }
            Some(sequence) => self.change(|state, surface| state.recorded(sequence, surface)),
            // A modifier alone, or a key that cannot be one.
            None => {}
        }
        true
    }
}

/// A row with its control below the label, which has all the room it needs.
fn below(row: &Row, control: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let label = gtk::Label::builder().label(row.title()).xalign(0.0).wrap(true).build();
    let both = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    both.append(&label);
    both.append(control);
    adw::PreferencesRow::builder()
        .child(&both)
        .activatable(false)
        .focusable(false)
        .build()
        .upcast()
}

/// An entry of the list with the pages.
/// A page in the list of them. Its name is for screen readers, as GTK takes none from the label.
fn entry(picture: &str, title: &str) -> gtk::ListBoxRow {
    let entry = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    entry.append(&gtk::Image::from_icon_name(picture));
    let label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    entry.append(&label);
    let row = gtk::ListBoxRow::builder().child(&entry).build();
    row.update_property(&[gtk::accessible::Property::Label(title)]);
    row
}

/// A number as its row shows it.
fn number_text(number: i32, unit: &str, zero: &str) -> String {
    if number == 0 && !zero.is_empty() {
        zero.to_owned()
    } else if unit.is_empty() {
        number.to_string()
    } else {
        format!("{number}\u{a0}{unit}")
    }
}

/// The number that the user typed, of which only the digits count. An empty field stands for 0 where
/// that is one of the numbers, and else for none.
fn typed(text: &str, from: i32, zero: &str) -> Option<f64> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        let none = text.trim().is_empty() || text == zero;
        return (none && from == 0).then_some(0.0);
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::tests::on_the_thread_of_gtk;

    #[test]
    fn the_fonts_have_letters_of_one_width() {
        on_the_thread_of_gtk(|| {
            let fonts = fixed(&crate::fonts::tests::choice().context);
            assert!(!fonts.is_empty());
            assert!(fonts.iter().all(|name| !name.contains("Emoji")), "{fonts:?}");
        });
    }

    #[test]
    fn a_number_shows_its_unit_and_what_0_means() {
        assert_eq!(number_text(80, "%", ""), "80\u{a0}%");
        assert_eq!(number_text(0, "%", ""), "0\u{a0}%");
        assert_eq!(number_text(0, "s", "Never"), "Never");
        assert_eq!(number_text(12, "", "Off"), "12");
    }

    #[test]
    fn only_the_digits_of_a_number_count() {
        let number = |text: &str, from| typed(text, from, "Never").map(|number| number as i32);
        assert_eq!(number("80\u{a0}%", 10), Some(80));
        assert_eq!(number(" 1 2 s", 0), Some(12));
        assert_eq!(number("Never", 0), Some(0));
        assert_eq!(number("", 0), Some(0));
        assert_eq!(number("", 10), None, "it stays as it was");
        assert_eq!(number("ten", 0), None);
    }
}
