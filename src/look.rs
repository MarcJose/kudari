// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Follows the look of a desktop other than Plasma, which brings its own through `KColorScheme`:
//! asks the settings portal for it and listens to its changes, on a thread of its own, as the
//! portal may first have to start.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use kudari_core::look::{GNOME, Look, SHARED, Value};
use zbus::export::futures_core::Stream;
use zbus::{Connection, OwnedVariant, Proxy, Variant, block_on};

use crate::kde::{self, qs};

/// How long the start waits for the portal, so that the window does not open in another look
/// first. A portal that takes longer changes it later.
const PATIENCE: Duration = Duration::from_millis(250);

/// The look that waits for the Qt thread, and whether the portal answered at all.
struct Waiting {
    look: Option<Look>,
    answered: bool,
}

static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    look: None,
    answered: false,
});
static ANSWERED: Condvar = Condvar::new();

/// Takes over the look of the desktop, now and whenever it changes. Runs before the QML loads.
pub fn follow(connection: &Connection) {
    if !kde::rk_follows_look() {
        return;
    }
    let connection = connection.clone();
    let following = std::thread::Builder::new().name("look".to_string()).spawn(move || {
        // Without a portal, Kudari keeps the look it has.
        let _ = block_on(listen(&connection));
        hand_over(None);
    });
    if let Err(error) = following {
        eprintln!("kudari: the look of the desktop is not followed: {error}");
        return;
    }
    let waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut waiting, _) = ANSWERED
        .wait_timeout_while(waiting, PATIENCE, |waiting| !waiting.answered)
        .unwrap_or_else(PoisonError::into_inner);
    let look = waiting.look.take();
    drop(waiting);
    if let Some(look) = look {
        show(&look);
    }
}

fn hand_over(look: Option<Look>) {
    let news = look.is_some();
    {
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.answered = true;
        if news {
            waiting.look = look;
        }
    }
    ANSWERED.notify_all();
    if news {
        crate::controller::queue(|controller| {
            let look = WAITING.lock().unwrap_or_else(PoisonError::into_inner).look.take();
            if let Some(look) = look {
                show(&look);
                controller.theme_changed();
            }
        });
    }
}

async fn listen(connection: &Connection) -> zbus::Result<()> {
    let portal = Proxy::new(
        connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    // First, so that no change gets lost between the two.
    let changes = portal.receive_signal("SettingChanged").await?;
    let mut look = Look::default();
    let settings: HashMap<String, HashMap<String, OwnedVariant>> =
        portal.call("ReadAll", &([SHARED, GNOME].as_slice(),)).await?;
    for (group, keys) in &settings {
        for (key, setting) in keys {
            take(&mut look, group, key, setting);
        }
    }
    hand_over(Some(look.clone()));
    let mut changes = pin!(changes);
    while let Some(change) = std::future::poll_fn(|context| changes.as_mut().poll_next(context)).await {
        let Ok((group, key, setting)) = change.body().deserialize::<(String, String, OwnedVariant)>() else {
            continue;
        };
        if take(&mut look, &group, &key, &setting) {
            hand_over(Some(look.clone()));
        }
    }
    Ok(())
}

fn take(look: &mut Look, group: &str, key: &str, setting: &Variant) -> bool {
    value(setting).is_some_and(|value| look.set(group, key, &value))
}

fn value(setting: &Variant) -> Option<Value> {
    match setting {
        Variant::U32(number) => Some(Value::Number(*number)),
        Variant::Str(text) => Some(Value::Text(text.to_string())),
        Variant::Structure(color) => match color.fields() {
            [Variant::F64(red), Variant::F64(green), Variant::F64(blue)] => Some(Value::Color(*red, *green, *blue)),
            _ => None,
        },
        _ => None,
    }
}

/// Gives Qt and the KDE Frameworks the look. Runs on the Qt thread.
fn show(look: &Look) {
    // Colors that the user chose for KDE programs stay unless the desktop says light or dark.
    let colors = look.dark.is_some() || (look.accent().is_some() && !kde::rk_has_color_scheme());
    let file = if colors {
        std::env::var_os("XDG_RUNTIME_DIR").and_then(|folder| write(look, Path::new(&folder)))
    } else {
        None
    };
    let file = file.map_or_default(|file| file.display().to_string());
    kde::rk_set_color_scheme(&qs(&file));
    let font = |font: &Option<kudari_core::look::Font>| {
        font.as_ref()
            .map_or_else(|| (qs(""), 0.0), |font| (qs(&font.family), font.points))
    };
    let ((general, points), (fixed, fixed_points)) = (font(&look.font), font(&look.fixed_font));
    kudari_qt::qt::rk_set_system_fonts(&general, points, &fixed, fixed_points);
}

/// Writes the color scheme of a look into `folder`. Each has a file of its own, as the KDE
/// Frameworks keep what they have read.
fn write(look: &Look, folder: &Path) -> Option<PathBuf> {
    let folder = folder.join("kudari");
    let shade = if look.dark == Some(true) { "dark" } else { "light" };
    let accent = look.accent().unwrap_or_default().trim_start_matches('#');
    let file = folder.join(format!("{shade}-{accent}.colors"));
    let written = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, look.scheme()));
    if let Err(error) = written {
        eprintln!("kudari: the colors of the desktop could not be written: {error}");
        return None;
    }
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_of_the_portal_make_a_look() {
        let mut look = Look::default();
        assert!(take(&mut look, SHARED, "color-scheme", &1_u32.into()));
        assert!(take(&mut look, SHARED, "accent-color", &(1.0, 0.5, 0.0).into()));
        assert!(take(&mut look, GNOME, "font-name", &"Noto Sans 11".into()));
        assert_eq!((look.dark, look.accent()), (Some(true), Some("#ff8000")));
        assert_eq!(look.font.as_ref().unwrap().family, "Noto Sans");
        // Of other types, they are passed over.
        for other in [true.into(), (1.0, 0.5).into(), (1_u32, 2_u32, 3_u32).into()] {
            assert!(!take(&mut look, SHARED, "accent-color", &other));
        }
    }

    #[test]
    fn each_look_has_a_file_of_its_own() {
        let folder = std::env::temp_dir().join(format!("kudari-look-{}", std::process::id()));
        let mut look = Look::default();
        let light = write(&look, &folder).unwrap();
        take(&mut look, SHARED, "color-scheme", &1_u32.into());
        let dark = write(&look, &folder).unwrap();
        assert_ne!(light, dark);
        assert_eq!(std::fs::read_to_string(&dark).unwrap(), look.scheme());
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(write(&look, Path::new("/proc/nowhere")), None);
    }
}
