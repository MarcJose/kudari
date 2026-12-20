// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search bar between the terminals and the tabs.

use accesskit::{Invalid, NodeId, Role};
use cosmic::app::Task;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::text_input::StyleSheet;
use cosmic::widget::tooltip::{Position, tooltip};
use cosmic::widget::{self, button, icon, text_input};
use cosmic::{Element, theme};
use kudari_core::finder::{Finder, Switch};
use kudari_core::i18n::tr;
use kudari_core::surface::Way;

use crate::bar::ground;
use crate::reader::Scene;
use crate::window::Message;

fn field() -> widget::Id {
    widget::Id::new("search-field")
}

/// Gives the field the keyboard, with its text selected.
pub fn focus() -> Task<Message> {
    Task::batch([text_input::focus(field()), text_input::select_all(field())])
}

/// The field with its frame in the color of errors. COSMIC draws none around a field for searches.
fn failed() -> theme::TextInput {
    const SEARCH: theme::TextInput = theme::TextInput::Search;
    theme::TextInput::Custom {
        active: Box::new(|theme| theme.active(&SEARCH)),
        error: Box::new(|theme| text_input::Appearance {
            border_color: theme.cosmic().destructive_color().into(),
            ..theme.focused(&SEARCH)
        }),
        hovered: Box::new(|theme| theme.hovered(&SEARCH)),
        focused: Box::new(|theme| theme.focused(&SEARCH)),
        disabled: Box::new(|theme| theme.disabled(&SEARCH)),
    }
}

pub fn view(finder: &Finder) -> Element<'_, Message> {
    let mut input = text_input::search_input(tr("@info:placeholder", "Find…"), finder.text.as_str())
        .id(field())
        .width(Length::Fill)
        .on_focus(Message::Searching(true))
        .on_input(Message::SearchText)
        .on_submit(|_| Message::Submit);
    if finder.failed {
        input = input.error("").style(failed());
    }
    let hint = |content: Element<'static, Message>, text: String| -> Element<'static, Message> {
        tooltip(content, widget::text(text), Position::Top).into()
    };
    // COSMIC has no pictures for these.
    let switch = |id: &'static str, sign: &'static str, switch: Switch, text: String| {
        let sign = widget::text::body(sign).width(Length::Fixed(20.0)).center();
        let button = button::custom(sign)
            .id(widget::Id::new(id))
            .class(theme::Button::Icon)
            .padding([6, 8])
            .selected(finder.is_on(switch));
        hint(button.on_press(Message::Switch(switch)).into(), text)
    };
    let press = |id: &'static str, name: &'static str, message: Message, text: String| {
        let button = button::icon(icon::from_name(name)).id(widget::Id::new(id));
        hint(button.on_press(message).into(), text)
    };
    let row = widget::row::with_children(vec![
        input.into(),
        switch("search-case", "Aa", Switch::Case, tr("@option:check", "Match Case")),
        switch(
            "search-expression",
            ".*",
            Switch::Expression,
            tr("@option:check", "Regular Expression"),
        ),
        switch(
            "search-highlight",
            "ab",
            Switch::Highlight,
            tr("@option:check", "Highlight All Matches"),
        ),
        press(
            "search-previous",
            "go-up-symbolic",
            Message::Find(Way::Backwards),
            tr("@info:tooltip", "Find Previous"),
        ),
        press(
            "search-next",
            "go-down-symbolic",
            Message::Find(Way::Forwards),
            tr("@info:tooltip", "Find Next"),
        ),
        press(
            "search-close",
            "window-close-symbolic",
            Message::CloseSearch,
            tr("@info:tooltip", "Close Search"),
        ),
    ])
    .align_y(Alignment::Center)
    .padding([4, 8])
    .spacing(theme::spacing().space_xxxs);
    widget::container(row).width(Length::Fill).class(ground(0.0)).into()
}

/// What screen readers know of the bar.
pub fn scene(scene: &mut Scene, finder: &Finder) -> NodeId {
    let label = tr("@label", "Find in the terminal");
    let field = scene.field("search-field", Role::SearchInput, label, &finder.text);
    scene.write(field, Message::SearchText);
    if finder.failed {
        scene.with(field, |node| node.set_invalid(Invalid::True));
    }
    let mut parts = vec![field];
    for (name, switch, text) in [
        ("search-case", Switch::Case, tr("@option:check", "Match Case")),
        (
            "search-expression",
            Switch::Expression,
            tr("@option:check", "Regular Expression"),
        ),
        (
            "search-highlight",
            Switch::Highlight,
            tr("@option:check", "Highlight All Matches"),
        ),
    ] {
        parts.push(scene.switch(name, text, finder.is_on(switch), Message::Switch(switch)));
    }
    for (name, message, text) in [
        (
            "search-previous",
            Message::Find(Way::Backwards),
            tr("@info:tooltip", "Find Previous"),
        ),
        (
            "search-next",
            Message::Find(Way::Forwards),
            tr("@info:tooltip", "Find Next"),
        ),
        (
            "search-close",
            Message::CloseSearch,
            tr("@info:tooltip", "Close Search"),
        ),
    ] {
        parts.push(scene.button(name, text, message));
    }
    let bar = scene.add("search", Role::Search, "");
    scene.group(bar, parts)
}
