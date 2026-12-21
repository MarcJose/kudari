// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the dialogs of the core with the controls of GNOME.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio};
use kudari_core::colors::parse_color;
use kudari_core::dialogs::{Dialog, MOST_LINES};
use kudari_core::i18n::tr;

/// The answer of a dialog that confirms.
pub const CONFIRM: &str = "confirm";
/// The one that leaves all as it is.
pub const CANCEL: &str = "cancel";

/// Hears the answer: the dialog with what the user put in, or nothing if they did not accept.
type Answered = Rc<dyn Fn(Option<Dialog>)>;

/// A dialog that shows.
pub enum Shown {
    Dialog(adw::Dialog),
    /// The one for a color is a window of GTK, which only stops asking.
    Colors(gio::Cancellable),
}

impl Shown {
    /// Takes the dialog away without an answer.
    pub fn close(self) {
        match self {
            Self::Dialog(dialog) => dialog.force_close(),
            Self::Colors(asks) => asks.cancel(),
        }
    }
}

/// Shows `dialog` above `window`. `then` hears the answer once.
pub fn show(dialog: &Dialog, window: &adw::ApplicationWindow, then: impl Fn(Option<Dialog>) + 'static) -> Shown {
    let then: Answered = Rc::new(then);
    match dialog {
        Dialog::TabColor(session, color) => Shown::Colors(ask_color(dialog, window, *session, color, then)),
        Dialog::About => Shown::Dialog(tell_about(window, then)),
        _ => Shown::Dialog(ask(dialog, window, then)),
    }
}

fn ask(dialog: &Dialog, window: &adw::ApplicationWindow, then: Answered) -> adw::Dialog {
    let alert = adw::AlertDialog::new(Some(&dialog.title()), None);
    let text = dialog.text();
    if !text.is_empty() {
        alert.set_body(&text);
    }
    alert.add_response(CANCEL, &dialog.cancel());
    alert.set_close_response(CANCEL);
    if let Some((text, ends)) = dialog.accept() {
        alert.add_response(CONFIRM, &text);
        let look = if ends {
            adw::ResponseAppearance::Destructive
        } else {
            adw::ResponseAppearance::Suggested
        };
        alert.set_response_appearance(CONFIRM, look);
    }
    let usual = if dialog.takes_return() { CONFIRM } else { CANCEL };
    alert.set_default_response(Some(usual));

    // What the dialog has once the user accepts.
    let taken: Box<dyn Fn() -> Dialog> = match dialog.clone() {
        Dialog::Rename(session, title) => {
            let field = gtk::Entry::builder().text(&title).activates_default(true).build();
            field.update_property(&[gtk::accessible::Property::Label(&dialog.title())]);
            alert.set_extra_child(Some(&field));
            alert.set_focus(Some(&field));
            Box::new(move || Dialog::Rename(session, field.text().into()))
        }
        Dialog::History(terminal, lines) => {
            let field = gtk::SpinButton::with_range(0.0, f64::from(MOST_LINES), 1000.0);
            field.set_value(f64::from(lines));
            field.set_numeric(true);
            field.set_activates_default(true);
            field.update_property(&[gtk::accessible::Property::Label(&text)]);
            let memory = gtk::Label::new(Some(&Dialog::memory(terminal, lines)));
            memory.add_css_class("dimmed");
            memory.add_css_class("caption");
            let below = memory.clone();
            field.connect_value_changed(move |field| {
                below.set_text(&Dialog::memory(terminal, field.value_as_int()));
            });
            let both = gtk::Box::new(gtk::Orientation::Vertical, 6);
            both.append(&field);
            both.append(&memory);
            alert.set_extra_child(Some(&both));
            alert.set_focus(Some(&field));
            Box::new(move || {
                // Also what the user typed last.
                field.update();
                Dialog::History(terminal, field.value_as_int())
            })
        }
        dialog => Box::new(move || dialog.clone()),
    };
    alert.connect_response(None, move |_, response| then((response == CONFIRM).then(&taken)));
    alert.present(Some(window));
    alert.upcast()
}

fn tell_about(window: &adw::ApplicationWindow, then: Answered) -> adw::Dialog {
    let about = adw::AboutDialog::builder()
        .application_name("Kudari")
        .application_icon("io.github.marcjose.kudari")
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("Marc Jose")
        .copyright("\u{a9} 2026 Marc Jose")
        .license_type(gtk::License::MitX11)
        .website("https://github.com/MarcJose/kudari")
        .issue_url("https://github.com/MarcJose/kudari/issues")
        .comments(tr("@info:credit", "Kudari started as a rewrite of Yakuake in Rust."))
        .build();
    for (who, what) in [
        (
            tr("@info:credit", "Eike Hein and the Yakuake developers"),
            tr("@info:credit", "Yakuake, the drop-down terminal Kudari grew out of"),
        ),
        (
            tr("@info:credit", "The Konsole developers"),
            tr("@info:credit", "Ideas for many terminal options"),
        ),
    ] {
        about.add_acknowledgement_section(Some(&what), &[&who]);
    }
    about.connect_closed(move |_| then(None));
    about.present(Some(window));
    about.upcast()
}

fn ask_color(
    dialog: &Dialog,
    window: &adw::ApplicationWindow,
    session: kudari_core::sessions::SessionId,
    color: &str,
    then: Answered,
) -> gio::Cancellable {
    let asks = gio::Cancellable::new();
    let colors = gtk::ColorDialog::builder()
        .title(dialog.title())
        .modal(true)
        .with_alpha(false)
        .build();
    colors.choose_rgba(Some(window), rgba(color).as_ref(), Some(&asks), move |chosen| {
        then(chosen.ok().map(|chosen| Dialog::TabColor(session, hex(chosen))));
    });
    asks
}

/// A color of the settings for GTK, or nothing for none.
pub fn rgba(color: &str) -> Option<gdk::RGBA> {
    let rgb = parse_color(color)?;
    let part = |part: u8| f32::from(part) / 255.0;
    Some(gdk::RGBA::new(part(rgb.r), part(rgb.g), part(rgb.b), 1.0))
}

/// A color of GTK for the settings.
pub fn hex(color: gdk::RGBA) -> String {
    let part = |part: f32| (part * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        part(color.red()),
        part(color.green()),
        part(color.blue())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_goes_to_gtk_and_back() {
        for color in ["#102030", "#ffffff", "#000000", "#ff8001"] {
            assert_eq!(rgba(color).map(hex).as_deref(), Some(color));
        }
        assert_eq!(rgba(""), None, "the tab has none yet");
    }
}
