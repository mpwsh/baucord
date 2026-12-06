// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use clru::CLruCache;
use i_slint_common::sharedfontique::HashedBlob;
use i_slint_core::textlayout::sharedparley::{fontique, parley};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;

const FONT_CACHE_CAPACITY: NonZeroUsize = NonZeroUsize::new(64).unwrap();

pub struct FontCache {
    font_mgr: skia_safe::FontMgr,
    // Use HashedBlob in key to keep strong reference to font data blob,
    // preventing eviction from fontique's shared cache (see commit 30a03cf).
    // The u64 is a hash of variation settings (0 for base typefaces).
    fonts: CLruCache<(HashedBlob, u32, u64), Option<skia_safe::Typeface>>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self { font_mgr: skia_safe::FontMgr::new(), fonts: CLruCache::new(FONT_CACHE_CAPACITY) }
    }
}

impl FontCache {
    pub fn font_with_variations(
        &mut self,
        font: &parley::FontData,
        synthesis: &fontique::Synthesis,
    ) -> Option<skia_safe::Typeface> {
        let variation_settings = synthesis.variation_settings();

        let mut variations_hash = 0u64;
        if !variation_settings.is_empty() {
            let mut hasher = DefaultHasher::new();
            for &(tag, value) in variation_settings {
                tag.to_be_bytes().hash(&mut hasher);
                value.to_bits().hash(&mut hasher);
            }
            variations_hash = hasher.finish();
        }

        let key = (font.data.clone().into(), font.index, variations_hash);

        if let Some(cached) = self.fonts.get(&key) {
            return cached.clone();
        }

        let mut typeface = self.load_typeface_internal(font);

        if !variation_settings.is_empty() {
            typeface = typeface.and_then(|base| {
                let coords: Vec<skia_safe::font_arguments::variation_position::Coordinate> =
                    variation_settings
                        .iter()
                        .map(|&(tag, value)| {
                            skia_safe::font_arguments::variation_position::Coordinate {
                                axis: skia_safe::FourByteTag::new(u32::from_be_bytes(
                                    tag.to_be_bytes(),
                                )),
                                value,
                            }
                        })
                        .collect();
                let position =
                    skia_safe::font_arguments::VariationPosition { coordinates: &coords };
                let args = skia_safe::FontArguments::new().set_variation_design_position(position);
                base.clone_with_arguments(&args).or(Some(base))
            });
        }

        self.fonts.put(key, typeface.clone());
        typeface
    }

    fn load_typeface_internal(&self, font: &parley::FontData) -> Option<skia_safe::Typeface> {
        let typeface = self.font_mgr.new_from_data(
            unborrowed_data(&font.data),
            if font.index > 0 { Some(font.index as _) } else { None },
        );

        // Due to  https://issues.skia.org/issues/310510989, fonts from true type collections
        // with an index > 0 fail to load on macOS. As a workaround, we manually extract the font from the
        // collection and load it as a single font.
        // BAUCORD-PATCH: first by name, from CoreText, which opens the
        // system's own copy of the font: extracting it copies every
        // table, and a color emoji font's are most of its 200 MB.
        #[cfg(target_vendor = "apple")]
        if font.index > 0
            && typeface.is_none()
            && let Some(typeface) = self.system_typeface(font)
        {
            return Some(typeface);
        }
        #[cfg(target_vendor = "apple")]
        if font.index > 0
            && typeface.is_none()
            && let Some(typeface) = read_fonts::CollectionRef::new(font.data.as_ref())
                .ok()
                .and_then(|ttc| ttc.get(font.index).ok())
                .map(|ttf| write_fonts::FontBuilder::new().copy_missing_tables(ttf).build())
                .and_then(|new_ttf| {
                    self.font_mgr.new_from_data(skia_safe::Data::new_copy(&new_ttf), None)
                })
        {
            return Some(typeface);
        }

        typeface
    }

    /// BAUCORD-PATCH: the system's typeface of the same family, if its
    /// PostScript name is this font's: the same font, without a copy.
    #[cfg(target_vendor = "apple")]
    fn system_typeface(&self, font: &parley::FontData) -> Option<skia_safe::Typeface> {
        use read_fonts::TableProvider;
        use read_fonts::types::NameId;
        let face = read_fonts::FontRef::from_index(font.data.as_ref(), font.index).ok()?;
        let names = face.name().ok()?;
        let name_of = |id: NameId| {
            names.name_record().iter().filter(|r| r.name_id() == id).find_map(|r| {
                r.string(names.string_data()).ok().map(|s| s.chars().collect::<String>())
            })
        };
        let postscript = name_of(NameId::POSTSCRIPT_NAME)?;
        let family = name_of(NameId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| name_of(NameId::FAMILY_NAME))?;
        let typeface = self.font_mgr.match_family_style(&family, skia_safe::FontStyle::default())?;
        (typeface.post_script_name().as_deref() == Some(postscript.as_str())).then_some(typeface)
    }
}

// BAUCORD-PATCH: Skia gets the font's bytes where fontique already
// holds them (a system font: the file, memory-mapped; a bundled one: the
// binary), not a copy on the heap. `Data::new_copy` copied the whole
// file, and a font's file can be big: the first emoji on macOS copied
// Apple Color Emoji.ttc, about 200 MB, which the cache then held for
// the life of the process. `Data::new_bytes` does not copy, so the
// bytes must outlive every typeface made from them, clones in Skia's
// own caches included: each blob is kept here, in a static, for the
// life of the process. That costs nothing a typeface did not already
// keep (the cache below never lets one go either), and mapped file
// pages are the system's to drop and read again, not the app's memory.
fn unborrowed_data(blob: &fontique::Blob<u8>) -> skia_safe::Data {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static KEPT: OnceLock<Mutex<HashMap<u64, fontique::Blob<u8>>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let Ok(mut kept) = kept.lock() else {
        return skia_safe::Data::new_copy(blob.data());
    };
    let blob = kept.entry(blob.id()).or_insert_with(|| blob.clone());
    // SAFETY: `blob` is in `KEPT`, which is never cleared or dropped (a
    // static), and a `Blob`'s bytes are behind an `Arc` that does not
    // move them: they stay valid and unchanged for the life of the
    // process, longer than any `Data` or `Typeface` made from them.
    unsafe { skia_safe::Data::new_bytes(blob.data()) }
}

thread_local! {
    pub static FONT_CACHE: RefCell<FontCache> = RefCell::new(Default::default())
}
