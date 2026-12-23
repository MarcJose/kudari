// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The notifications of Kudari in the notification center. macOS has that only for programs in a bundle,
//! as Kudari.app: Kudari without one writes them to the log.

use std::cell::OnceCell;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadOnly, define_class, msg_send};
use objc2_foundation::{MainThreadMarker, NSBundle, NSError, NSString, NSUUID};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use crate::post::{self, Mail};

/// Whether Kudari runs from a bundle, which macOS knows by its name.
pub fn has_bundle() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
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

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the types of the protocol, and each runs its block once.
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Also while Kudari is the active program, which macOS would leave out.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            shows: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let ways = UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound;
            shows.call((ways,));
        }

        /// A click opens the window.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _: &UNUserNotificationCenter, _: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            post::send(Mail::Open);
            done.call(());
        }
    }
);

thread_local! {
    /// The notification center only borrows it.
    static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
}

/// Listens for clicks on notifications, before the first one can come.
pub fn listen(mtm: MainThreadMarker) {
    if !has_bundle() {
        return;
    }
    DELEGATE.with(|cell| {
        let delegate = cell.get_or_init(|| {
            let this = Delegate::alloc(mtm).set_ivars(());
            // SAFETY: the initializer of `NSObject`.
            unsafe { msg_send![super(this), init] }
        });
        UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    });
}

/// Shows `text` for one of the events of Kudari, if that is one to show. macOS asks the user before the
/// first one.
pub fn notify(event: &str, text: &str) {
    let Some(sound) = sounds(event) else {
        return;
    };
    if !has_bundle() {
        eprintln!("kudari: {text}");
        return;
    }
    let text = text.to_owned();
    let allowed = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
        if allowed.as_bool() {
            show(&text, sound);
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &allowed,
    );
}

fn show(text: &str, sound: bool) {
    let content = UNMutableNotificationContent::new();
    // macOS shows the name of Kudari beside it.
    content.setBody(&NSString::from_str(text));
    if sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let name = NSUUID::UUID().UUIDString();
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&name, &content, None);
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
}

/// Takes the notifications away, as the user sees the window.
pub fn seen() {
    if has_bundle() {
        UNUserNotificationCenter::currentNotificationCenter().removeAllDeliveredNotifications();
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
    fn without_a_bundle_nothing_asks_the_notification_center() {
        assert!(!has_bundle());
        // The center would end the program.
        notify("BellInvisible", "Ding");
        seen();
    }
}
