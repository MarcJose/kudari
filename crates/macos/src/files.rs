// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Asks for a file for the output of a terminal, with the dialog of macOS.

use std::path::{Path, PathBuf};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{NSModalResponse, NSModalResponseOK, NSSavePanel, NSWindow};
use objc2_foundation::{MainThreadMarker, NSString, NSURL};

/// Comes down from the top of the window as a sheet, beginning in `folder`. `then` gets the file, or
/// nothing if the user chose none.
pub fn save(
    window: &NSWindow,
    title: &str,
    folder: Option<&Path>,
    then: impl Fn(Option<PathBuf>) + 'static,
    mtm: MainThreadMarker,
) -> Retained<NSSavePanel> {
    let panel = NSSavePanel::savePanel(mtm);
    // A sheet has no title, but room for a text.
    panel.setMessage(Some(&NSString::from_str(title)));
    panel.setNameFieldStringValue(&NSString::from_str("output.txt"));
    let folder = folder.map(|folder| NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy())));
    panel.setDirectoryURL(folder.as_deref());
    let asked = panel.clone();
    let answered = RcBlock::new(move |response: NSModalResponse| {
        let file = (response == NSModalResponseOK).then(|| asked.URL()).flatten();
        then(
            file.and_then(|file| file.path())
                .map(|path| PathBuf::from(path.to_string())),
        );
    });
    panel.beginSheetModalForWindow_completionHandler(window, &answered);
    panel
}
