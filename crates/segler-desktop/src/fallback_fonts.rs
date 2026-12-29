//! A font for the characters egui's own fonts do not have.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)
//
//! egui brings Latin, Greek and Cyrillic, and draws a box for Chinese,
//! Japanese, Korean, Arabic, Hebrew, Hindi and the rest. Fonts for those are on
//! every desktop already and weigh tens of megabytes, so they are found on the
//! machine rather than shipped, and only when a text needs one: a person who
//! never converts such a document never pays for the search.
//!
//! The search is on a thread of its own, because reading a machine's fonts
//! takes long enough to be seen as a stutter. Text drawn before it ends shows
//! boxes until the font arrives, which repaints the window.

use std::collections::{BTreeSet, HashSet};
use std::sync::mpsc::{channel, Sender};
use std::thread;

use eframe::egui::{self, epaint::text::FontPriority, FontData, FontDefinitions, FontFamily};
use egui::epaint::text::{FontInsert, InsertFontFamily};
use fontdb::{Database, FaceInfo, Stretch, Style};
use ttf_parser::{Face, OutlineBuilder};

pub struct FallbackFonts {
    texts: Sender<String>,
}

impl FallbackFonts {
    pub fn spawn(context: egui::Context) -> Self {
        let (texts, inbox) = channel::<String>();
        thread::spawn(move || {
            let mut settled = built_in_characters();
            let mut system = None;
            for text in inbox {
                let mut missing: BTreeSet<char> = text
                    .chars()
                    .filter(|c| !c.is_whitespace() && !c.is_control() && !settled.contains(c))
                    .collect();
                settled.extend(&missing);
                while !missing.is_empty() {
                    let system = system.get_or_insert_with(system_fonts);
                    let Some(font) = best_font(system, &missing) else {
                        break;
                    };
                    missing.retain(|c| !font.characters.contains(c));
                    settled.extend(font.characters);
                    context.add_font(font.insert);
                    context.request_repaint();
                }
            }
        });
        FallbackFonts { texts }
    }

    /// Find fonts for whatever in `text` has none yet.
    pub fn cover(&self, text: &str) {
        if !text.is_ascii() {
            let _ = self.texts.send(text.to_owned());
        }
    }
}

fn system_fonts() -> Database {
    let mut system = Database::new();
    system.load_system_fonts();
    system
}

fn built_in_characters() -> HashSet<char> {
    let mut characters = HashSet::new();
    let fonts = FontDefinitions::default();
    let monospace = &fonts.families[&FontFamily::Monospace];
    for name in monospace {
        let data = &fonts.font_data[name];
        let Ok(face) = Face::parse(&data.font, data.index) else {
            continue;
        };
        characters.extend(characters_of(&face));
    }
    characters
}

fn characters_of(face: &Face) -> HashSet<char> {
    let mut characters = HashSet::new();
    for table in face.tables().cmap.iter().flat_map(|cmap| cmap.subtables) {
        if table.is_unicode() {
            table.codepoints(|c| characters.extend(char::from_u32(c)));
        }
    }
    characters.retain(|c| has(face, *c));
    characters
}

struct Found {
    insert: FontInsert,
    /// All it has and not only what was asked for: adding a font makes egui
    /// rebuild the others, which a person typing feels.
    characters: HashSet<char>,
}

/// The font that has the most of `missing`, and among equals the plainest.
fn best_font(system: &Database, missing: &BTreeSet<char>) -> Option<Found> {
    let (_, info) = system
        .faces()
        .filter(|info| !is_placeholder_font(info))
        .filter_map(|info| {
            let count = system.with_face_data(info.id, |data, index| {
                let face = Face::parse(data, index).ok()?;
                let first = missing.iter().find(|c| draws(&face, **c))?;
                Some(missing.range(first..).filter(|c| has(&face, **c)).count())
            })??;
            Some(((count, plainness(info, missing)), info))
        })
        .max_by_key(|(rank, _)| *rank)?;

    let (bytes, index, characters) = system.with_face_data(info.id, |data, index| {
        let face = Face::parse(data, index).ok()?;
        Some((data.to_vec(), index, characters_of(&face)))
    })??;
    let mut data = FontData::from_owned(bytes);
    data.index = index;
    let families = [FontFamily::Monospace, FontFamily::Proportional]
        .map(|family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        })
        .to_vec();
    Some(Found {
        insert: FontInsert::new(&info.post_script_name, data, families),
        characters,
    })
}

/// A font that claims every character and draws the same box for each.
fn is_placeholder_font(info: &FaceInfo) -> bool {
    info.post_script_name.contains("LastResort")
}

fn plainness(info: &FaceInfo, missing: &BTreeSet<char>) -> (bool, bool, i32, bool, bool) {
    let family = info.families.first().map_or("", |(name, _)| name.as_str());
    (
        info.style == Style::Normal,
        info.stretch == Stretch::Normal,
        -(i32::from(info.weight.0) - 400).abs(),
        is_for_the_language(family, missing),
        family.contains("Sans"),
    )
}

/// Whether a family draws Han characters the way the text's language does.
///
/// Chinese, Japanese and Korean share code points and not shapes, and a font
/// for one usually has the characters of all three.
fn is_for_the_language(family: &str, text: &BTreeSet<char>) -> bool {
    let has = |range: std::ops::RangeInclusive<char>| text.range(range).next().is_some();
    let names: &[&str] = if has('\u{3040}'..='\u{30FF}') {
        &[" JP", "Hiragino Sans", "Yu Gothic", "Meiryo"]
    } else if has('\u{AC00}'..='\u{D7A3}') {
        &[" KR", "Gothic Neo", "Malgun"]
    } else {
        &[" SC", " GB", "YaHei"]
    };
    names.iter().any(|name| family.contains(name))
}

fn has(face: &Face, c: char) -> bool {
    face.glyph_index(c).is_some()
}

/// Whether the font has an outline for the character. egui draws outlines, and
/// a colour emoji font has pictures.
fn draws(face: &Face, c: char) -> bool {
    face.glyph_index(c)
        .is_some_and(|glyph| face.outline_glyph(glyph, &mut Discard).is_some())
}

struct Discard;

impl OutlineBuilder for Discard {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_is_built_in_and_chinese_is_not() {
        let built_in = built_in_characters();
        for c in "aé–я".chars() {
            assert!(built_in.contains(&c), "{c}");
        }
        for c in "中あ한عह".chars() {
            assert!(!built_in.contains(&c), "{c}");
        }
    }

    #[test]
    fn the_language_decides_between_fonts_with_the_same_characters() {
        let text = |s: &str| s.chars().collect::<BTreeSet<char>>();
        assert!(is_for_the_language("Noto Sans CJK SC", &text("中文")));
        assert!(!is_for_the_language("Noto Sans CJK JP", &text("中文")));
        assert!(is_for_the_language("Noto Sans CJK JP", &text("日本の")));
        assert!(is_for_the_language("Noto Sans CJK KR", &text("한국어")));
    }

    #[test]
    fn a_character_no_font_has_finds_none() {
        assert!(best_font(&Database::new(), &BTreeSet::from(['中'])).is_none());
    }
}
