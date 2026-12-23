// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the mouse carries into the terminals and out of them: files, addresses and text.

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2_app_kit::{
    NSColor, NSDraggingItem, NSDraggingSource, NSEvent, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSImage, NSPasteboard, NSPasteboardType, NSPasteboardTypeFileURL, NSPasteboardTypeString, NSPasteboardTypeURL,
    NSStringDrawing, NSView,
};
use objc2_foundation::{NSArray, NSDictionary, NSPoint, NSRect, NSString, NSURL};

/// The picture at the mouse shows no more of the text than this many characters.
const SHOWN: usize = 40;

/// What was dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load {
    /// The paths of files, and addresses of something else, as of a page from a browser.
    Files(Vec<String>),
    Text(String),
}

/// What the terminals take.
pub fn types() -> Retained<NSArray<NSPasteboardType>> {
    // SAFETY: names that AppKit gives.
    unsafe { NSArray::from_slice(&[NSPasteboardTypeFileURL, NSPasteboardTypeURL, NSPasteboardTypeString]) }
}

/// Reads what the mouse carries.
pub fn read(board: &NSPasteboard) -> Option<Load> {
    // SAFETY: names that AppKit gives.
    let (file, address, text) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypeURL, NSPasteboardTypeString) };
    let items = board.pasteboardItems()?;
    let files: Vec<_> = items
        .iter()
        .filter_map(|item| {
            // Finder names a file by its number, which only macOS can turn into a path.
            let path = item.stringForType(file).and_then(|url| path(&url));
            path.or_else(|| Some(item.stringForType(address)?.to_string()))
        })
        .collect();
    if !files.is_empty() {
        return Some(Load::Files(files));
    }
    board.stringForType(text).map(|text| Load::Text(text.to_string()))
}

fn path(url: &NSString) -> Option<String> {
    let path = NSURL::URLWithString(url)?.filePathURL()?.path()?;
    Some(path.to_string())
}

/// The first line of a text, which stands for all of it.
fn sample(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut sample: String = line.chars().take(SHOWN).collect();
    if sample.len() < text.trim().len() {
        sample.push('…');
    }
    sample
}

/// Lets the user carry `text` out of `view`, from the `event` on that moved the mouse.
pub fn begin(view: &NSView, source: &ProtocolObject<dyn NSDraggingSource>, event: &NSEvent, text: &str) {
    let carried = NSString::from_str(text);
    let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*carried));
    let picture = picture(&sample(text));
    let mouse = view.convertPoint_fromView(event.locationInWindow(), None);
    let size = picture.size();
    let place = NSPoint::new(mouse.x - size.width / 2.0, mouse.y - size.height / 2.0);
    // SAFETY: an image is what may be there.
    unsafe { item.setDraggingFrame_contents(NSRect::new(place, size), Some(&picture)) };
    view.beginDraggingSessionWithItems_event_source(&NSArray::from_slice(&[&*item]), event, source);
}

fn picture(text: &str) -> Retained<NSImage> {
    let text = NSString::from_str(text);
    let (font, ink) = (
        NSFont::systemFontOfSize(NSFont::systemFontSize()),
        NSColor::labelColor(),
    );
    // SAFETY: names that AppKit gives.
    let names = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let values: [&AnyObject; 2] = [&font, &ink];
    let looks = NSDictionary::from_slices(&names, &values);
    // SAFETY: each attribute has a value of its type.
    let size = unsafe { text.sizeWithAttributes(Some(&looks)) };
    let draw = RcBlock::new(move |area: NSRect| {
        // SAFETY: as above.
        unsafe { text.drawInRect_withAttributes(area, Some(&looks)) };
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_stands_for_the_text() {
        assert_eq!(sample("ls"), "ls");
        assert_eq!(sample("\n  one  \ntwo\n"), "one…");
        assert_eq!(sample(&"ä".repeat(50)), format!("{}…", "ä".repeat(SHOWN)));
        assert_eq!(sample(""), "");
    }

    #[test]
    fn files_addresses_and_text_arrive() {
        // SAFETY: names that AppKit gives.
        let (file, address, plain) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypeURL, NSPasteboardTypeString) };
        let load = |entries: &[(&NSPasteboardType, &str)]| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            board.clearContents();
            for (kind, text) in entries {
                board.setString_forType(&NSString::from_str(text), kind);
            }
            read(&board)
        };
        let files = |path: &str| Some(Load::Files(vec![path.to_owned()]));
        assert_eq!(load(&[(file, "file:///tmp/a%20b.txt")]), files("/tmp/a b.txt"));
        assert_eq!(
            load(&[(address, "https://example.org/x"), (plain, "Example")]),
            files("https://example.org/x")
        );
        assert_eq!(load(&[(plain, "a\nb")]), Some(Load::Text("a\nb".to_owned())));
        assert_eq!(load(&[]), None);
    }
}
