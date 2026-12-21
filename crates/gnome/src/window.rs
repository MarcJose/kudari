// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window with the terminals, and what the app wants of it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib;
use kudari_core::app::{Confirm, Effect, Question};
use kudari_core::i18n::tr;
use kudari_core::runner::{Runner, listen};
use kudari_core::services;
use kudari_core::surface::Surface;

use crate::post::{self, Mail};
use crate::services::{BOARD, Gnome, copy, flush_settings};
use crate::terminals::{Terminals, View};

/// The answer of a dialog that confirms.
const CONFIRM: &str = "confirm";

/// Something that comes later, unless it is dropped before.
struct Later(Option<glib::SourceId>);

impl Later {
    fn new(wait: Duration, then: impl FnOnce() + 'static) -> Self {
        Self(Some(glib::timeout_add_local_once(wait, then)))
    }

    /// It came, so there is nothing left to take back.
    fn came(&mut self) {
        self.0 = None;
    }
}

impl Drop for Later {
    fn drop(&mut self) {
        if let Some(source) = self.0.take() {
            source.remove();
        }
    }
}

pub struct Kudari {
    app: adw::Application,
    window: adw::ApplicationWindow,
    view: View,
    terminals: Terminals,
    /// The next look at titles and monitors, and how often it comes.
    look: RefCell<Option<(Duration, Later)>>,
    /// When the terminals change by themselves, as for a cursor that blinks.
    tick: RefCell<Option<(Instant, Later)>>,
}

impl Kudari {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let mails = post::open();
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        let view = View::new();
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Kudari")
            .decorated(false)
            .content(&view)
            .build();
        window.add_css_class("kudari");
        let runner = Runner::new(Gnome::new(view.create_pango_context()));
        let kudari = Rc::new(Self {
            app: app.clone(),
            window,
            view,
            terminals: Rc::new(RefCell::new(Surface::new(runner))),
            look: RefCell::default(),
            tick: RefCell::default(),
        });
        kudari.connect(mails);
        kudari.terminals.borrow_mut().runner.start();
        kudari.react();
        kudari
    }

    fn connect(self: &Rc<Self>, mut mails: futures_channel::mpsc::UnboundedReceiver<Mail>) {
        let weak = Rc::downgrade(self);
        self.view.connect(self.terminals.clone(), move || {
            if let Some(kudari) = weak.upgrade() {
                kudari.react();
            }
        });
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |window| {
            if let Some(kudari) = weak.upgrade() {
                kudari.foreground(window.is_active());
            }
        });
        // As with the keys for it: the window goes, and Kudari stays.
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |window| {
            if let Some(kudari) = weak.upgrade().filter(|_| window.is_visible()) {
                kudari.toggle();
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(mail) = mails.recv().await {
                let Some(kudari) = weak.upgrade() else {
                    return;
                };
                kudari.read(mail);
                // Those that came together have one frame together.
                while let Ok(mail) = mails.try_recv() {
                    kudari.read(mail);
                }
                kudari.react();
            }
        });
    }

    /// Opens or closes the window.
    pub fn toggle(self: &Rc<Self>) {
        self.terminals.borrow_mut().runner.toggle_window();
        self.react();
    }

    fn read(&self, mail: Mail) {
        let mut terminals = self.terminals.borrow_mut();
        match mail {
            Mail::Terminal(event) => terminals.runner.event(event),
            Mail::HintFiles(terminal, files) => terminals.hint_files(terminal, files),
            Mail::Copy(target, text, html) => copy(target, &text, html.as_deref()),
            Mail::Paste(terminal, text) => terminals.runner.paste_text(terminal, text),
        }
    }

    /// The window got the keyboard or lost it.
    fn foreground(self: &Rc<Self>, active: bool) {
        {
            let mut terminals = self.terminals.borrow_mut();
            terminals.runner.front().focus.set(active);
            terminals.set_foreground(active);
            if !active {
                terminals.runner.focus_lost();
            }
        }
        self.react();
    }

    /// Does what the app left to the window, and shows what changed.
    fn react(self: &Rc<Self>) {
        loop {
            let effects = {
                let mut terminals = self.terminals.borrow_mut();
                let effects = terminals.runner.front().effects.take();
                if effects.is_empty() {
                    break;
                }
                let left = effects.into_iter().filter_map(|effect| terminals.show(effect));
                left.collect::<Vec<_>>()
            };
            for effect in effects {
                self.effect(effect);
            }
        }
        self.view.refresh();
        self.wind();
    }

    fn effect(self: &Rc<Self>, effect: Effect) {
        match effect {
            Effect::WindowVisible(true) => {
                self.place();
                self.window.present();
                self.terminals.borrow_mut().runner.after_show();
            }
            Effect::WindowVisible(false) => self.window.set_visible(false),
            Effect::PublishSettings | Effect::UpdateWorkArea => self.place(),
            Effect::Fullscreen(fullscreen) => self.window.set_fullscreened(fullscreen),
            Effect::Refocus => self.window.present(),
            Effect::Ask(question) => self.ask(question),
            Effect::Quit => {
                flush_settings();
                self.app.quit();
            }
            // The tabs, the menus, the settings, notifications and the rest of the desktop are not
            // here yet, and the terminals did their part.
            _ => {}
        }
    }

    /// Gives the window the size that the settings name.
    fn place(&self) {
        let terminals = self.terminals.borrow();
        let settings = terminals.runner.settings();
        let area = services::work_area(terminals.runner.front(), settings.screen);
        let (width, height) = (settings.width, settings.height);
        drop(terminals);
        if area.width > 0 && area.height > 0 {
            let part = |side: i32, percent: i32| (i64::from(side) * i64::from(percent) / 100).max(1) as i32;
            self.window
                .set_default_size(part(area.width, width), part(area.height, height));
        }
    }

    fn ask(self: &Rc<Self>, question: Question) {
        let (text, look) = match question.confirm {
            Confirm::Quit => (tr("@action:button", "Quit"), adw::ResponseAppearance::Destructive),
            Confirm::Close => (tr("@action:button", "Close"), adw::ResponseAppearance::Destructive),
            Confirm::Continue => (tr("@action:button", "Continue"), adw::ResponseAppearance::Suggested),
        };
        let dialog = adw::AlertDialog::new(Some(&question.title), Some(&question.plain_text()));
        dialog.add_response("cancel", &tr("@action:button", "Cancel"));
        dialog.add_response(CONFIRM, &text);
        dialog.set_response_appearance(CONFIRM, look);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some(CONFIRM));
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            if let Some(kudari) = weak.upgrade() {
                let confirmed = response == CONFIRM;
                kudari.terminals.borrow_mut().runner.answer(question.id, confirmed);
                kudari.react();
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Sets the clocks for what comes by itself.
    fn wind(self: &Rc<Self>) {
        let (interval, due) = {
            let terminals = self.terminals.borrow();
            let due = terminals.next(Instant::now()).filter(|_| self.window.is_visible());
            (terminals.runner.poll_interval(), due)
        };
        let mut look = self.look.borrow_mut();
        if look.as_ref().is_none_or(|(before, _)| *before != interval) {
            let weak = Rc::downgrade(self);
            let later = Later::new(interval, move || {
                if let Some(kudari) = weak.upgrade() {
                    if let Some((_, mut later)) = kudari.look.take() {
                        later.came();
                    }
                    kudari.terminals.borrow_mut().runner.poll();
                    kudari.react();
                }
            });
            *look = Some((interval, later));
        }
        drop(look);
        let mut tick = self.tick.borrow_mut();
        if tick.as_ref().map(|(before, _)| *before) == due {
            return;
        }
        *tick = due.map(|due| {
            let weak = Rc::downgrade(self);
            let later = Later::new(due.saturating_duration_since(Instant::now()), move || {
                if let Some(kudari) = weak.upgrade() {
                    if let Some((_, mut later)) = kudari.tick.take() {
                        later.came();
                    }
                    // The next frame does what is due.
                    kudari.view.queue_draw();
                }
            });
            (due, later)
        });
    }
}
