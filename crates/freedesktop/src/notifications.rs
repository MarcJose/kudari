// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Notifications by the Desktop Notifications Specification.

use std::collections::HashMap;

use zbus::{Connection, Variant, proxy};

use crate::Program;
use crate::queue::Queue;

/// So many of them can go again with [`Order::Seen`].
const REMEMBERED: usize = 50;

pub enum Order {
    Show { text: String, sound: Option<&'static str> },
    Seen,
}

impl Order {
    /// What an event of Kudari shows, which is the same as KDE does by `data/kudari.notifyrc`.
    pub fn new(event: &str, text: &str) -> Option<Self> {
        let sound = match event {
            // The user sees the session that rings.
            "BellVisible" => return None,
            "BellInvisible" => Some("bell-window-system"),
            _ => None,
        };
        let text = text.to_owned();
        Some(Self::Show { text, sound })
    }
}

#[proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        program: &str,
        replaces: u32,
        icon: &str,
        title: &str,
        text: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;
}

/// `text` where the desktop reads markup. The title of a tab comes from programs.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

struct Shown {
    proxy: NotificationsProxy<'static>,
    ids: Vec<u32>,
}

impl Shown {
    async fn new(program: &Program) -> zbus::Result<Self> {
        let connection: Connection = program.bus().build().await?;
        let proxy = NotificationsProxy::new(&connection).await?;
        let ids = Vec::new();
        Ok(Self { proxy, ids })
    }

    async fn show(&mut self, program: &Program, text: &str, sound: Option<&'static str>) -> zbus::Result<()> {
        // Each time, as another program may show them by now.
        let markup = self
            .proxy
            .get_capabilities()
            .await?
            .iter()
            .any(|it| it == "body-markup");
        let text = if markup { escape(text) } else { text.to_owned() };
        let mut hints = HashMap::from([("desktop-entry", Variant::from(program.id))]);
        if let Some(sound) = sound {
            hints.insert("sound-name", sound.into());
        }
        let shown = self
            .proxy
            .notify(program.name, 0, &program.icon, program.name, &text, &[], hints, -1);
        let id = shown.await?;
        if self.ids.len() >= REMEMBERED {
            self.ids.remove(0);
        }
        self.ids.push(id);
        Ok(())
    }
}

pub async fn run(program: &Program, orders: &Queue<Order>) {
    let mut shown: Option<Shown> = None;
    loop {
        let order = orders.next().await;
        let result = match (order, &mut shown) {
            (Order::Seen, None) => Ok(()),
            (Order::Seen, Some(shown)) => {
                for id in std::mem::take(&mut shown.ids) {
                    // Most of them are gone by now, which some desktops call an error.
                    let _ = shown.proxy.close_notification(id).await;
                }
                Ok(())
            }
            (Order::Show { text, sound }, Some(shown)) => shown.show(program, &text, sound).await,
            (Order::Show { text, sound }, none) => match Shown::new(program).await {
                Ok(new) => none.insert(new).show(program, &text, sound).await,
                Err(error) => Err(error),
            },
        };
        if let Err(error) = result {
            eprintln!("kudari: the desktop does not show a notification: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_show_as_on_kde() {
        assert!(Order::new("BellVisible", "a").is_none());
        let sound = |event| match Order::new(event, "a") {
            Some(Order::Show { sound, .. }) => sound,
            _ => panic!("{event} shows"),
        };
        assert_eq!(sound("BellInvisible"), Some("bell-window-system"));
        assert_eq!(sound("processFinished"), None);
        let known = include_str!("../../../data/kudari.notifyrc");
        for event in known.split("[Event/").skip(1) {
            let (name, rest) = event.split_once(']').unwrap();
            let shows = !rest.contains("\nAction=None");
            assert_eq!(Order::new(name, "a").is_some(), shows, "{name}");
            assert_eq!(rest.contains("\nSound="), shows && sound(name).is_some(), "{name}");
        }
    }
}
