// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the tests with windows share.

// The other tests do not need it.
#![allow(dead_code)]

use std::error::Error;
use std::path::Path;
use std::time::{Duration, Instant};

use objc2_app_kit::{NSBitmapImageFileType, NSView};
use objc2_foundation::{NSDate, NSDictionary, NSRunLoop};

use crate::post;

/// Lets AppKit and the mail of Kudari do what waits.
pub fn settle() {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
        if !post::waits() {
            return;
        }
        assert!(Instant::now() < end, "the mail arrives");
    }
}

/// Leaves a picture of a view, where the pictures are wanted.
pub fn picture(view: &NSView, name: &str) -> Result<(), Box<dyn Error>> {
    let Some(folder) = std::env::var_os("KUDARI_PICTURES") else {
        return Ok(());
    };
    let area = view.bounds();
    let bitmap = view.bitmapImageRepForCachingDisplayInRect(area).ok_or("no bitmap")?;
    view.cacheDisplayInRect_toBitmapImageRep(area, &bitmap);
    // SAFETY: a picture without any properties.
    let png = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    std::fs::create_dir_all(&folder)?;
    std::fs::write(
        Path::new(&folder).join(name).with_extension("png"),
        png.ok_or("no picture")?.to_vec(),
    )?;
    Ok(())
}
