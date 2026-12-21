// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the dialogs of the core with the controls of COSMIC.

use accesskit::{NodeId, Role};
use cosmic::app::Task;
use cosmic::iced::{Color, Length, Padding};
use cosmic::widget::color_picker::{ColorPickerModel, ColorPickerUpdate};
use cosmic::widget::{self, button, text_input};
use cosmic::{Element, theme};
use kudari_core::colors::parse_color;
use kudari_core::dialogs::{Dialog, MOST_LINES, Welcome, import_switch};
use kudari_core::i18n::tr;
use kudari_core::menus;
use kudari_core::preferences::TOGGLE;

use crate::reader::Scene;
use crate::services::hex;
use crate::window::Message;

/// The text field of a dialog, for the keyboard.
fn field() -> widget::Id {
    widget::Id::new("dialog-field")
}

/// Gives the field of the dialog the keyboard, with its text selected.
pub fn focus() -> Task<Message> {
    Task::batch([text_input::focus(field()), text_input::select_all(field())])
}

/// What the dialog needs beside what the core has of it.
pub fn picker(dialog: &Dialog) -> Option<ColorPickerModel> {
    match dialog {
        Dialog::TabColor(_, color) => Some(colors(color)),
        _ => None,
    }
}

pub fn parsed(color: &str) -> Option<Color> {
    parse_color(color).map(|rgb| Color::from_rgb8(rgb.r, rgb.g, rgb.b))
}

/// The colors to choose from, beginning with `color`.
pub fn colors(color: &str) -> ColorPickerModel {
    let accent = theme::active().cosmic().accent_color().into();
    ColorPickerModel::new("Hex", "RGB", Some(accent), parsed(color))
}

/// Changes the color of the picker as the user does.
pub fn color<M: 'static>(picker: Option<&mut ColorPickerModel>, update: ColorPickerUpdate) -> Task<M> {
    // With the end of each motion, it would list a color as used and grow out of the window.
    let finished = matches!(update, ColorPickerUpdate::ActionFinished);
    let picker = picker.filter(|_| !finished);
    picker.map_or_else(Task::none, |picker| picker.update(update))
}

/// The color that the picker has, once the user accepts it: the picker then lists it as used.
pub fn chosen(picker: &mut ColorPickerModel) -> Option<String> {
    let _: Task<Message> = picker.update(ColorPickerUpdate::AppliedColor);
    picker.get_applied_color().map(hex)
}

/// The width of a dialog with a [`palette`].
pub const PALETTE: f32 = 360.0;

/// The colors to choose from in a window of the `height`.
pub fn palette<M: Clone + 'static>(
    picker: &ColorPickerModel,
    height: f32,
    changed: fn(ColorPickerUpdate) -> M,
) -> Element<'_, M> {
    /// What the dialog has beside the area with the shades.
    const REST: f32 = 332.0;
    let copy = tr("@action:inmenu", "Copy");
    picker
        .builder(changed)
        .width(Length::Fixed(300.0))
        .height(Length::Fixed((height - REST).clamp(32.0, 160.0)))
        .build(String::new(), copy.clone(), copy)
        .into()
}

/// Takes what the user typed.
pub fn typed(dialog: &mut Dialog, text: String) {
    match dialog {
        Dialog::Rename(_, title) => *title = text,
        Dialog::History(_, lines) => {
            let digits: String = text.chars().filter(char::is_ascii_digit).collect();
            // Only too many digits are no number, beside none at all.
            let most = if digits.is_empty() { 0 } else { MOST_LINES };
            *lines = digits.parse().unwrap_or(most).min(MOST_LINES);
        }
        _ => {}
    }
}

/// Takes the color that the user accepts.
pub fn picked(dialog: &mut Dialog, picker: &mut ColorPickerModel) {
    if let (Dialog::TabColor(_, color), Some(chosen)) = (dialog, chosen(picker)) {
        *color = chosen;
    }
}

/// Shows the dialog in a window of the `height`.
pub fn view<'a>(dialog: &'a Dialog, picker: Option<&'a ColorPickerModel>, height: f32) -> Element<'a, Message> {
    let mut view = widget::dialog().title(dialog.title());
    let text = dialog.text();
    if !text.is_empty() && !matches!(dialog, Dialog::Welcome(_)) {
        view = view.body(text);
    }
    let input = |text: String| {
        text_input::text_input("", text)
            .id(field())
            .on_input(Message::Typed)
            .on_submit(|_| Message::Answer(true))
    };
    match dialog {
        Dialog::Rename(_, title) => view = view.control(input(title.clone())),
        Dialog::History(terminal, lines) => {
            view = view
                .control(input(lines.to_string()))
                .control(widget::text::caption(Dialog::memory(*terminal, *lines)));
        }
        Dialog::TabColor(..) => {
            if let Some(picker) = picker {
                let colors = palette(picker, height, Message::Color);
                view = view.control(colors).width(Length::Fixed(PALETTE));
            }
        }
        Dialog::Welcome(welcome) => {
            /// What the dialog has beside what scrolls: the title, the buttons and the room around them.
            const REST: f32 = 172.0;
            let space = theme::spacing();
            let all = widget::column::with_children(vec![widget::text::body(dialog.text()).into(), choices(welcome)]);
            let all = all
                .spacing(space.space_s)
                .padding(Padding::new(0.0).right(space.space_s));
            let shown = widget::container(widget::scrollable(all));
            view = view.control(shown.max_height((height - REST).max(80.0)));
        }
        Dialog::Question(_) | Dialog::About | Dialog::Agent { .. } => {}
    }
    // The colored button is the one that the key presses.
    let usual = dialog.takes_return();
    if let Some((text, ends)) = dialog.accept() {
        let accept = match (ends, usual) {
            (true, _) => button::destructive(text),
            (false, true) => button::suggested(text),
            (false, false) => button::standard(text),
        };
        view = view.primary_action(
            accept
                .id(widget::Id::new("dialog-accept"))
                .on_press(Message::Answer(true)),
        );
    }
    let cancel = if usual {
        button::standard(dialog.cancel())
    } else {
        button::suggested(dialog.cancel())
    };
    let cancel = cancel.id(widget::Id::new("dialog-cancel"));
    view.secondary_action(cancel.on_press(Message::Answer(false))).into()
}

/// What screen readers know of the dialog.
pub fn scene(scene: &mut Scene, dialog: &Dialog, picker: Option<&ColorPickerModel>) -> NodeId {
    let mut parts = Vec::new();
    let text = dialog.text();
    let text = (!text.is_empty()).then(|| scene.add("dialog-text", Role::Label, text));
    parts.extend(text);
    let mut input = |scene: &mut Scene, text: &str| {
        let field = scene.field("dialog-field", Role::TextInput, dialog.title(), text);
        parts.push(scene.write(field, Message::Typed));
    };
    match dialog {
        Dialog::Rename(_, title) => input(scene, title),
        Dialog::History(terminal, lines) => {
            input(scene, &lines.to_string());
            parts.push(scene.add("dialog-memory", Role::Label, Dialog::memory(*terminal, *lines)));
        }
        Dialog::TabColor(_, color) => {
            let color = picker.and_then(shown).unwrap_or_else(|| color.clone());
            let field = scene.field("dialog-color", Role::TextInput, dialog.title(), &color);
            parts.push(scene.write(field, |text| Message::Color(ColorPickerUpdate::Input(text))));
        }
        Dialog::Welcome(welcome) => {
            if let Some(shortcut) = &welcome.shortcut {
                let keys = if welcome.records {
                    tr("@action:button", "Press a shortcut…")
                } else {
                    shortcut.clone()
                };
                let title = menus::action_text(TOGGLE).unwrap_or_default();
                let button = scene.button("welcome-keys", format!("{title} {keys}"), Message::Record);
                if let Some(refused) = &welcome.refused {
                    scene.with(button, |node| node.set_description(refused.as_str()));
                }
                parts.push(button);
            }
            if let Some(autostart) = welcome.autostart {
                parts.push(scene.switch(
                    "welcome-autostart",
                    tr("@option:check", "Start Kudari when you log in"),
                    autostart,
                    Message::Autostart(!autostart),
                ));
            }
            if let Some(import) = welcome.import {
                let (title, text) = import_switch();
                let switch = scene.switch("welcome-import", title, import, Message::Import(!import));
                scene.with(switch, |node| node.set_description(text));
                parts.push(switch);
            }
        }
        Dialog::Question(_) | Dialog::About | Dialog::Agent { .. } => {}
    }
    parts.push(scene.button("dialog-cancel", dialog.cancel(), Message::Answer(false)));
    if let Some((text, _)) = dialog.accept() {
        parts.push(scene.button("dialog-accept", text, Message::Answer(true)));
    }
    let id = scene.add("dialog", Role::Dialog, dialog.title());
    scene.with(id, |node| {
        node.set_modal();
        if let Some(text) = text {
            node.set_described_by([text]);
        }
    });
    scene.focus(id);
    scene.group(id, parts)
}

/// The color that the picker has.
pub fn shown(picker: &ColorPickerModel) -> Option<String> {
    Some(hex(picker.get_applied_color()?))
}

/// What the first start lets the user choose.
fn choices(welcome: &Welcome) -> Element<'_, Message> {
    let mut choices = widget::settings::section();
    if let Some(shortcut) = &welcome.shortcut {
        let keys = if welcome.records {
            button::suggested(tr("@action:button", "Press a shortcut…"))
        } else {
            button::standard(shortcut.clone())
        };
        let title = menus::action_text(TOGGLE).unwrap_or_default();
        let mut row = widget::settings::item::builder(title);
        if let Some(refused) = &welcome.refused {
            row = row.description(refused.clone());
        }
        let keys = keys.id(widget::Id::new("welcome-keys"));
        choices = choices.add(row.control(keys.on_press(Message::Record)));
    }
    if let Some(autostart) = welcome.autostart {
        let row = widget::settings::item::builder(tr("@option:check", "Start Kudari when you log in"));
        choices = choices.add(row.toggler(autostart, Message::Autostart));
    }
    if let Some(import) = welcome.import {
        let (title, text) = import_switch();
        let row = widget::settings::item::builder(title).description(text);
        choices = choices.add(row.toggler(import, Message::Import));
    }
    choices.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_of_lines_takes_only_digits() {
        let typed = |text: &str| {
            let mut dialog = Dialog::History(1, 5);
            typed(&mut dialog, text.into());
            dialog
        };
        assert_eq!(typed("1 200x"), Dialog::History(1, 1200));
        assert_eq!(typed(""), Dialog::History(1, 0));
        assert_eq!(typed("99999999999999"), Dialog::History(1, MOST_LINES));
    }

    #[test]
    fn the_picker_starts_with_the_color_and_gives_the_chosen_one() {
        let mut dialog = Dialog::TabColor(1, "#102030".into());
        let mut colors = picker(&dialog).unwrap();
        picked(&mut dialog, &mut colors);
        assert_eq!(dialog, Dialog::TabColor(1, "#102030".into()));
        let _: Task<Message> = colors.update(ColorPickerUpdate::Input("#ff8000".into()));
        picked(&mut dialog, &mut colors);
        assert_eq!(dialog, Dialog::TabColor(1, "#ff8000".into()));
        assert!(picker(&Dialog::About).is_none());
    }
}
