//! Arabic and Hebrew in reading order.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)
//
//! egui shapes a word of a right-to-left script correctly and then sets the
//! words of a line from left to right, so a sentence reads backwards by the
//! word. This moves the words of a laid-out text to where the Unicode
//! bidirectional algorithm puts them. The characters keep their order, so what
//! a person selects and copies is the text and not its picture. Delete it when
//! egui does this itself.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{Galley, Id, Rect, Ui};
use eframe::epaint::text::{Glyph, PlacedRow, Row};
use unicode_bidi::{BidiInfo, ParagraphInfo};

/// A laid-out text with its right-to-left words in reading order.
pub fn ordered(ui: &Ui, laid_out: Arc<Galley>) -> Arc<Galley> {
    if !laid_out.job.text.chars().any(is_right_to_left) {
        return laid_out;
    }
    ui.data_mut(|data| {
        data.get_temp_mut_or_default::<ReadingOrder>(Id::NULL)
            .apply(laid_out)
    })
}

/// The texts put in order, by the layout each came from, so that a frame that
/// draws the same ones again does no work. egui keeps a layout while it is
/// drawn, and this lets go of one when egui has.
#[derive(Clone, Default)]
struct ReadingOrder {
    known: Vec<(Arc<Galley>, Arc<Galley>)>,
}

impl ReadingOrder {
    fn apply(&mut self, laid_out: Arc<Galley>) -> Arc<Galley> {
        let known = self
            .known
            .iter()
            .find(|(from, _)| Arc::ptr_eq(from, &laid_out));
        if let Some((_, ordered)) = known {
            return ordered.clone();
        }
        self.known.retain(|(from, _)| Arc::strong_count(from) > 1);
        let ordered = Arc::new(in_reading_order(&laid_out));
        self.known.push((laid_out, ordered.clone()));
        ordered
    }
}

fn is_right_to_left(c: char) -> bool {
    matches!(c,
        '\u{0590}'..='\u{08FF}'
        | '\u{FB1D}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFC}'
        | '\u{10800}'..='\u{10FFF}'
        | '\u{1E800}'..='\u{1EFFF}')
}

fn in_reading_order(laid_out: &Galley) -> Galley {
    let mut galley = laid_out.clone();
    let mut lines = laid_out.job.text.split('\n');
    for rows in galley.rows.split_inclusive_mut(|row| row.ends_with_newline) {
        let line = lines.next().unwrap_or_default();
        let line = match rows {
            [row] if laid_out.elided => &shown(line, &row.row),
            _ => line,
        };
        if line.chars().any(is_right_to_left) {
            order_line(line, rows, laid_out.pixels_per_point);
        }
    }
    galley
}

/// What is left of a line that was cut off to fit, with its ellipsis.
fn shown(line: &str, row: &Row) -> String {
    let count = glyph_units(row).len().saturating_sub(1);
    let units = units(line);
    let end = match count {
        0 => 0,
        _ => units
            .get(count - 1)
            .map_or(line.len(), |unit| unit.range.end),
    };
    format!("{}…", &line[..end])
}

/// One line of the text, over the rows it was wrapped into.
fn order_line(line: &str, rows: &mut [PlacedRow], pixels_per_point: f32) {
    let mut bidi = BidiInfo::new(line, None);
    let [paragraph] = bidi.paragraphs.as_slice() else {
        return;
    };
    let paragraph = paragraph.clone();
    let units = units(line);
    keep_words_whole(&mut bidi, &units);

    let mut units = units.as_slice();
    for placed in rows {
        let glyphs = glyph_units(&placed.row);
        // A word wider than the window is broken between rows, and then the
        // rest of the line no longer matches its text.
        if glyphs.len() > units.len()
            || !std::iter::zip(units, &glyphs).all(|(unit, glyphs)| unit.is_word == glyphs.is_word)
        {
            return;
        }
        let (here, rest) = units.split_at(glyphs.len());
        units = rest;
        if here
            .iter()
            .any(|unit| bidi.levels[unit.range.start].is_rtl())
        {
            let order = visual_order(&bidi, &paragraph, here);
            move_units(
                Arc::make_mut(&mut placed.row),
                line,
                here,
                &glyphs,
                &order,
                pixels_per_point,
            );
        }
    }
}

/// What moves as one: a word of a right-to-left script, or any other single
/// character. egui draws such a word with one font and so shapes it as a unit,
/// into as many glyphs as the font likes: a letter's dots can be glyphs of
/// their own. Counting glyphs against characters therefore fails, and counting
/// units does not.
struct Unit {
    range: Range<usize>,
    is_word: bool,
}

fn units(line: &str) -> Vec<Unit> {
    grouped(
        line.char_indices()
            .map(|(at, c)| (at..at + c.len_utf8(), c)),
    )
}

fn glyph_units(row: &Row) -> Vec<Unit> {
    grouped(
        row.glyphs
            .iter()
            .enumerate()
            .map(|(at, g)| (at..at + 1, g.chr)),
    )
}

fn grouped(characters: impl Iterator<Item = (Range<usize>, char)>) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    for (range, c) in characters {
        let joins = matches!(c, '\u{200C}' | '\u{200D}');
        match units.last_mut() {
            Some(word) if word.is_word && (joins || is_right_to_left(c)) => {
                word.range.end = range.end;
            }
            _ => units.push(Unit {
                range,
                is_word: is_right_to_left(c),
            }),
        }
    }
    units
}

/// Give all of a word one level. The algorithm would set an Arabic comma or an
/// Arabic number apart from the word it touches, and egui has shaped them
/// together.
fn keep_words_whole(bidi: &mut BidiInfo, units: &[Unit]) {
    for word in units.iter().filter(|unit| unit.is_word) {
        let levels = &mut bidi.levels[word.range.clone()];
        if let Some(level) = levels.iter().find(|level| level.is_rtl()).copied() {
            levels.fill(level);
        }
    }
}

/// A unit's place in its row's units, and whether it is drawn mirrored.
type Placed = (usize, bool);

/// A row's units from left to right.
fn visual_order(bidi: &BidiInfo, paragraph: &ParagraphInfo, units: &[Unit]) -> Vec<Placed> {
    let (Some(first), Some(last)) = (units.first(), units.last()) else {
        return Vec::new();
    };
    let (levels, runs) = bidi.visual_runs(paragraph, first.range.start..last.range.end);
    let mut order = Vec::new();
    for run in runs {
        let right_to_left = levels[run.start].is_rtl();
        let from = order.len();
        for (at, unit) in units.iter().enumerate() {
            if run.contains(&unit.range.start) {
                let mirrored = right_to_left && is_mirrored(&bidi.text[unit.range.clone()]);
                order.push((at, mirrored));
            }
        }
        if right_to_left {
            order[from..].reverse();
        }
    }
    order
}

fn is_mirrored(unit: &str) -> bool {
    matches!(
        unit,
        "(" | ")" | "[" | "]" | "{" | "}" | "<" | ">" | "«" | "»" | "‹" | "›"
    )
}

fn move_units(
    row: &mut Row,
    line: &str,
    units: &[Unit],
    glyphs: &[Unit],
    order: &[Placed],
    pixels_per_point: f32,
) {
    let starts: Vec<f32> = row.glyphs.iter().map(|g| g.pos.x).collect();
    let right = row.glyphs.last().map_or(0.0, |g| g.max_x());
    let mut x = starts[0];
    for (at, mirrored) in order {
        let unit = glyphs[*at].range.clone();
        let from = starts[unit.start];
        let to = starts.get(unit.end).copied().unwrap_or(right);
        let shift = ((x - from) * pixels_per_point).round() / pixels_per_point;
        for glyph in &mut row.glyphs[unit] {
            glyph.pos.x += shift;
            if glyph.uv_rect.is_nothing() {
                continue;
            }
            let first = glyph.first_vertex as usize;
            let corners = &mut row.visuals.mesh.vertices[first..first + 4];
            for corner in corners.iter_mut() {
                corner.pos.x += shift;
            }
            if *mirrored {
                let [left_top, right_top, left_bottom, right_bottom] = corners else {
                    continue;
                };
                std::mem::swap(&mut left_top.uv, &mut right_top.uv);
                std::mem::swap(&mut left_bottom.uv, &mut right_bottom.uv);
            }
        }
        x += to - from;
    }
    row.visuals.mesh_bounds = row
        .visuals
        .mesh
        .vertices
        .iter()
        .fold(Rect::NOTHING, |bounds, v| {
            bounds.union(Rect::from_pos(v.pos))
        });
    row.glyphs = one_per_character(row, line, units, glyphs);
}

/// The row's glyphs with a word's replaced by one for each of its characters,
/// which share its width.
///
/// The picture is in the mesh by now and the glyphs only say where a character
/// is. egui finds the text a person selected by counting them, so a word with
/// more glyphs than characters would put every later selection off by the
/// difference.
fn one_per_character(row: &Row, line: &str, units: &[Unit], glyphs: &[Unit]) -> Vec<Glyph> {
    let mut placed = Vec::new();
    for (unit, drawn) in std::iter::zip(units, glyphs) {
        let drawn = &row.glyphs[drawn.range.clone()];
        let text = &line[unit.range.clone()];
        let left = drawn[0].pos.x;
        let width = drawn[drawn.len() - 1].max_x() - left;
        let share = width / text.chars().count() as f32;
        for (nth, chr) in text.chars().enumerate() {
            let mut glyph = drawn[nth.min(drawn.len() - 1)];
            glyph.chr = chr;
            glyph.pos.x = left + share * nth as f32;
            glyph.advance_width = share;
            placed.push(glyph);
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    /// The line as a person sees it: each word's own characters in order.
    fn seen(line: &str) -> String {
        let mut bidi = BidiInfo::new(line, None);
        let units = units(line);
        keep_words_whole(&mut bidi, &units);
        visual_order(&bidi, &bidi.paragraphs[0], &units)
            .iter()
            .map(|(at, _)| &line[units[*at].range.clone()])
            .collect()
    }

    #[test]
    fn the_first_word_of_a_right_to_left_line_is_the_rightmost() {
        assert_eq!(seen("אבג דהו זחט"), "זחט דהו אבג");
        assert_eq!(seen("אבג 2024 דהו"), "דהו 2024 אבג");
    }

    #[test]
    fn markup_around_a_right_to_left_text_stays_where_it_is() {
        assert_eq!(seen("<text>אבג דהו</text> end"), "<text>דהו אבג</text> end");
    }

    #[test]
    fn a_left_to_right_line_is_untouched() {
        assert_eq!(seen("one (two) three"), "one (two) three");
    }

    /// egui's own fonts have no Hebrew, so a Latin row stands in for one, with
    /// the extra glyph that egui adds to a word it shaped from the right.
    #[test]
    fn a_laid_out_text_is_moved_and_still_counts_its_characters() {
        let context = egui::Context::default();
        let mut laid_out = None;
        let mut output = context.run_ui(Default::default(), |ui| {
            laid_out = Some(ui.fonts_mut(|fonts| {
                fonts.layout(
                    "abc (def)\nplain".to_owned(),
                    egui::FontId::monospace(12.0),
                    egui::Color32::WHITE,
                    f32::INFINITY,
                )
            }));
        });
        output.textures_delta.clear();
        let mut galley = Arc::unwrap_or_clone(laid_out.expect("a pass ran"));
        let hebrew = "אבג (דהו)";
        Arc::make_mut(&mut galley.job).text = format!("{hebrew}\nplain");
        let row = Arc::make_mut(&mut galley.rows[0].row);
        for (glyph, c) in std::iter::zip(&mut row.glyphs, hebrew.chars()) {
            glyph.chr = c;
        }
        let mut extra = row.glyphs[2];
        extra.pos.x = extra.max_x();
        extra.advance_width = 0.0;
        extra.uv_rect = Default::default();
        row.glyphs.insert(3, extra);

        let galley = in_reading_order(&galley);
        let characters = |row: usize| -> String {
            let glyphs = &galley.rows[row].row.glyphs;
            glyphs.iter().map(|g| g.chr).collect()
        };
        assert_eq!(characters(0), hebrew);
        assert_eq!(characters(1), "plain");
        let x = |at: usize| galley.rows[0].row.glyphs[at].pos.x;
        assert!(x(8) < x(5) && x(5) < x(4) && x(4) < x(3) && x(3) < x(0));
    }
}
