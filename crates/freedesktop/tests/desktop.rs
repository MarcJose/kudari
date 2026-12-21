// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Notifications, the icon in the tray, the dialog for files and AI agents on a bus of their own, with
//! a desktop that only notes what comes.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::used_underscore_binding
)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::os::unix::ffi::OsStringExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use kudari_core::agent::{Error, Request};
use kudari_core::mcp::Instance;
use kudari_core::paper::Paper;
use kudari_freedesktop::agents::{self, Agents, Answer, Window};
use kudari_freedesktop::mcp::Client;
use kudari_freedesktop::reply::Promise;
use kudari_freedesktop::{Desktop, Event, Program};
use serde_json::{Value, json};
use zbus::connection::Builder;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Structure, Variant, block_on, interface};

struct Bus(Child, String);

impl Bus {
    fn new() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon is there");
        let mut address = String::new();
        let mut output = BufReader::new(daemon.stdout.take().unwrap());
        output.read_line(&mut address).unwrap();
        Self(daemon, address.trim().to_owned())
    }

    fn desktop(&self) -> (Desktop, Receiver<Event>) {
        let (sender, events) = channel();
        let desktop = Desktop::new(self.program(), move |event| {
            let _ = sender.send(event);
        });
        (desktop, events)
    }

    fn program(&self) -> Program {
        Program {
            id: "io.github.marcjose.kudari",
            name: "Kudari",
            icon: "large".to_owned(),
            tray_icon: "small".to_owned(),
            bus: Some(self.1.clone()),
        }
    }

    /// Waits until somebody has the `name`.
    fn until_served(&self, connection: &Connection, name: &str) {
        let names = block_on(zbus::fdo::DBusProxy::new(connection)).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !block_on(names.name_has_owner(name.try_into().unwrap())).unwrap() {
            assert!(Instant::now() < until, "{name} is on {}", self.1);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connect(&self) -> Builder<'static> {
        Builder::address(self.1.as_str())
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn next<T>(of: &Receiver<T>) -> T {
    of.recv_timeout(Duration::from_secs(10)).expect("it comes")
}

/// What the desktop heard of notifications.
#[derive(Debug, PartialEq)]
enum Note {
    Shown(String, String, Option<String>),
    Closed(u32),
}

struct Notes(Sender<Note>, bool, u32);

#[interface(name = "org.freedesktop.Notifications")]
impl Notes {
    fn get_capabilities(&self) -> Vec<&'static str> {
        if self.1 {
            vec!["body", "body-markup"]
        } else {
            vec!["body"]
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &mut self,
        program: String,
        _replaces: u32,
        icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        hints: HashMap<String, Variant<'_>>,
        _timeout: i32,
    ) -> u32 {
        assert_eq!((program.as_str(), icon.as_str()), ("Kudari", "large"));
        let hint = |name: &str| hints.get(name).map(|hint| String::try_from(hint.clone()).unwrap());
        assert_eq!(hint("desktop-entry").as_deref(), Some("io.github.marcjose.kudari"));
        self.2 += 1;
        self.0.send(Note::Shown(title, text, hint("sound-name"))).unwrap();
        self.2
    }

    fn close_notification(&self, id: u32) {
        self.0.send(Note::Closed(id)).unwrap();
    }
}

#[test]
fn notifications_show_text_and_go_once_seen() {
    let bus = Bus::new();
    for markup in [true, false] {
        let (sender, notes) = channel();
        let name = "org.freedesktop.Notifications";
        let served = bus.connect().name(name);
        let served = served.serve_at("/org/freedesktop/Notifications", Notes(sender, markup, 0));
        let server = block_on(served.build()).unwrap();
        let (desktop, _events) = bus.desktop();
        desktop.seen();
        desktop.notify("BellVisible", "nothing");
        desktop.notify("BellInvisible", "Bell in <b>a & b</b>");
        let text = if markup {
            "Bell in &lt;b&gt;a &amp; b&lt;/b&gt;"
        } else {
            "Bell in <b>a & b</b>"
        };
        let sound = Some("bell-window-system".to_owned());
        assert_eq!(next(&notes), Note::Shown("Kudari".to_owned(), text.to_owned(), sound));
        desktop.notify("silence", "Quiet");
        assert_eq!(next(&notes), Note::Shown("Kudari".to_owned(), "Quiet".to_owned(), None));
        desktop.seen();
        assert_eq!([next(&notes), next(&notes)], [Note::Closed(1), Note::Closed(2)]);
        desktop.seen();
        desktop.notify("silence", "Again");
        assert!(matches!(next(&notes), Note::Shown(..)), "each goes once");
        block_on(server.close()).unwrap();
    }
}

struct Watcher(Sender<String>);

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String) {
        self.0.send(service).unwrap();
    }
}

async fn watcher(bus: &Bus, icons: &Sender<String>) -> Connection {
    let name = "org.kde.StatusNotifierWatcher";
    let served = bus.connect().name(name);
    let served = served.serve_at("/StatusNotifierWatcher", Watcher(icons.clone()));
    served.build().await.unwrap()
}

/// An icon, its pixels, the name and the text.
type Hint = (String, Vec<(i32, i32, Vec<u8>)>, String, String);
type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// The entries as `label` or `type`, with those inside.
fn shown((_, properties, inside): Layout) -> Value {
    let text = |name: &str| properties.get(name).map(|it| String::try_from(it.clone()).unwrap());
    let label = text("label").or_else(|| text("type"));
    let inside = inside.into_iter().map(|entry| {
        let layout = Layout::try_from(Structure::try_from(entry).unwrap()).unwrap();
        shown(layout)
    });
    json!([label, inside.collect::<Vec<_>>()])
}

#[test]
fn the_icon_outlives_the_tray_and_its_menu_follows() {
    let bus = Bus::new();
    let menu = json!([
        {"type": "action", "name": "help_about_app", "text": "About a_b && c"},
        {"type": "separator"},
        {"type": "action", "name": "keep-open", "text": "Keep", "checkable": true, "checked": true},
        {"type": "menu", "title": "Width", "entries": [
            {"type": "value", "kind": "width", "value": 50, "text": "50%", "checked": false},
        ]},
        {"type": "action", "name": "off", "text": "Off", "enabled": false},
    ]);
    let (desktop, events) = bus.desktop();
    desktop.set_menu(menu.clone());
    desktop.set_hint("before".to_owned());
    desktop.set_tray_visible(true);
    let (sender, icons) = channel();
    // The tray starts after the icon, and once more.
    let first = block_on(watcher(&bus, &sender));
    let icon = next(&icons);
    block_on(first.close()).unwrap();
    let _second = block_on(watcher(&bus, &sender));
    assert_eq!(next(&icons), icon);

    let client = block_on(bus.connect().build()).unwrap();
    let name = icon.as_str();
    let item = Proxy::new(&client, name, "/StatusNotifierItem", "org.kde.StatusNotifierItem");
    let item = block_on(item).unwrap();
    block_on(item.call_method("Activate", &(1, 2))).unwrap();
    assert_eq!(next(&events), Event::TrayActivated);
    assert_eq!(block_on(item.get_property::<String>("IconName")).unwrap(), "small");
    let hint: Hint = block_on(item.get_property("ToolTip")).unwrap();
    assert_eq!((hint.2.as_str(), hint.3.as_str()), ("Kudari", "before"));

    let served = Proxy::new(&client, name, "/MenuBar", "com.canonical.dbusmenu");
    let served = block_on(served).unwrap();
    let layout = |depth: i32| {
        let all: Vec<String> = Vec::new();
        let (revision, layout): (u32, Layout) = block_on(served.call("GetLayout", &(0, depth, &all))).unwrap();
        (revision, shown(layout))
    };
    let (revision, all) = layout(-1);
    let width = json!(["Width", [["50%", []]]]);
    assert_eq!(
        all,
        json!([
            null,
            [
                ["About a__b & c", []],
                ["separator", []],
                ["Keep", []],
                width,
                ["Off", []]
            ]
        ])
    );
    assert_eq!(layout(1).1[1][3], json!(["Width", []]), "no deeper than asked");

    let of = |number: i32, name: &str| {
        let arguments = (number, name);
        block_on(served.call::<_, _, OwnedVariant>("GetProperty", &arguments))
    };
    let mark = |number| String::try_from(of(number, "toggle-type").unwrap()).unwrap();
    assert_eq!((mark(3).as_str(), mark(5).as_str()), ("checkmark", "radio"));
    assert_eq!(i32::try_from(of(3, "toggle-state").unwrap()).unwrap(), 1);
    assert!(!bool::try_from(of(6, "enabled").unwrap()).unwrap());
    assert!(of(6, "toggle-type").is_err() && of(99, "label").is_err());

    let click = |number: i32, event: &str| {
        let arguments = (number, event, Variant::from(0), 0_u32);
        block_on(served.call::<_, _, ()>("Event", &arguments))
    };
    click(5, "hovered").unwrap();
    assert!(events.try_recv().is_err(), "nobody clicked");
    click(5, "clicked").unwrap();
    assert_eq!(next(&events), Event::Picked(menu[3]["entries"][0].clone()));
    assert!(click(99, "clicked").is_err() && click(-1, "clicked").is_err());

    let mut updates = block_on(served.receive_signal("LayoutUpdated")).unwrap();
    desktop.set_menu(menu.clone());
    desktop.set_menu(json!([{"type": "action", "name": "file_quit", "text": "Quit"}]));
    let update = block_on(updates.next()).unwrap();
    let update: (u32, i32) = update.body().deserialize().unwrap();
    assert_eq!(update, (revision + 1, 0), "only a change counts");
    assert_eq!(layout(-1), (revision + 1, json!([null, [["Quit", []]]])));

    desktop.set_tray_visible(true);
    desktop.set_tray_visible(false);
    let names = block_on(zbus::fdo::DBusProxy::new(&client)).unwrap();
    let there = || block_on(names.name_has_owner(name.try_into().unwrap())).unwrap();
    for _ in 0..100 {
        if !there() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!there());
    assert!(icons.try_recv().is_err(), "shown once each time");
    desktop.set_tray_visible(true);
    assert_eq!(next(&icons), icon);
}

/// The portal, which answers as the name of the file tells.
struct Portal(Sender<(String, String, Option<Vec<u8>>)>);

#[interface(name = "org.freedesktop.portal.FileChooser")]
impl Portal {
    async fn save_file(
        &self,
        _parent: String,
        title: String,
        options: HashMap<String, Variant<'_>>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let option = |name: &str| String::try_from(options[name].clone()).unwrap();
        let name = option("current_name");
        let folder = options.get("current_folder").cloned();
        let folder = folder.map(|folder| Vec::<u8>::try_from(folder).unwrap());
        self.0.send((title, name.clone(), folder)).unwrap();
        if name == "none" {
            return Err(zbus::fdo::Error::Failed("no dialog".to_owned()));
        }
        let caller = header.sender().unwrap().replace(':', "").replace('.', "_");
        let token = option("handle_token");
        let path = format!("/org/freedesktop/portal/desktop/request/{caller}/{token}");
        let files = HashMap::from([("uris", Variant::from(vec!["file:///tmp/a%20b", "file:///other"]))]);
        // Before the method returns, as a quick portal does.
        let answer = (u32::from(name == "cancelled"), files);
        let sent = connection.emit_signal(
            None::<&str>,
            &*path,
            "org.freedesktop.portal.Request",
            "Response",
            &answer,
        );
        sent.await.unwrap();
        Ok(OwnedObjectPath::try_from(path).unwrap())
    }
}

#[test]
fn the_portal_asks_for_a_file() {
    let bus = Bus::new();
    let (sender, asked) = channel();
    let served = bus.connect().name("org.freedesktop.portal.Desktop");
    let served = served.serve_at("/org/freedesktop/portal/desktop", Portal(sender));
    let _portal = block_on(served.build()).unwrap();
    let (desktop, _events) = bus.desktop();
    let (sender, files) = channel();
    for (name, file) in [
        ("out.txt", Some("/tmp/a b")),
        ("cancelled", None),
        ("none", None),
        ("again", Some("/tmp/a b")),
    ] {
        let sender = sender.clone();
        let folder = (name == "out.txt").then(|| OsString::from_vec(b"/home/\xff".to_vec()).into());
        desktop.save_file("Save".to_owned(), name.to_owned(), folder, move |file| {
            sender.send(file).unwrap();
        });
        let bytes = (name == "out.txt").then(|| b"/home/\xff\0".to_vec());
        assert_eq!(next(&asked), ("Save".to_owned(), name.to_owned(), bytes));
        assert_eq!(next(&files).as_deref(), file.map(std::path::Path::new), "{name}");
    }
}

/// The portal for printing, where the user takes a small sheet, and a printer that keeps the pages.
struct Printer(Sender<(String, String, Option<u32>)>);

async fn answer(
    connection: &Connection,
    header: &zbus::message::Header<'_>,
    options: &HashMap<String, Variant<'_>>,
    answer: (u32, HashMap<&str, Variant<'_>>),
) -> OwnedObjectPath {
    let caller = header.sender().unwrap().replace(':', "").replace('.', "_");
    let token = String::try_from(options["handle_token"].clone()).unwrap();
    let path = format!("/org/freedesktop/portal/desktop/request/{caller}/{token}");
    let request = "org.freedesktop.portal.Request";
    let sent = connection.emit_signal(None::<&str>, &*path, request, "Response", &answer);
    sent.await.unwrap();
    OwnedObjectPath::try_from(path).unwrap()
}

#[interface(name = "org.freedesktop.portal.Print")]
impl Printer {
    #[allow(clippy::too_many_arguments)]
    async fn prepare_print(
        &self,
        _parent: String,
        title: String,
        _settings: HashMap<String, Variant<'_>>,
        _page_setup: HashMap<String, Variant<'_>>,
        options: HashMap<String, Variant<'_>>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> OwnedObjectPath {
        let code = u32::from(title == "cancelled");
        let setup = HashMap::from([("Width", Variant::from(50.0)), ("Height", Variant::from(70.0))]);
        let results = HashMap::from([("token", Variant::from(7_u32)), ("page-setup", Variant::from(setup))]);
        answer(connection, &header, &options, (code, results)).await
    }

    async fn print(
        &self,
        _parent: String,
        title: String,
        file: zbus::OwnedFd,
        options: HashMap<String, Variant<'_>>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> OwnedObjectPath {
        let mut pages = String::new();
        let mut file = std::fs::File::from(std::os::fd::OwnedFd::from(file));
        std::io::Read::read_to_string(&mut file, &mut pages).unwrap();
        let token = options.get("token").map(|token| u32::try_from(token).unwrap());
        self.0.send((title, pages, token)).unwrap();
        answer(connection, &header, &options, (0, HashMap::new())).await
    }
}

#[test]
fn the_portal_prints_for_the_paper() {
    let bus = Bus::new();
    let (sender, printed) = channel();
    let served = bus.connect().name("org.freedesktop.portal.Desktop");
    let served = served.serve_at("/org/freedesktop/portal/desktop", Printer(sender));
    let _portal = block_on(served.build()).unwrap();
    let (desktop, _events) = bus.desktop();
    let (sender, closed) = channel();
    for title in ["cancelled", "empty", "output"] {
        let sender = sender.clone();
        let draw = move |paper: Paper| (title == "output").then(|| format!("{}x{}", paper.width, paper.height).into());
        desktop.print(title.to_owned(), draw, move || sender.send(title).unwrap());
        assert_eq!(next(&closed), title, "the window comes back each time");
    }
    assert_eq!(
        next(&printed),
        ("output".to_owned(), "50x70".to_owned(), Some(7)),
        "and nothing else"
    );
}

/// What the window hears of an agent.
enum Heard {
    Asked(Option<String>, Request, Promise<Answer>),
    Gone(String),
}

struct Listener(Sender<Heard>);

impl Window for Listener {
    fn request(&self, agent: Option<String>, request: Request, promise: Promise<Answer>) {
        self.0.send(Heard::Asked(agent, request, promise)).unwrap();
    }

    fn gone(&self, agent: String) {
        self.0.send(Heard::Gone(agent)).unwrap();
    }
}

fn asked(heard: &Receiver<Heard>) -> (String, Request, Promise<Answer>) {
    match next(heard) {
        Heard::Asked(agent, request, promise) => (agent.unwrap(), request, promise),
        Heard::Gone(agent) => panic!("{agent} went"),
    }
}

/// The window learns which program an agent is, and hears when it goes, but of nobody else.
#[test]
fn agents_come_and_go() {
    let bus = Bus::new();
    let (sender, heard) = channel();
    let agents = Agents::new(Listener(sender));
    agents.serve(&bus.program());
    let other = block_on(bus.connect().build()).unwrap();
    let service = agents::name("io.github.marcjose.kudari");
    bus.until_served(&other, &service);
    let agent = Client::connect(bus.connect(), service).unwrap();
    let (agent, terminals) = std::thread::spawn(move || {
        let terminals = agent.terminals();
        (agent, terminals)
    })
    .answered(|| {
        let (name, request, promise) = asked(&heard);
        assert_eq!(request, Request::Terminals);
        promise.keep(|| Ok(name));
    });
    let name = terminals.unwrap();

    let (sender, found) = channel();
    agents.find(name.clone(), move |agent, caller| sender.send((agent, caller)).unwrap());
    let (asked, caller) = next(&found);
    assert_eq!(asked, name);
    assert!(
        caller.ancestors.contains(&std::os::unix::process::parent_id()),
        "{caller:?}"
    );
    assert_eq!(caller.asker().name, caller.program.as_deref());

    block_on(other.close()).unwrap();
    drop(agent);
    let Heard::Gone(gone) = next(&heard) else {
        panic!("nobody asked")
    };
    assert_eq!(gone, name, "the other one never was an agent");
}

/// While the user is being asked, a tool waits, also as the window is too busy to answer. Every other
/// answer reaches the agent in its words.
#[test]
fn a_tool_waits_for_the_user() {
    let bus = Bus::new();
    let (sender, heard) = channel();
    let agents = Agents::new(Listener(sender));
    agents.serve(&bus.program());
    let other = block_on(bus.connect().build()).unwrap();
    let service = agents::name("io.github.marcjose.kudari");
    bus.until_served(&other, &service);
    let mut agent = Client::connect(bus.connect(), service).unwrap();
    for (last, words) in [
        (Ok("done".to_owned()), Ok("done")),
        (Err(Error::Denied("not that".to_owned())), Err("not that")),
        (Err(Error::Invalid("too long".to_owned())), Err("too long")),
        (
            Err(Error::Failed("no such terminal".to_owned())),
            Err("no such terminal"),
        ),
    ] {
        let typed;
        (agent, typed) = std::thread::spawn(move || {
            let typed = agent.send_text(7, "ls", true);
            (agent, typed)
        })
        .answered(|| {
            for answer in [Err(Error::Waiting), Err(Error::Busy), Err(Error::Waiting), last] {
                let (_, request, promise) = asked(&heard);
                let (terminal, text, execute) = (7, "ls".to_owned(), true);
                assert_eq!(
                    request,
                    Request::Type {
                        terminal,
                        text,
                        execute
                    }
                );
                promise.keep(|| answer);
            }
        });
        assert_eq!(typed.as_deref().map_err(String::as_str), words);
    }
}

/// A call on another thread, which ends once the window answered it here.
trait Answered<T> {
    fn answered(self, answer: impl FnOnce()) -> T;
}

impl<T> Answered<T> for std::thread::JoinHandle<T> {
    fn answered(self, answer: impl FnOnce()) -> T {
        answer();
        self.join().unwrap()
    }
}

#[test]
fn a_desktop_without_a_bus_costs_nothing() {
    let program = Program {
        id: "a",
        name: "a",
        icon: String::new(),
        tray_icon: String::new(),
        bus: Some("unix:path=/dev/null/nothing".to_owned()),
    };
    let desktop = Desktop::new(program, |_| {});
    desktop.notify("silence", "Quiet");
    desktop.set_tray_visible(true);
    desktop.set_menu(json!([]));
    desktop.seen();
}
