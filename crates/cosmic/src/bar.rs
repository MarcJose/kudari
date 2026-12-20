// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The bar below the terminals: new tabs, the tabs, and the buttons of the window.

use std::fmt::Write;
use std::time::{Duration, Instant};

use accesskit::{HasPopup, NodeId, Role};
use cosmic::iced::mouse::ScrollDelta;
use cosmic::iced::{Alignment, Length, Point};
use cosmic::widget::segmented_button::{Entity, InsertPosition, ReorderEvent, SingleSelectModel};
use cosmic::widget::tooltip::{Position, tooltip};
use cosmic::widget::{self, Id, button, icon};
use cosmic::{Element, theme};
use kudari_core::app::Tab;
use kudari_core::colors;
use kudari_core::i18n::tr;
use kudari_core::runner::Runner;
use kudari_core::sessions::SessionId;

use crate::menu::Clicks;
use crate::reader::Scene;
use crate::services::Cosmic;
use crate::window::Message;

/// The longest time between the clicks of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// What a drag of a tab carries. Other programs take nothing of it.
const TAB: &str = "application/x-kudari-tab";

/// An open eye, which the theme of COSMIC lacks: its only one is crossed out.
const EYE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 8c1.6-3 4-4.5 7-4.5S13.4 5 15 8c-1.6 3-4 4.5-7 4.5S2.6 11 1 8z" fill="none" stroke="#000" stroke-width="1.5"/><circle cx="8" cy="8" r="2.25" fill="#000"/></svg>"##;

/// The radius of the lower corners of the window: those of the theme, or none at the edges of the
/// screen.
pub fn radius(fullscreen: bool) -> f32 {
    let [_, _, lower, _] = theme::active().cosmic().corner_radii.radius_s;
    if fullscreen { 0.0 } else { lower }
}

/// The background of the theme, in one piece with the terminals above: the one of the toolkit is
/// round there as well.
pub fn ground(radius: f32) -> theme::Container<'static> {
    theme::Container::custom(move |theme| {
        let mut style = theme::Container::background(theme.cosmic(), theme.transparent);
        style.border.radius = [0.0, 0.0, radius, radius].into();
        style
    })
}

/// The menus that open at a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Window,
    Sessions,
}

#[derive(Default)]
pub struct Bar {
    tabs: SingleSelectModel,
    /// The tabs as they show.
    shown: Vec<(Entity, Tab)>,
    /// The tab of the last click.
    clicked: Option<(SessionId, Instant)>,
    /// The tab of a double click, until the button goes up. The dialog for the name would keep
    /// that from the tabs, which then took the next motion for a drag.
    renames: Option<SessionId>,
    /// What the touchpad scrolled and no tab yet.
    rest: f32,
}

impl Bar {
    /// Shows the tabs as the app has them now.
    pub fn update(&mut self, runner: &mut Runner<Cosmic>) {
        let tabs = runner.model().tabs;
        let activity = runner.settings().tab_activity_color.clone();
        let mut before = std::mem::take(&mut self.shown);
        for (place, tab) in tabs.into_iter().enumerate() {
            let known = before.iter().position(|(_, known)| known.id == tab.id);
            let entity = match known.map(|known| before.swap_remove(known)) {
                Some((entity, _)) => entity,
                None => self.tabs.insert().id(),
            };
            self.tabs.text_set(entity, tab.title.clone());
            self.tabs.closable_set(entity, tab.closable);
            match mark(&tab, &activity) {
                Some(picture) => {
                    let picture = icon::from_svg_bytes(picture.into_bytes()).symbolic(tab_is_plain(&tab));
                    self.tabs.icon_set(entity, icon::icon(picture).size(16));
                }
                None => {
                    self.tabs.icon_remove(entity);
                }
            }
            self.tabs.position_set(entity, u16::try_from(place).unwrap_or(u16::MAX));
            if tab.selected {
                self.tabs.activate(entity);
            }
            self.shown.push((entity, tab));
        }
        for (entity, _) in before {
            self.tabs.remove(entity);
        }
    }

    pub fn tab(&self, entity: Entity) -> Option<SessionId> {
        let (_, tab) = self.shown.iter().find(|(known, _)| *known == entity)?;
        Some(tab.id)
    }

    /// A tab was clicked. For the second time in a row, that renames it.
    pub fn clicked(&mut self, session: SessionId, now: Instant) {
        let before = self.clicked.replace((session, now));
        let again = before.is_some_and(|(known, then)| known == session && now - then < DOUBLE_CLICK);
        if again {
            self.clicked = None;
        }
        self.renames = again.then_some(session);
    }

    /// The button went up. Gives the tab to rename after a double click.
    pub fn released(&mut self) -> Option<SessionId> {
        self.renames.take()
    }

    /// The tab that a drag moved, and the place of the tab that it goes before; none for the end.
    pub fn moved(&self, event: ReorderEvent) -> Option<(SessionId, Option<usize>)> {
        let target = self.shown.iter().position(|(known, _)| *known == event.target)?;
        let place = match event.position {
            InsertPosition::Before => target,
            InsertPosition::After => target + 1,
        };
        Some((
            self.tab(event.dragged)?,
            Some(place).filter(|place| *place < self.shown.len()),
        ))
    }

    /// How many tabs the wheel goes on, or back where that is negative.
    pub fn scrolled(&mut self, delta: ScrollDelta) -> i32 {
        /// What a touchpad scrolls for a tab.
        const STEP: f32 = 40.0;
        let notches = match delta {
            ScrollDelta::Lines { y, .. } => y,
            ScrollDelta::Pixels { y, .. } => y / STEP,
        };
        self.rest -= notches;
        let whole = self.rest.trunc();
        self.rest -= whole;
        whole as i32
    }

    pub fn view(&self, runner: &Runner<Cosmic>, open: Option<Which>, agents: bool) -> Element<'_, Message> {
        let settings = runner.settings();
        let round = |id: &'static str, name: &'static str| {
            let button = button::icon(icon::from_name(name)).id(Id::new(id));
            button.extra_small().padding(8)
        };
        let menu = |id: &'static str, name: &'static str, which: Which, text: String| {
            let button = button::custom(icon::from_name(name).size(16).icon())
                .id(Id::new(id))
                .class(theme::Button::Icon)
                .padding(8)
                .selected(open == Some(which))
                .on_press_with_rectangle(move |_, bounds| {
                    Message::OpenMenu(which, Point::new(bounds.x, bounds.y + bounds.height))
                });
            hint(button, text)
        };
        let action = |name: &'static str| Message::Action(name);
        let add = round("bar-new", "list-add-symbolic").on_press(action("new-session"));
        let mut parts = vec![
            hint(add, tr("@action", "New Session")),
            menu(
                "bar-sessions",
                "pan-down-symbolic",
                Which::Sessions,
                tr("@title:menu", "New Session With"),
            ),
        ];
        if settings.show_tab_bar {
            parts.push(widget::container(self.tabs()).id(Id::new("bar-tabs")).into());
        }
        let space = widget::space::horizontal().width(Length::Fill).height(Length::Fill);
        parts.push(
            widget::mouse_area(space)
                .on_double_click(action("new-session"))
                .on_right_release(Message::Sessions)
                .into(),
        );
        if agents {
            let eye = icon::from_svg_bytes(EYE).symbolic(true);
            let eye = button::icon(eye)
                .id(Id::new("bar-agents"))
                .extra_small()
                .padding(8)
                .on_press(Message::Revoke);
            parts.push(hint(eye, agents_hint()));
        }
        let keeps = settings.keep_open;
        let pin = round("bar-keep", "pin-symbolic")
            .selected(keeps)
            .on_press(Message::KeepOpen(!keeps));
        parts.extend([
            hint(pin, keep_hint()),
            menu(
                "bar-menu",
                "open-menu-symbolic",
                Which::Window,
                tr("@info:tooltip", "Open Menu"),
            ),
            hint(
                round("bar-quit", "window-close-symbolic").on_press(action("file_quit")),
                quit_hint(),
            ),
        ]);
        let row = widget::row::with_children(parts)
            .align_y(Alignment::Center)
            .height(Length::Fixed(40.0))
            .padding([0, 4])
            .spacing(theme::spacing().space_xxxs);
        let bar = widget::container(row)
            .width(Length::Fill)
            .class(ground(radius(runner.app().fullscreen())));
        Clicks(bar.into()).into()
    }

    /// What screen readers know of the bar.
    pub fn scene(&self, scene: &mut Scene, runner: &Runner<Cosmic>, agents: bool) -> NodeId {
        let menu = |scene: &mut Scene, name: &'static str, which: Which, text: String| {
            let button = scene.button(name, text, Message::OpenMenuAt(which));
            scene.with(button, |node| node.set_has_popup(HasPopup::Menu))
        };
        let mut parts = vec![
            scene.button("bar-new", tr("@action", "New Session"), Message::Action("new-session")),
            menu(
                scene,
                "bar-sessions",
                Which::Sessions,
                tr("@title:menu", "New Session With"),
            ),
        ];
        if runner.settings().show_tab_bar {
            let tabs = self.shown.iter().map(|(entity, tab)| {
                let node = scene.add(format!("tab-{}", tab.id), Role::Tab, tab.title.clone());
                scene.with(node, |node| node.set_selected(tab.selected));
                scene.press(node, Message::Raise(*entity))
            });
            let tabs = tabs.collect();
            let list = scene.add("bar-tabs", Role::TabList, "");
            parts.push(scene.group(list, tabs));
        }
        if agents {
            parts.push(scene.button("bar-agents", agents_hint(), Message::Revoke));
        }
        let keeps = runner.settings().keep_open;
        parts.extend([
            scene.switch("bar-keep", keep_hint(), keeps, Message::KeepOpen(!keeps)),
            menu(scene, "bar-menu", Which::Window, tr("@info:tooltip", "Open Menu")),
            scene.button("bar-quit", quit_hint(), Message::Action("file_quit")),
        ]);
        let bar = scene.add("bar", Role::Toolbar, "");
        scene.group(bar, parts)
    }

    fn tabs(&self) -> Element<'_, Message> {
        widget::tab_bar::horizontal(&self.tabs)
            .button_height(32)
            .button_spacing(theme::spacing().space_xxs)
            .width(Length::Shrink)
            .on_activate(Message::Select)
            .on_close(Message::Close)
            .on_middle_press(Message::Close)
            .enable_tab_drag(TAB.to_owned())
            .on_reorder(Message::Move)
            .into()
    }
}

fn hint<'a>(content: impl Into<Element<'a, Message>>, text: String) -> Element<'a, Message> {
    tooltip(content, widget::text(text), Position::Top).into()
}

fn agents_hint() -> String {
    tr(
        "@info:tooltip",
        "An AI agent has access to your terminals. Click to end its access.",
    )
}

fn keep_hint() -> String {
    tr("@info:tooltip", "Keep open when the focus moves elsewhere")
}

fn quit_hint() -> String {
    tr("@info:tooltip Quits the application", "Quit")
}

/// Without a color, the picture of a tab has that of its text.
fn tab_is_plain(tab: &Tab) -> bool {
    tab.color.is_empty() && !tab.activity
}

/// The picture before the title of a tab: a stripe in the color that the user gave it, a lock
/// where it does not close, and a dot for output that nobody saw yet.
fn mark(tab: &Tab, activity: &str) -> Option<String> {
    // The names come from the settings, so only what is a color gets into the picture.
    let color = |name: &str| colors::parse_color(name).map(|rgb| format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b));
    let mut parts = String::new();
    let stripe = color(&tab.color);
    if let Some(stripe) = &stripe {
        let _ = write!(
            parts,
            r#"<rect x="0" y="1" width="3" height="14" rx="1.5" fill="{stripe}"/>"#
        );
    }
    if !tab.closable {
        let ink = if tab_is_plain(tab) {
            "#000000".to_owned()
        } else {
            let on: cosmic::iced::Color = theme::active().cosmic().on_bg_color().into();
            crate::services::hex(on)
        };
        let _ = write!(
            parts,
            r#"<path d="M7 7V5a2.5 2.5 0 0 1 5 0v2" fill="none" stroke="{ink}" stroke-width="1.5"/><rect x="5.5" y="7" width="8" height="6" rx="1" fill="{ink}"/>"#
        );
    }
    if tab.activity {
        let dot = color(activity).unwrap_or_else(|| {
            let accent: cosmic::iced::Color = theme::active().cosmic().accent_color().into();
            crate::services::hex(accent)
        });
        let (x, y, radius) = if tab.closable { (9.5, 8, 3) } else { (13.0, 3, 2) };
        let _ = write!(parts, r#"<circle cx="{x}" cy="{y}" r="{radius}" fill="{dot}"/>"#);
    }
    (!parts.is_empty()).then(|| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{parts}</svg>"#))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_round_only_below() {
        assert!(radius(false) > 0.0);
        assert!(radius(true) < f32::EPSILON, "at the edges of the screen");
        let theme::Container::Custom(style) = ground(8.0) else {
            panic!("a style of its own")
        };
        let corners: [f32; 4] = style(&theme::active()).border.radius.into();
        assert_eq!(corners, [0.0, 0.0, 8.0, 8.0]);
    }

    fn tab(id: SessionId) -> Tab {
        Tab {
            id,
            title: format!("Tab {id}"),
            selected: false,
            closable: true,
            color: String::new(),
            activity: false,
        }
    }

    fn bar(count: SessionId) -> Bar {
        let mut bar = Bar::default();
        for id in 0..count {
            let entity = bar.tabs.insert().text(format!("Tab {id}")).id();
            bar.shown.push((entity, tab(id)));
        }
        bar
    }

    #[test]
    fn two_quick_clicks_on_one_tab_rename_it() {
        let mut bar = bar(0);
        let now = Instant::now();
        let after = |millis| now + Duration::from_millis(millis);
        bar.clicked(1, now);
        assert_eq!(bar.renames, None);
        bar.clicked(2, after(100));
        assert_eq!(bar.renames, None, "another tab");
        bar.clicked(2, after(300));
        assert_eq!(bar.renames, Some(2));
        bar.clicked(2, after(400));
        assert_eq!(bar.renames, None, "the next one begins anew");
        bar.clicked(2, after(1000));
        assert_eq!(bar.renames, None, "too late");
    }

    #[test]
    fn a_dragged_tab_goes_before_or_after_another_one() {
        let bar = bar(3);
        let entity = |place: usize| bar.shown[place].0;
        let moved = |dragged, target, position| {
            bar.moved(ReorderEvent {
                dragged: entity(dragged),
                target: entity(target),
                position,
            })
        };
        assert_eq!(moved(2, 0, InsertPosition::Before), Some((2, Some(0))));
        assert_eq!(moved(0, 1, InsertPosition::After), Some((0, Some(2))));
        assert_eq!(moved(0, 2, InsertPosition::After), Some((0, None)), "to the end");
    }

    #[test]
    fn the_wheel_goes_on_by_whole_tabs() {
        let mut bar = bar(0);
        let lines = |y| ScrollDelta::Lines { x: 0.0, y };
        assert_eq!((bar.scrolled(lines(-1.0)), bar.scrolled(lines(2.0))), (1, -2));
        let pixels = |y| ScrollDelta::Pixels { x: 0.0, y };
        let steps: Vec<_> = (0..4).map(|_| bar.scrolled(pixels(-20.0))).collect();
        assert_eq!(steps, [0, 1, 0, 1]);
    }

    #[test]
    fn a_tab_shows_its_color_its_lock_and_its_output() {
        assert_eq!(mark(&tab(1), "#00ff00"), None);
        let colored = Tab {
            color: "#102030".into(),
            ..tab(1)
        };
        assert!(mark(&colored, "").unwrap().contains(r##"fill="#102030""##));
        let odd = Tab {
            color: r#"red"/><image href="file:///etc/passwd"#.into(),
            ..tab(1)
        };
        assert_eq!(mark(&odd, ""), None, "nothing but colors gets into the picture");
        let busy = Tab {
            activity: true,
            ..tab(1)
        };
        assert!(mark(&busy, "#00ff00").unwrap().contains("#00ff00"));
        let locked = Tab {
            closable: false,
            ..tab(1)
        };
        assert!(tab_is_plain(&locked) && mark(&locked, "").unwrap().contains("<path"));
    }
}
