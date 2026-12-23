// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the dialogs of the core with the controls of GNOME.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use kudari_core::colors::parse_color;
use kudari_core::dialogs::{Dialog, MOST_LINES, Welcome, import_switch};
use kudari_core::i18n::tr;
use kudari_core::preferences::TOGGLE;
use kudari_core::{menus, shortcuts};

use crate::keys;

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
pub fn show(
    dialog: &Dialog,
    window: &(impl IsA<gtk::Window> + IsA<gtk::Widget>),
    then: impl Fn(Option<Dialog>) + 'static,
) -> Shown {
    let then: Answered = Rc::new(then);
    match dialog {
        Dialog::TabColor(session, color) => Shown::Colors(ask_color(dialog, window, *session, color, then)),
        Dialog::About => Shown::Dialog(tell_about(window, then)),
        _ => Shown::Dialog(ask(dialog, window, then)),
    }
}

fn ask(dialog: &Dialog, window: &(impl IsA<gtk::Window> + IsA<gtk::Widget>), then: Answered) -> adw::Dialog {
    let alert = adw::AlertDialog::new(Some(&dialog.title()), None);
    let text = dialog.text();
    if !text.is_empty() {
        alert.set_body(&text);
    }
    alert.add_response(CANCEL, &dialog.cancel());
    alert.set_close_response(CANCEL);
    if let Some((text, ends)) = dialog.accept() {
        alert.add_response(CONFIRM, &text);
        let look = match (ends, dialog.takes_return()) {
            (true, _) => adw::ResponseAppearance::Destructive,
            (false, true) => adw::ResponseAppearance::Suggested,
            (false, false) => adw::ResponseAppearance::Default,
        };
        alert.set_response_appearance(CONFIRM, look);
    }
    let usual = if dialog.takes_return() { CONFIRM } else { CANCEL };
    alert.set_default_response(Some(usual));
    if !dialog.takes_return() {
        // The toolkit gives the keyboard to the button that accepts, whatever the usual one is, each
        // time that the dialog shows.
        let cancel = dialog.cancel();
        alert.connect_map(move |alert| {
            if let Some(button) = button(alert.upcast_ref(), &cancel) {
                button.grab_focus();
            }
        });
    }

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
        Dialog::Welcome(welcome) => {
            let welcome = Rc::new(RefCell::new(welcome));
            if let Some(choices) = choices(&alert, &welcome) {
                alert.set_extra_child(Some(&choices));
            }
            Box::new(move || Dialog::Welcome(welcome.borrow().clone()))
        }
        dialog => Box::new(move || dialog.clone()),
    };
    alert.connect_response(None, move |_, response| then((response == CONFIRM).then(&taken)));
    alert.present(Some(window));
    alert.upcast()
}

/// The button with this text in a widget, or in those within it.
fn button(widget: &gtk::Widget, text: &str) -> Option<gtk::Widget> {
    let found = widget.downcast_ref::<gtk::Button>();
    if found.is_some_and(|button| button.label().is_some_and(|label| label == text)) {
        return Some(widget.clone());
    }
    std::iter::successors(widget.first_child(), WidgetExt::next_sibling).find_map(|child| button(&child, text))
}

/// What the first start lets the user choose, if there is anything.
fn choices(alert: &adw::AlertDialog, welcome: &Rc<RefCell<Welcome>>) -> Option<gtk::ListBox> {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    if let Some(row) = shortcut(alert, welcome) {
        list.append(&row);
    }
    let switch = |(title, text): (String, String), on: Option<bool>, set: fn(&mut Welcome, bool)| {
        let Some(on) = on else {
            return;
        };
        let row = adw::SwitchRow::builder().title(title).subtitle(text).active(on).build();
        row.connect_active_notify(glib::clone!(
            #[strong]
            welcome,
            move |row| set(&mut welcome.borrow_mut(), row.is_active())
        ));
        list.append(&row);
    };
    let Welcome {
        extension,
        autostart,
        import,
        ..
    } = *welcome.borrow();
    let title = tr("@option:check", "Start Kudari when you log in");
    switch((title, String::new()), autostart, |welcome, on| {
        welcome.autostart = Some(on);
    });
    let title = tr("@option:check", "Turn on Kudari's extension");
    switch((title, String::new()), extension, |welcome, on| {
        welcome.extension = Some(on);
    });
    // The longest one last, should the user have to scroll.
    switch(import_switch(), import, |welcome, on| welcome.import = Some(on));
    list.first_child().is_some().then_some(list)
}

/// The shortcut for the window, where Kudari can choose one: a click, and the next keys become it.
fn shortcut(alert: &adw::AlertDialog, welcome: &Rc<RefCell<Welcome>>) -> Option<adw::ActionRow> {
    let (keys, refused) = {
        let welcome = welcome.borrow();
        (welcome.shortcut.clone()?, welcome.refused.clone())
    };
    let label = gtk::Label::builder().label(keys).css_classes(["dimmed"]).build();
    let row = adw::ActionRow::builder()
        .title(menus::action_text(TOGGLE).unwrap_or_default())
        .subtitle(refused.unwrap_or_default())
        .activatable(true)
        .build();
    row.add_suffix(&label);
    let show = move |welcome: &Welcome| {
        let text = if welcome.records {
            tr("@action:button", "Press a shortcut…")
        } else {
            welcome.shortcut.clone().unwrap_or_default()
        };
        label.set_text(&text);
        label.set_css_classes(&[if welcome.records { "accent" } else { "dimmed" }]);
    };
    row.connect_activated(glib::clone!(
        #[strong]
        welcome,
        #[strong]
        show,
        move |_| {
            let mut welcome = welcome.borrow_mut();
            welcome.records = !welcome.records;
            show(&welcome);
        }
    ));
    // Before the controls, as the shortcut may be one of theirs.
    let pressed = gtk::EventControllerKey::new();
    pressed.set_propagation_phase(gtk::PropagationPhase::Capture);
    pressed.connect_key_pressed(glib::clone!(
        #[strong]
        welcome,
        move |_, key, _, held| {
            let mut welcome = welcome.borrow_mut();
            if !welcome.records {
                return glib::Propagation::Proceed;
            }
            if let Some(sequence) = shortcuts::sequence(keys::modifiers(held), keys::key(key).0) {
                welcome.recorded(sequence);
                show(&welcome);
            }
            glib::Propagation::Stop
        }
    ));
    alert.add_controller(pressed);
    Some(row)
}

fn tell_about(window: &(impl IsA<gtk::Window> + IsA<gtk::Widget>), then: Answered) -> adw::Dialog {
    let about = adw::AboutDialog::builder()
        .application_name("Kudari")
        .application_icon(crate::ID)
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
    window: &(impl IsA<gtk::Window> + IsA<gtk::Widget>),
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
