// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the dialogs of the core with the controls of COSMIC.

use cosmic::app::Task;
use cosmic::iced::{Color, Length};
use cosmic::widget::color_picker::{ColorPickerModel, ColorPickerUpdate};
use cosmic::widget::{self, button, text_input};
use cosmic::{Element, theme};
use kudari_core::colors;
use kudari_core::dialogs::{Dialog, MOST_LINES};
use kudari_core::i18n::tr;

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
    let Dialog::TabColor(_, color) = dialog else {
        return None;
    };
    let accent = theme::active().cosmic().accent_color().into();
    let color = colors::parse_color(color).map(|rgb| Color::from_rgb8(rgb.r, rgb.g, rgb.b));
    Some(ColorPickerModel::new("Hex", "RGB", Some(accent), color))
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

/// Takes the color that the picker has, once the user accepts it: the picker then lists it as used.
pub fn picked(dialog: &mut Dialog, picker: &mut ColorPickerModel) {
    let _: Task<Message> = picker.update(ColorPickerUpdate::AppliedColor);
    if let (Dialog::TabColor(_, color), Some(chosen)) = (dialog, picker.get_applied_color()) {
        *color = hex(chosen);
    }
}

/// Shows the dialog in a window of the `height`.
pub fn view<'a>(dialog: &'a Dialog, picker: Option<&'a ColorPickerModel>, height: f32) -> Element<'a, Message> {
    let mut view = widget::dialog().title(dialog.title());
    let text = dialog.text();
    if !text.is_empty() {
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
                /// What the dialog has beside the area with the shades.
                const REST: f32 = 332.0;
                let copy = tr("@action:inmenu", "Copy");
                let colors = picker
                    .builder(Message::Color)
                    .width(Length::Fixed(300.0))
                    .height(Length::Fixed((height - REST).clamp(32.0, 160.0)))
                    .build(String::new(), copy.clone(), copy);
                view = view.control(colors).width(Length::Fixed(360.0));
            }
        }
        Dialog::Question(_) | Dialog::About => {}
    }
    if let Some((text, ends)) = dialog.accept() {
        let accept = if ends {
            button::destructive(text)
        } else {
            button::suggested(text)
        };
        view = view.primary_action(accept.on_press(Message::Answer(true)));
    }
    view.secondary_action(button::standard(dialog.cancel()).on_press(Message::Answer(false)))
        .into()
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
