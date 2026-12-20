// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window at the top of the screen: a surface of the layer shell, as the panel of COSMIC is
//! one, with the controls of COSMIC.

use std::cell::RefCell;
use std::time::Duration;

use cosmic::app::{Core, CosmicFlags, Task};
use cosmic::cctk::wayland_client::protocol::wl_output::WlOutput;
use cosmic::iced::advanced::widget::operate;
use cosmic::iced::core::event::PlatformSpecific;
use cosmic::iced::core::event::wayland::{self, LayerEvent, OutputEvent};
use cosmic::iced::core::layout::Limits;
use cosmic::iced::futures::stream;
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::{
    IcedMargin, IcedOutput, SctkLayerSurfaceSettings,
};
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    Anchor, KeyboardInteractivity, destroy_layer_surface, get_layer_surface, set_anchor, set_exclusive_zone,
    set_keyboard_interactivity, set_margin, set_size,
};
use cosmic::iced::task::Handle;
use cosmic::iced::{self, Event, Subscription, event, keyboard, window};
use cosmic::widget::{self, button};
use cosmic::{Application, Element, dbus_activation, theme};
use kudari_core::app::{Confirm, Effect, Question};
use kudari_core::i18n::tr;
use kudari_core::runner::{Runner, listen};
use kudari_core::services;
use kudari_core::settings::Settings;

use crate::post::{self, Mail};
use crate::services::{BOARD, Cosmic, flush_settings};
use crate::terminals::{Look, Terminals, View};

/// The name of a screen, with its width and height.
pub type Screen = (String, (i32, i32));

#[derive(Clone, Debug)]
pub enum Message {
    /// Other threads sent something.
    Mail,
    /// Titles and monitors may have changed, and [`Look`] did not find the terminals.
    Poll,
    /// The app has something for the window to do.
    Effects,
    /// What a screen is like now; nothing for one that is gone.
    Screen(WlOutput, Option<Screen>),
    Focus(window::Id, bool),
    /// COSMIC closed the window.
    Closed(window::Id),
    /// The answer to the question that shows.
    Answer(bool),
}

/// Nothing to tell a Kudari that runs already but that it was started again.
#[derive(Clone, Debug)]
pub struct Flags;

impl CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;
}

/// The window as it is open.
struct Open {
    id: window::Id,
    screen: String,
    placement: Placement,
}

pub struct Kudari {
    core: Core,
    terminals: RefCell<Terminals>,
    /// The screens, the first one first.
    screens: Vec<(WlOutput, Screen)>,
    window: Option<Open>,
    question: Option<Question>,
    /// How often [`Look`] comes, and what ends that.
    clock: Option<(Duration, Handle)>,
}

/// Where the window goes on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placement {
    anchor: Anchor,
    left: i32,
    /// Nothing for as much as there is.
    size: (Option<u32>, Option<u32>),
    /// Over the panels as well.
    covers_panels: bool,
}

impl Placement {
    /// The place that the settings give the window on a screen of `width` and `height`.
    fn new(settings: &Settings, fullscreen: bool, (width, height): (i32, i32)) -> Self {
        let part = |length: i32, percent: i32| (i64::from(length) * i64::from(percent) / 100) as i32;
        let side = |length: i32, percent: i32| {
            (!fullscreen && percent < 100).then(|| u32::try_from(part(length, percent)).unwrap_or(0).max(1))
        };
        let size = (side(width, settings.width), side(height, settings.height));
        let mut anchor = Anchor::TOP | Anchor::LEFT;
        // Between both edges, the panels on the way leave less.
        if size.0.is_none() {
            anchor |= Anchor::RIGHT;
        }
        if size.1.is_none() {
            anchor |= Anchor::BOTTOM;
        }
        let left = size
            .0
            .map_or(0, |_| part(width - part(width, settings.width), settings.position));
        Self {
            anchor,
            left,
            size,
            covers_panels: fullscreen,
        }
    }

    fn zone(self) -> i32 {
        if self.covers_panels { -1 } else { 0 }
    }

    fn margin(self) -> IcedMargin {
        IcedMargin {
            left: self.left,
            ..IcedMargin::default()
        }
    }
}

impl Kudari {
    /// The screen that the window belongs on, with its size, once there is one.
    fn screen(&self) -> Option<(WlOutput, String, (i32, i32))> {
        let terminals = self.terminals.borrow();
        let runner = &terminals.surface.runner;
        let area = services::work_area(runner.front(), runner.settings().screen);
        let (output, (name, size)) = self.screens.iter().find(|(_, (name, _))| *name == area.output)?;
        Some((output.clone(), name.clone(), *size))
    }

    /// Opens, closes or moves the window, so that it is as the app wants it.
    fn place(&mut self) -> Task<Message> {
        let wanted = self.terminals.borrow().surface.runner.app().window_visible();
        let Some((output, screen, size)) = self.screen().filter(|_| wanted) else {
            return self.close();
        };
        let placement = {
            let terminals = self.terminals.borrow();
            let runner = &terminals.surface.runner;
            Placement::new(runner.settings(), runner.app().fullscreen(), size)
        };
        match &mut self.window {
            Some(open) if open.screen == screen => {
                let before = std::mem::replace(&mut open.placement, placement);
                if before == placement {
                    return Task::none();
                }
                let margin = placement.margin();
                Task::batch([
                    set_anchor(open.id, placement.anchor),
                    set_exclusive_zone(open.id, placement.zone()),
                    set_margin(open.id, margin.top, margin.right, margin.bottom, margin.left),
                    set_size(open.id, placement.size.0, placement.size.1),
                ])
            }
            _ => Task::batch([self.close(), self.open(output, screen, placement)]),
        }
    }

    fn open(&mut self, output: WlOutput, screen: String, placement: Placement) -> Task<Message> {
        let id = window::Id::unique();
        self.window = Some(Open { id, screen, placement });
        get_layer_surface(SctkLayerSurfaceSettings {
            id,
            // With `OnDemand`, the window would get the keyboard only after a click. It gives it
            // back for others to have once it got it.
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            anchor: placement.anchor,
            output: IcedOutput::Output(output),
            namespace: "kudari".to_owned(),
            margin: placement.margin(),
            size: Some(placement.size),
            exclusive_zone: placement.zone(),
            size_limits: Limits::NONE,
            ..SctkLayerSurfaceSettings::default()
        })
    }

    fn close(&mut self) -> Task<Message> {
        let Some(open) = self.window.take() else {
            return Task::none();
        };
        self.terminals.borrow_mut().focus(false);
        destroy_layer_surface(open.id)
    }

    /// Keeps [`Look`] coming as often as the app wants it now.
    fn wind(&mut self) -> Task<Message> {
        let interval = self.terminals.borrow().surface.runner.poll_interval();
        if self.clock.as_ref().is_some_and(|(before, _)| *before == interval) {
            return Task::none();
        }
        let ticks = stream::unfold((), move |()| async move {
            tokio::time::sleep(interval).await;
            Some(((), ()))
        });
        let (task, handle) = iced::Task::stream(ticks)
            .then(|()| operate(Look::default()).map(cosmic::Action::App))
            .abortable();
        if let Some((_, before)) = self.clock.replace((interval, handle)) {
            before.abort();
        }
        task
    }

    /// Does what the app left to the window.
    fn effects(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        loop {
            let effects = self.terminals.borrow_mut().effects();
            if effects.is_empty() {
                return Task::batch(tasks);
            }
            for effect in effects {
                tasks.push(self.effect(effect));
            }
        }
    }

    fn effect(&mut self, effect: Effect) -> Task<Message> {
        match effect {
            Effect::WindowVisible(visible) => {
                let task = self.place();
                if visible {
                    self.terminals.borrow_mut().surface.runner.after_show();
                }
                task
            }
            Effect::PublishSettings | Effect::UpdateWorkArea | Effect::Fullscreen(_) => self.place(),
            Effect::Refocus => self.window.as_ref().map_or_else(Task::none, |open| {
                set_keyboard_interactivity(open.id, KeyboardInteractivity::Exclusive)
            }),
            Effect::Ask(question) => {
                self.question = Some(question);
                self.core.set_keyboard_nav(true);
                Task::none()
            }
            // Until there are notifications.
            Effect::Notify { text, .. } => {
                eprintln!("kudari: {text}");
                Task::none()
            }
            Effect::Quit => {
                flush_settings();
                iced::exit()
            }
            // The tabs, the menus, the settings and the rest of the desktop are not here yet, and
            // the terminals did their part.
            _ => Task::none(),
        }
    }

    fn answer(&mut self, accepted: bool) {
        if let Some(question) = self.question.take() {
            self.core.set_keyboard_nav(false);
            let mut terminals = self.terminals.borrow_mut();
            terminals.surface.runner.answer(question.id, accepted);
        }
    }

    fn screen_changed(&mut self, output: WlOutput, screen: Option<Screen>) {
        let known = self.screens.iter().position(|(known, _)| *known == output);
        match (known, screen) {
            (Some(index), None) => {
                self.screens.remove(index);
            }
            (Some(index), Some(screen)) => {
                if let Some((_, before)) = self.screens.get_mut(index) {
                    *before = screen;
                }
            }
            (None, Some(screen)) => self.screens.push((output, screen)),
            (None, None) => {}
        }
        let screens = self.screens.iter().map(|(_, screen)| screen.clone()).collect();
        let terminals = self.terminals.borrow();
        terminals.surface.runner.front().screens.replace(screens);
    }

    fn dialog(question: &Question) -> Element<'_, Message> {
        let (text, dangerous) = match question.confirm {
            Confirm::Quit => (tr("@action:button", "Quit"), true),
            Confirm::Close => (tr("@action:button", "Close"), true),
            Confirm::Continue => (tr("@action:button", "Continue"), false),
        };
        let confirm = if dangerous {
            button::destructive(text)
        } else {
            button::suggested(text)
        };
        widget::dialog()
            .title(question.title.as_str())
            .body(question.plain_text())
            .primary_action(confirm.on_press(Message::Answer(true)))
            .secondary_action(button::standard(tr("@action:button", "Cancel")).on_press(Message::Answer(false)))
            .into()
    }
}

/// What the window wants to know beside what reaches its widgets.
fn heard(event: Event, _: event::Status, id: window::Id) -> Option<Message> {
    let Event::PlatformSpecific(PlatformSpecific::Wayland(event)) = event else {
        return match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => Some(Message::Answer(false)),
            _ => None,
        };
    };
    match event {
        wayland::Event::Output(event, output) => {
            let info = match event {
                OutputEvent::Created(info) => Some(info?),
                OutputEvent::InfoUpdate(info) => Some(info),
                OutputEvent::Removed => None,
            };
            let screen = info.map(|info| {
                let name = info.name.unwrap_or_else(|| info.id.to_string());
                (name, info.logical_size.unwrap_or_default())
            });
            Some(Message::Screen(output, screen))
        }
        wayland::Event::Layer(LayerEvent::Focused, ..) => Some(Message::Focus(id, true)),
        wayland::Event::Layer(LayerEvent::Unfocused, ..) => Some(Message::Focus(id, false)),
        wayland::Event::Layer(LayerEvent::Done, ..) => Some(Message::Closed(id)),
        _ => None,
    }
}

impl Application for Kudari {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = "io.github.marcjose.kudari.cosmic";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, _: Flags) -> (Self, Task<Message>) {
        // Tab and Escape belong to the terminals.
        core.set_keyboard_nav(false);
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        let mut terminals = Terminals::new(Runner::new(Cosmic::default()));
        terminals.surface.runner.start();
        let mut kudari = Self {
            core,
            terminals: RefCell::new(terminals),
            screens: Vec::new(),
            window: None,
            question: None,
            clock: None,
        };
        let task = Task::batch([kudari.effects(), kudari.wind()]);
        (kudari, task)
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([post::bell().map(|()| Message::Mail), event::listen_with(heard)])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let mut tasks = Vec::new();
        match message {
            Message::Mail => {
                let mut terminals = self.terminals.borrow_mut();
                for mail in post::take() {
                    terminals.read(mail);
                }
            }
            Message::Poll => self.terminals.borrow_mut().surface.runner.poll(),
            Message::Effects => {}
            Message::Screen(output, screen) => {
                self.screen_changed(output, screen);
                tasks.push(self.place());
            }
            Message::Focus(id, focused) => {
                if self.window.as_ref().is_some_and(|open| open.id == id) {
                    self.terminals.borrow_mut().focus(focused);
                    if focused {
                        tasks.push(set_keyboard_interactivity(id, KeyboardInteractivity::OnDemand));
                    }
                }
            }
            Message::Closed(id) => {
                // Its screen may be gone; the window then opens on another one.
                if self.window.take_if(|open| open.id == id).is_some() {
                    self.terminals.borrow_mut().focus(false);
                }
            }
            Message::Answer(accepted) => self.answer(accepted),
        }
        tasks.push(self.effects());
        tasks.push(self.wind());
        Task::batch(tasks)
    }

    /// Kudari was started again, which opens or closes the window.
    fn dbus_activation(&mut self, _: dbus_activation::Message) -> Task<Message> {
        self.terminals.borrow_mut().surface.runner.toggle_window();
        Task::batch([self.effects(), self.wind()])
    }

    fn view(&self) -> Element<'_, Message> {
        widget::space::horizontal().into()
    }

    fn view_window(&self, _: window::Id) -> Element<'_, Message> {
        let view = View {
            terminals: &self.terminals,
            takes_keys: self.question.is_none(),
        };
        let mut shown = widget::popover(view).modal(true);
        if let Some(question) = &self.question {
            shown = shown.popup(Self::dialog(question));
        }
        shown.into()
    }

    /// The terminals draw their background themselves, which may let the desktop through.
    fn style(&self) -> Option<iced::theme::Style> {
        let theme = theme::active();
        let ink = theme.cosmic().on_bg_color().into();
        Some(iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: ink,
            icon_color: ink,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kudari_core::settings::Store;

    struct Table(Vec<(&'static str, &'static str)>);

    impl Store for Table {
        fn read(&self, _: &str, key: &str, default: &str) -> String {
            let found = self.0.iter().find(|(name, _)| *name == key);
            found.map_or(default, |(_, value)| value).to_owned()
        }

        fn write(&self, _: &str, _: &str, _: &str) {}
    }

    fn place(values: &[(&'static str, &'static str)], fullscreen: bool) -> Placement {
        Placement::new(&Settings::load(&Table(values.to_vec())), fullscreen, (2000, 1000))
    }

    #[test]
    fn the_window_stands_at_the_top_as_the_settings_say() {
        let usual = place(&[("Width", "80"), ("Height", "40"), ("Position", "50")], false);
        assert_eq!(usual.anchor, Anchor::TOP | Anchor::LEFT);
        assert_eq!((usual.left, usual.size), (200, (Some(1600), Some(400))));
        assert_eq!(usual.zone(), 0, "below the panel");
        let right = place(&[("Width", "80"), ("Position", "100")], false);
        assert_eq!(right.left, 400);
    }

    #[test]
    fn a_window_as_large_as_the_screen_leaves_room_for_the_panels() {
        let wide = place(&[("Width", "100"), ("Height", "40"), ("Position", "70")], false);
        assert_eq!(wide.anchor, Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        assert_eq!((wide.left, wide.size), (0, (None, Some(400))));
        let all = Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM;
        assert_eq!(place(&[("Width", "100"), ("Height", "100")], false).anchor, all);
        // A window over the whole screen covers them.
        let full = place(&[("Width", "80"), ("Height", "40")], true);
        assert_eq!(
            (full.anchor, full.size, full.left, full.zone()),
            (all, (None, None), 0, -1)
        );
    }
}
