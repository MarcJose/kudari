// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The icon in the tray by the `StatusNotifierItem` specification, as KDE, COSMIC and the bars for
//! Sway, Hyprland and niri show it.

use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::StreamExt;
use futures_util::future::{Either, select};
use serde_json::Value;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, ObjectPath, interface, proxy};

use crate::menu::{Menu, Served};
use crate::queue::Queue;
use crate::{Event, Program};

const ITEM: &str = "/StatusNotifierItem";
const MENU: &str = "/MenuBar";

pub enum Order {
    Visible(bool),
    Menu(Value),
    Hint(String),
}

#[proxy(
    interface = "org.kde.StatusNotifierWatcher",
    default_service = "org.kde.StatusNotifierWatcher",
    default_path = "/StatusNotifierWatcher"
)]
trait Watcher {
    fn register_status_notifier_item(&self, service: &str) -> zbus::Result<()>;
}

/// An icon as its pixels, which Kudari leaves to the theme.
type Pixels = Vec<(i32, i32, Vec<u8>)>;

struct Item {
    program: Program,
    hint: Arc<Mutex<String>>,
    on_event: Arc<dyn Fn(Event) + Send + Sync>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) {
        (self.on_event)(Event::TrayActivated);
    }

    #[zbus(property)]
    fn category(&self) -> &'static str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        self.program.id
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        self.program.name
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        "Active"
    }

    #[zbus(property)]
    fn icon_name(&self) -> &str {
        &self.program.tray_icon
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixels, String, String) {
        let hint = self.hint.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let icon = self.program.tray_icon.clone();
        (icon, Vec::new(), self.program.name.to_owned(), hint)
    }

    /// The menu is for the other button.
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(MENU)
    }

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// What the icon shows, whether it is there or not.
struct Tray<'a> {
    program: &'a Program,
    menu: Menu,
    hint: Arc<Mutex<String>>,
    on_event: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Tray<'_> {
    /// Shows it until an order takes it away. Trays can start after Kudari, and again.
    async fn show(&self, orders: &Queue<Order>) -> zbus::Result<()> {
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let item = Item {
            program: self.program.clone(),
            hint: self.hint.clone(),
            on_event: self.on_event.clone(),
        };
        let menu = Served {
            menu: self.menu.clone(),
            on_event: self.on_event.clone(),
        };
        let bus = self.program.bus().name(name.as_str());
        let connection = bus.serve_at(ITEM, item).serve_at(MENU, menu).build().await?;
        let watcher = WatcherProxy::new(&connection).await?;
        let mut owners = watcher.inner().receive_owner_changed().await?;
        let register = async || {
            // Without a tray there is nobody to tell yet.
            let _ = watcher.register_status_notifier_item(&name).await;
        };
        register().await;
        loop {
            let next = match select(pin!(orders.next()), owners.next()).await {
                Either::Left((order, _)) => Either::Left(order),
                Either::Right((owner, _)) => Either::Right(owner),
            };
            match next {
                Either::Left(Order::Visible(false)) => {
                    connection.close().await?;
                    return Ok(());
                }
                Either::Left(order) => self.change(order, Some(&connection)).await?,
                Either::Right(Some(Some(_))) => register().await,
                Either::Right(Some(None)) => {}
                Either::Right(None) => return Err(zbus::Error::Failure("the bus is gone".to_owned())),
            }
        }
    }

    /// Keeps what the icon shows, and tells the tray if there is an icon.
    async fn change(&self, order: Order, connection: Option<&Connection>) -> zbus::Result<()> {
        match order {
            Order::Menu(menu) => {
                let revision = self.menu.set(menu);
                if let Some((connection, revision)) = connection.zip(revision) {
                    let emitter = SignalEmitter::new(connection, MENU)?;
                    Served::layout_updated(&emitter, revision, 0).await?;
                }
            }
            Order::Hint(hint) => {
                let before = {
                    let mut known = self.hint.lock().unwrap_or_else(PoisonError::into_inner);
                    std::mem::replace(&mut *known, hint.clone())
                };
                if let Some(connection) = connection.filter(|_| before != hint) {
                    Item::new_tool_tip(&SignalEmitter::new(connection, ITEM)?).await?;
                }
            }
            Order::Visible(_) => {}
        }
        Ok(())
    }
}

pub async fn run(program: &Program, orders: &Queue<Order>, on_event: Arc<dyn Fn(Event) + Send + Sync>) {
    let tray = Tray {
        program,
        menu: Menu::default(),
        hint: Arc::default(),
        on_event,
    };
    loop {
        let result = match orders.next().await {
            Order::Visible(true) => tray.show(orders).await,
            order => tray.change(order, None).await,
        };
        if let Err(error) = result {
            eprintln!("kudari: no icon in the tray: {error}");
        }
    }
}
