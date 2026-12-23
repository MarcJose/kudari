// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The bar below the terminals: new tabs, the tabs, and the buttons of the window.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gdk, gio, glib};
use kudari_core::app::{App, Tab};
use kudari_core::i18n::tr;
use kudari_core::sessions::SessionId;
use kudari_core::settings::Settings;
use kudari_core::tabs::{self, Inks, Turns};
use serde_json::Value;

use crate::menu::Menus;
use crate::window::Kudari;

/// How the stylesheet names a tab.
const TAB: &str = "tab";

/// A button without a frame, as those of a header bar.
fn dress(button: &impl IsA<gtk::Widget>, hint: &str) {
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    // The keys stay with the terminals. What some buttons consist of would take them as well.
    let mut parts = vec![button.clone().upcast()];
    while let Some(part) = parts.pop() {
        part.set_focusable(false);
        parts.extend(children(&part).filter(|part| !part.is::<gtk::Popover>()));
    }
    button.set_tooltip_text(Some(hint));
}

/// A tab as it shows.
struct Shown {
    page: adw::TabPage,
    session: SessionId,
    picture: Option<String>,
}

pub struct Bar {
    pub widget: gtk::Box,
    /// The tabs. Their pages are empty: the terminals of all of them have one widget together.
    pages: adw::TabView,
    tabs: adw::TabBar,
    /// Where the tabs were, if the user wants none.
    space: gtk::Box,
    agents: gtk::Button,
    keep: gtk::ToggleButton,
    main: gtk::MenuButton,
    sessions: adw::SplitButton,
    /// The menu for new sessions, as its button has it.
    session_menu: RefCell<Value>,
    menus: Menus,
    shown: RefCell<Vec<Shown>>,
    /// The bar takes over what the app has, and nothing of that is from the user.
    updates: Cell<bool>,
    turns: Cell<Turns>,
}

impl Bar {
    pub fn new(kudari: &Weak<Kudari>, menus: &Menus) -> Rc<Self> {
        let sessions = adw::SplitButton::builder()
            .icon_name("tab-new-symbolic")
            .dropdown_tooltip(tr("@title:menu", "New Session With"))
            .direction(gtk::ArrowType::Up)
            .build();
        let hint = tr("@action", "New Session");
        dress(&sessions, &hint);
        // Its first half would have the name of the other one.
        if let Some(button) = children(sessions.upcast_ref()).find(gtk::Widget::is::<gtk::Button>) {
            button.reset_relation(gtk::AccessibleRelation::LabelledBy);
            button.reset_relation(gtk::AccessibleRelation::DescribedBy);
            let (name, says) = (Property::Label(&hint), Property::Description(&hint));
            button.update_property(&[name, says]);
        }

        let pages = adw::TabView::new();
        // Kudari has its own, which the user can change.
        pages.set_shortcuts(adw::TabViewShortcuts::NONE);
        let tabs = adw::TabBar::builder()
            .view(&pages)
            .autohide(false)
            .hexpand(true)
            .css_classes(["inline"])
            .can_focus(false)
            .build();
        let space = gtk::Box::builder().hexpand(true).visible(false).build();

        let agents = gtk::Button::from_icon_name("view-reveal-symbolic");
        let hint = tr(
            "@info:tooltip",
            "An AI agent has access to your terminals. Click to end its access.",
        );
        dress(&agents, &hint);
        agents.set_visible(false);
        let keep = gtk::ToggleButton::builder().icon_name("view-pin-symbolic").build();
        dress(&keep, &tr("@info:tooltip", "Keep open when the focus moves elsewhere"));
        let main = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .direction(gtk::ArrowType::Up)
            .build();
        dress(&main, &tr("@info:tooltip", "Open Menu"));
        main.set_create_popup_func(glib::clone!(
            #[strong]
            kudari,
            #[strong]
            menus,
            move |main| act(&kudari, |kudari| {
                main.set_popover(Some(&menus.popover(&kudari.main_menu(), None)));
            })
        ));
        let quit = gtk::Button::from_icon_name("window-close-symbolic");
        dress(&quit, &tr("@info:tooltip Quits the application", "Quit"));

        let widget = gtk::Box::builder().css_classes(["kudari-bar"]).build();
        widget.append(&sessions);
        widget.append(&tabs);
        widget.append(&space);
        for button in [
            agents.upcast_ref::<gtk::Widget>(),
            keep.as_ref(),
            main.as_ref(),
            quit.as_ref(),
        ] {
            widget.append(button);
        }
        let bar = Rc::new(Self {
            widget,
            pages,
            tabs,
            space,
            agents,
            keep,
            main,
            sessions,
            session_menu: RefCell::default(),
            menus: menus.clone(),
            shown: RefCell::default(),
            updates: Cell::default(),
            turns: Cell::default(),
        });
        bar.connect_buttons(kudari, &quit);
        bar.connect_tabs(kudari);
        bar.connect_mouse(kudari);
        bar
    }

    fn connect_buttons(&self, kudari: &Weak<Kudari>, quit: &gtk::Button) {
        self.sessions.connect_clicked(glib::clone!(
            #[strong]
            kudari,
            move |_| act(&kudari, |kudari| kudari.trigger("new-session", false))
        ));
        self.agents.connect_clicked(glib::clone!(
            #[strong]
            kudari,
            move |_| act(&kudari, |kudari| kudari.run(|runner| runner.update(App::revoke_agents)))
        ));
        self.keep.connect_clicked(glib::clone!(
            #[strong]
            kudari,
            move |keep| act(&kudari, |kudari| kudari.trigger("keep-open", keep.is_active()))
        ));
        quit.connect_clicked(glib::clone!(
            #[strong]
            kudari,
            move |_| act(&kudari, |kudari| kudari.trigger("file_quit", false))
        ));
    }

    fn connect_tabs(self: &Rc<Self>, kudari: &Weak<Kudari>) {
        self.pages.connect_selected_page_notify(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            move |pages| {
                let session = pages.selected_page().and_then(|page| bar.session(&page));
                if let Some(session) = session.filter(|_| !bar.updates.get()) {
                    act(&kudari, |kudari| {
                        kudari.run(|runner| runner.update(|app| app.raise(session)));
                    });
                }
            }
        ));
        self.pages.connect_close_page(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |pages, page| {
                if bar.updates.get() {
                    return glib::Propagation::Proceed;
                }
                // It goes with its session, which Kudari may ask about first.
                pages.close_page_finish(page, false);
                if let Some(session) = bar.session(page) {
                    act(&kudari, |kudari| {
                        kudari.run(|runner| runner.trigger_for(session, "close-session", false));
                    });
                }
                glib::Propagation::Stop
            }
        ));
        // A tab that the user drops beside the bar would get a window of its own elsewhere.
        self.pages.connect_create_window(|pages| Some(pages.clone()));
        self.pages.connect_page_attached(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            move |_, _, _| {
                if !bar.updates.get() {
                    let kudari = kudari.clone();
                    glib::idle_add_local_once(move || act(&kudari, Kudari::arranged));
                }
            }
        ));
        self.pages.connect_page_reordered(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            move |_, page, place| {
                if let Some((session, target)) = bar.moved(page, place).filter(|_| !bar.updates.get()) {
                    act(&kudari, |kudari| {
                        kudari.run(|runner| runner.update(|app| app.drop_tab(session, target)));
                    });
                }
            }
        ));
    }

    fn connect_mouse(self: &Rc<Self>, kudari: &Weak<Kudari>) {
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        wheel.connect_scroll(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |wheel, _, down| {
                let mut turns = bar.turns.get();
                let count = match wheel.unit() {
                    gdk::ScrollUnit::Surface => turns.pixels(down),
                    _ => turns.notches(down),
                };
                bar.turns.set(turns);
                act(&kudari, |kudari| {
                    for _ in 0..count.abs() {
                        kudari.run(|runner| {
                            runner.update(if count > 0 {
                                App::select_next_tab
                            } else {
                                App::select_previous_tab
                            });
                        });
                    }
                });
                glib::Propagation::Stop
            }
        ));
        self.widget.add_controller(wheel);

        let clicks = gtk::GestureClick::new();
        clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
        clicks.connect_released(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            move |_, count, x, y| {
                if count == 2 {
                    act(&kudari, |kudari| match bar.under(x, y) {
                        Under::Tab(session) => kudari.rename(session),
                        Under::Nothing => kudari.trigger("new-session", false),
                        Under::Button => {}
                    });
                }
            }
        ));
        self.widget.add_controller(clicks);

        let clicks = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
        // The tabs take the click, so that it never ends here.
        clicks.connect_pressed(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[strong]
            kudari,
            move |_, _, x, y| {
                let open = |menu, tab| bar.menus.open(&menu, tab, &bar.widget, (x, y));
                match bar.under(x, y) {
                    Under::Tab(session) => act(&kudari, |kudari| open(kudari.tab_menu(session), Some(session))),
                    Under::Nothing => open(bar.session_menu.borrow().clone(), None),
                    Under::Button => {}
                }
            }
        ));
        self.widget.add_controller(clicks);
    }

    /// Shows the tabs and the settings as the app has them now.
    pub fn update(&self, tabs: Vec<Tab>, settings: &Settings, inks: Inks) {
        // The user drags one beside the bar. It comes back, and then all of them are up to date.
        if self.pages.n_pages() as usize != self.shown.borrow().len() {
            return;
        }
        self.updates.set(true);
        let mut before = self.shown.take();
        let mut shown = Vec::new();
        for (place, tab) in (0..).zip(tabs) {
            let known = before.iter().position(|known| known.session == tab.id);
            let known = known.map(|known| before.swap_remove(known));
            let (page, before) = match known {
                Some(known) => (known.page, known.picture),
                None => (self.pages.append(&adw::Bin::new()), None),
            };
            page.set_title(&tab.title);
            let picture = tabs::picture(&tab, &settings.tab_activity_color, inks);
            if picture != before {
                let icon = picture.clone().map(glib::Bytes::from_owned);
                page.set_icon(icon.map(|icon| gio::BytesIcon::new(&icon)).as_ref());
            }
            if self.pages.page_position(&page) != place {
                self.pages.reorder_page(&page, place);
            }
            if tab.selected {
                self.pages.set_selected_page(&page);
            }
            shown.push(Shown {
                page,
                session: tab.id,
                picture,
            });
        }
        for Shown { page, .. } in before {
            self.pages.close_page(&page);
        }
        self.shown.replace(shown);
        self.updates.set(false);
        self.tabs.set_visible(settings.show_tab_bar);
        self.space.set_visible(!settings.show_tab_bar);
        self.keep.set_active(settings.keep_open);
    }

    /// Shows whether an AI agent may use Kudari.
    pub fn show_agents(&self, access: bool) {
        self.agents.set_visible(access);
    }

    /// Takes the menu for new sessions as it is now. Its button knows no way to ask for one.
    pub fn set_sessions(&self, menu: Value) {
        if *self.session_menu.borrow() != menu {
            self.sessions.set_popover(Some(&self.menus.popover(&menu, None)));
            self.session_menu.replace(menu);
        }
    }

    pub fn open_menu(&self) {
        self.main.popup();
    }

    /// Opens the menu of the tab in front, as from the keyboard.
    pub fn open_tab_menu(&self, session: SessionId, menu: &Value) {
        let tab = find(self.tabs.upcast_ref(), &|widget| {
            widget.css_name() == TAB && widget.state_flags().contains(gtk::StateFlags::SELECTED)
        });
        let place = tab.and_then(|tab| tab.compute_bounds(&self.widget));
        let place = place.map_or_default(|place| (place.x().into(), place.y().into()));
        self.menus.open(menu, Some(session), &self.widget, place);
    }

    fn session(&self, page: &adw::TabPage) -> Option<SessionId> {
        let shown = self.shown.borrow();
        shown
            .iter()
            .find(|known| known.page == *page)
            .map(|known| known.session)
    }

    /// The tab that the user dragged to `place`, and the place of the tab that it goes before; none
    /// for the end.
    fn moved(&self, page: &adw::TabPage, place: i32) -> Option<(SessionId, Option<usize>)> {
        let shown = self.shown.borrow();
        let from = shown.iter().position(|known| known.page == *page)?;
        let target = target(from, usize::try_from(place).ok()?, shown.len());
        Some((shown.get(from)?.session, target))
    }

    /// The session of the widget of a tab. Without its page, as in another version of the toolkit, it
    /// is the one in front, where a click brought it.
    fn session_of(&self, tab: &gtk::Widget) -> Option<SessionId> {
        let page = tab.find_property("page").map(|_| tab.property_value("page"));
        let page = page.and_then(|page| page.get::<adw::TabPage>().ok());
        self.session(&page.or_else(|| self.pages.selected_page())?)
    }

    /// What is under a point of the bar.
    fn under(&self, x: f64, y: f64) -> Under {
        let mut widget = self.widget.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(found) = widget {
            if found.is::<gtk::Button>() || found.is::<gtk::MenuButton>() || found.is::<gtk::Popover>() {
                return Under::Button;
            }
            if found.css_name() == TAB {
                return self.session_of(&found).map_or(Under::Button, Under::Tab);
            }
            widget = found.parent().filter(|_| found != self.widget);
        }
        Under::Nothing
    }
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Under {
    Tab(SessionId),
    Button,
    Nothing,
}

/// The place that [`App::drop_tab`] wants for a tab that went from one place to another: that of
/// the tab after it, as counted before.
fn target(from: usize, to: usize, count: usize) -> Option<usize> {
    let target = if to > from { to + 1 } else { to };
    (target < count).then_some(target)
}

fn act(kudari: &Weak<Kudari>, then: impl FnOnce(&Rc<Kudari>)) {
    if let Some(kudari) = kudari.upgrade() {
        then(&kudari);
    }
}

/// The first widget in `widget` for which `is_it` holds.
fn find(widget: &gtk::Widget, is_it: &impl Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if is_it(widget) {
        return Some(widget.clone());
    }
    children(widget).find_map(|child| find(&child, is_it))
}

fn children(widget: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> + use<> {
    std::iter::successors(widget.first_child(), WidgetExt::next_sibling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_tab_goes_before_the_one_that_follows_it() {
        assert_eq!(target(2, 0, 3), Some(0));
        assert_eq!(target(0, 1, 3), Some(2));
        assert_eq!(target(0, 2, 3), None, "to the end");
        assert_eq!(target(1, 1, 3), Some(1));
    }
}
