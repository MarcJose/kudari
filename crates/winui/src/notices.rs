// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The notifications of Windows. It shows them for programs that it knows: those from a package, and
//! those with a name in the registry, as this one.

use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, Result, h};

use crate::post::{self, Mail};
use crate::registry;

/// The name of the program for Windows, apart from that of an installed Kudari.
const PROGRAM: &str = "Kudari.WinUI";

/// Those that the user has not seen yet. Windows tells only of clicks on one that is still there.
static WAITING: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());

/// Of more than these, Windows drops the oldest as well.
const MOST: usize = 20;

fn waiting() -> MutexGuard<'static, Vec<ToastNotification>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether an event shows, and with a sound: the same as `data/kudari.notifyrc` says for KDE.
fn sounds(event: &str) -> Option<bool> {
    match event {
        // The user sees the session that rings.
        "BellVisible" => None,
        "BellInvisible" => Some(true),
        _ => Some(false),
    }
}

/// Tells Windows the name and the icon that it shows beside a notification.
fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let key = format!(r"Software\Classes\AppUserModelId\{PROGRAM}");
        registry::write_text(&key, "DisplayName", "Kudari");
        let icon = std::env::current_exe().unwrap_or_default().with_file_name("kudari.ico");
        if icon.is_file() {
            registry::write_text(&key, "IconUri", &icon.display().to_string());
        }
    });
}

/// What Windows shows. The text comes as a node of its own: the title of a session, which programs
/// set, cannot bring markup.
fn content(text: &str, sound: bool) -> Result<XmlDocument> {
    let content = XmlDocument::new()?;
    content.LoadXml(if sound {
        h!("<toast><visual><binding template=\"ToastGeneric\"><text/></binding></visual></toast>")
    } else {
        h!(
            "<toast><visual><binding template=\"ToastGeneric\"><text/></binding></visual><audio silent=\"true\"/></toast>"
        )
    })?;
    let words = content.CreateTextNode(&HSTRING::from(text))?;
    content.GetElementsByTagName(h!("text"))?.Item(0)?.AppendChild(&words)?;
    Ok(content)
}

fn show(event: &str, text: &str, sound: bool) -> Result<()> {
    register();
    let toast = ToastNotification::CreateToastNotification(&content(text, sound)?)?;
    toast.SetGroup(&HSTRING::from(event))?;
    // A click opens the window.
    toast.Activated(&TypedEventHandler::new(|_, _| {
        post::send(Mail::Open);
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(PROGRAM))?.Show(&toast)?;
    let mut waiting = waiting();
    if waiting.len() >= MOST {
        waiting.remove(0);
    }
    waiting.push(toast);
    Ok(())
}

/// Shows `text` for one of the events of Kudari, if that is one to show. False where Windows shows
/// nothing.
pub fn notify(event: &str, text: &str) -> bool {
    let Some(sound) = sounds(event) else {
        return true;
    };
    let shown = show(event, text, sound);
    if let Err(error) = &shown {
        eprintln!("kudari: no notification: {error}");
    }
    shown.is_ok()
}

/// Takes the notifications away, as the user sees the window.
pub fn seen() {
    if std::mem::take(&mut *waiting()).is_empty() {
        return;
    }
    if let Ok(history) = ToastNotificationManager::History() {
        let _ = history.ClearWithId(&HSTRING::from(PROGRAM));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_events_show_as_those_of_kde() {
        let known = include_str!("../../../data/kudari.notifyrc");
        for event in known.split("[Event/").skip(1) {
            let (name, rest) = event.split_once(']').unwrap();
            let shows = !rest.contains("\nAction=None");
            assert_eq!(sounds(name).is_some(), shows, "{name}");
            assert_eq!(rest.contains("\nSound="), sounds(name) == Some(true), "{name}");
        }
    }

    #[test]
    fn a_title_brings_no_markup() {
        let text = "</text><image src=\"x\"/> a & b";
        for sound in [true, false] {
            let content = content(text, sound).unwrap();
            let xml = content.GetXml().unwrap().to_string_lossy();
            assert!(xml.contains("&lt;image") && xml.contains("a &amp; b"), "{xml}");
            assert_eq!(xml.contains("silent=\"true\""), !sound);
            assert_eq!(content.InnerText().unwrap().to_string_lossy(), text);
        }
    }
}
