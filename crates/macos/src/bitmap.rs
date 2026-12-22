// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Images in memory that Core Graphics draws on, with pixels as the core has them: `0xAARRGGBB`
//! with the alpha multiplied in, line by line from the top.

use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};

/// An image to draw on.
pub struct Bitmap {
    /// Before the pixels, so that it goes first: it draws on them.
    context: CFRetained<CGContext>,
    pixels: Vec<u32>,
    height: usize,
}

impl Bitmap {
    /// An image of `width` and `height` pixels that shows nothing yet, or none where that is no image.
    pub fn new(width: usize, height: usize) -> Option<Self> {
        Self::of(vec![0; width.checked_mul(height)?], width, height)
    }

    /// An image with `pixels`, `width` in each line.
    pub fn of(mut pixels: Vec<u32>, width: usize, height: usize) -> Option<Self> {
        if width == 0 || height == 0 || pixels.len() != width.checked_mul(height)? {
            return None;
        }
        // SAFETY: a name that Core Graphics gives.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        // In memory B, G, R, A: the order of a number `0xAARRGGBB` on a Mac.
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: the pixels have `width` × `height` numbers of 4 bytes, and live on the heap
        // as long as the context, which goes first.
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                width,
                height,
                8,
                width * 4,
                Some(&space),
                info,
            )
        }?;
        Some(Self {
            context,
            pixels,
            height,
        })
    }

    pub fn context(&self) -> &CGContext {
        &self.context
    }

    /// Lets what is drawn from now on take the top left as its origin, and the lines go down, as
    /// in a view of Kudari.
    pub fn flip(&self) {
        CGContext::translate_ctm(Some(&self.context), 0.0, self.height as f64);
        CGContext::scale_ctm(Some(&self.context), 1.0, -1.0);
    }

    /// The pixels as they are now.
    #[cfg(test)]
    pub fn pixels(&self) -> &[u32] {
        // Core Graphics may keep some of it for later.
        CGContext::flush(Some(&self.context));
        &self.pixels
    }

    pub fn into_pixels(self) -> Vec<u32> {
        CGContext::flush(Some(&self.context));
        let Self { context, pixels, .. } = self;
        drop(context);
        pixels
    }

    /// A copy as an image, to draw elsewhere.
    pub fn image(&self) -> Option<CFRetained<CGImage>> {
        CGBitmapContextCreateImage(Some(&self.context))
    }
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::CGColor;

    use super::*;

    #[test]
    fn pixels_are_as_the_core_has_them_from_the_top() {
        let bitmap = Bitmap::new(4, 3).unwrap();
        bitmap.flip();
        let red = CGColor::new_srgb(1.0, 0.0, 0.0, 1.0);
        CGContext::set_fill_color_with_color(Some(bitmap.context()), Some(&red));
        let top = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(4.0, 1.0));
        CGContext::fill_rect(Some(bitmap.context()), top);
        let pixels = bitmap.pixels();
        assert_eq!(pixels.first().copied(), Some(0xffff_0000));
        assert_eq!(pixels.get(4 * 2).copied(), Some(0), "the last line stays empty");
        assert!(Bitmap::new(0, 3).is_none());
        assert!(Bitmap::of(vec![0; 5], 2, 3).is_none());
    }
}
