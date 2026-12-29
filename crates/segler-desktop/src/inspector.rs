//! The structure pane, the element editor, and the problems list. Each
//! reads a view-model from the session and hands back commands; none of
//! them touches the document.
//!
//! Author: David M. Anderson
//! Built with AI assistance (Claude, Anthropic)

use std::collections::HashSet;
use std::sync::Arc;

use eframe::egui::{self, Align};
use potext::fill;

use crate::i18n::t;
use segler_core::doclang::Kind;
use segler_core::otsl::{CellKind, Grid};
use segler_core::session::{Command, ElementView, PageView, Session, TextTarget};
use segler_core::tree::ElementId;
use segler_core::validate::Edition;
use segler_core::validate::Finding;

use crate::document::{cell_kind_name, field_layouter};
use crate::page::color_for;
use crate::right_to_left::ordered;

/// What a pane asked for this frame.
#[derive(Default)]
pub struct Requests {
    pub select: Option<Option<ElementId>>,
    pub commands: Vec<Command>,
    pub remove: Option<ElementId>,
    pub go_to_page: Option<usize>,
}

/// What a heading's `level` may be. `xs:positiveInteger` in the schema, with no
/// upper bound: `spec.md` is the authority on the format and this repository
/// does not amend it.
const LEVELS: std::ops::RangeInclusive<u32> = 1..=u32::MAX;

/// The level the element pane shows for a heading.
///
/// A heading whose `level` the document spells wrongly is one of the things
/// this application exists to correct, so a level outside the range really
/// turns up and the field has to show *something* for it. It shows the nearest
/// level it can, and that substitution must never reach the document.
///
/// 0.1.0 let it. The field's range was `1..=6` and `before` was read from the
/// unclamped value, so egui's own clamp arrived looking exactly like a typed
/// edit. Two things followed, both measured on 2026-09-09 against the build in
/// review. Clicking the validation finding that reports `level="0"` — the one
/// path anybody reaches such a heading by — set the level to 1, marked the
/// document modified and made the finding disappear. And `level="8"`, which is
/// valid DocLang and carries no finding at all, became `level="6"` the moment
/// the heading was selected, on a document the window went on calling valid.
/// Selecting an element is not an edit, and an editor that promises the file
/// back with nothing else changed cannot have one.
fn heading_level(attrs: &[(String, String)]) -> u32 {
    attrs
        .iter()
        .find(|(n, _)| n == "level")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(1)
        .max(*LEVELS.start())
}

/// The structure tree of the current page.
/// The structure tree of the current page. A picture's inner rows, the
/// words a model read inside a figure, fold under the picture by default:
/// the image already shows them, and forty one-word rows would push the
/// page's paragraphs out of sight. A picture opens itself when the
/// selection lands inside it.
pub fn structure(
    ui: &mut egui::Ui,
    page: &PageView,
    selected: Option<ElementId>,
    scroll_to_selection: bool,
    expanded: &mut HashSet<ElementId>,
    out: &mut Requests,
) {
    ui.heading(t("Structure"));
    ui.add_space(4.0);

    // Which picture each row sits under, if any, so a selection inside a
    // folded picture can open it before the rows draw.
    let mut owner: Vec<Option<ElementId>> = Vec::with_capacity(page.rows.len());
    let mut open_picture: Option<(ElementId, usize)> = None;
    for row in &page.rows {
        if let Some((_, depth)) = open_picture {
            if row.depth <= depth {
                open_picture = None;
            }
        }
        owner.push(open_picture.map(|(id, _)| id));
        if row.kind == Kind::Picture {
            open_picture = Some((row.id, row.depth));
        }
    }
    if let Some(sel) = selected {
        if let Some(i) = page.rows.iter().position(|r| r.id == sel) {
            if let Some(pic) = owner[i] {
                expanded.insert(pic);
            }
        }
    }
    let has_children = |i: usize| {
        page.rows
            .get(i + 1)
            .is_some_and(|next| next.depth > page.rows[i].depth)
    };

    egui::ScrollArea::vertical()
        .id_salt("structure")
        .show(ui, |ui| {
            if page.rows.is_empty() {
                ui.weak(t("Nothing on this page."));
            }
            for (i, row) in page.rows.iter().enumerate() {
                if owner[i].is_some_and(|pic| !expanded.contains(&pic)) {
                    continue;
                }
                let is_selected = selected == Some(row.id);
                let mut tag = row.kind.name().to_owned();
                if let Some(d) = &row.detail {
                    tag.push_str(&format!(" {d}"));
                }
                let text = egui::RichText::new(&tag)
                    .color(color_for(row.kind))
                    .strong();
                ui.horizontal(|ui| {
                    ui.add_space(12.0 * row.depth as f32);
                    if row.kind == Kind::Picture && has_children(i) {
                        let open = expanded.contains(&row.id);
                        // Drawn, not typed: the default font has no triangle glyph.
                        let (rect, response) =
                            ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::click());
                        let c = rect.center();
                        let points = if open {
                            vec![
                                c + egui::vec2(-4.0, -2.0),
                                c + egui::vec2(4.0, -2.0),
                                c + egui::vec2(0.0, 3.0),
                            ]
                        } else {
                            vec![
                                c + egui::vec2(-2.0, -4.0),
                                c + egui::vec2(3.0, 0.0),
                                c + egui::vec2(-2.0, 4.0),
                            ]
                        };
                        ui.painter().add(egui::Shape::convex_polygon(
                            points,
                            ui.visuals().weak_text_color(),
                            egui::Stroke::NONE,
                        ));
                        if response
                            .on_hover_text(if open {
                                t("Fold the picture's inner elements")
                            } else {
                                t("Show the picture's inner elements")
                            })
                            .clicked()
                        {
                            if open {
                                expanded.remove(&row.id);
                            } else {
                                expanded.insert(row.id);
                            }
                        }
                    }
                    let response = ui.selectable_label(is_selected, text);
                    let excerpt = ui.add(
                        egui::Label::new(weak(ui, &row.excerpt, egui::TextWrapMode::Truncate))
                            .sense(egui::Sense::click()),
                    );
                    if response.clicked() || excerpt.clicked() {
                        out.select = Some(Some(row.id));
                    }
                    if is_selected
                        && scroll_to_selection
                        && !ui.clip_rect().contains_rect(response.rect)
                    {
                        // A jump, not an animation: the animated scroll renders the
                        // tree at fractional offsets for a few frames, and text drawn
                        // there comes out blurred, which reads as a flash on whichever
                        // row lands on the seam.
                        response.scroll_to_me_animation(
                            Some(Align::Center),
                            egui::style::ScrollAnimation::none(),
                        );
                    }
                });
            }
        });
}

/// Edit buffers for the selected element, reloaded when the selection
/// changes so that a half-typed value is not lost to a redraw.
#[derive(Default)]
pub struct Editor {
    for_element: Option<ElementId>,
    text: String,
    label: String,
    bounds: Vec<i64>,
}

impl Editor {
    fn load(&mut self, session: &Session, view: &ElementView) {
        self.for_element = Some(view.id);
        // The markup where the body carries formatting that can be spelled as
        // tags, so this box and the document pane's in-place field hold the
        // same string and mean the same thing by it.
        self.text = session
            .field_text(TextTarget::Body(view.id))
            .unwrap_or_else(|| view.body_text.clone());
        self.label = view.label.clone().unwrap_or_default();
        self.bounds = view.bounds.clone().unwrap_or_else(|| vec![0; 4]);
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        view: Option<&ElementView>,
        cell: Option<(ElementId, usize, usize)>,
        out: &mut Requests,
    ) {
        ui.heading(t("Element"));
        ui.add_space(4.0);
        let Some(view) = view else {
            self.for_element = None;
            ui.weak(t("Select an element on the page or in the structure."));
            return;
        };
        if self.for_element != Some(view.id) {
            self.load(session, view);
        }
        let id = view.id;
        let (width, height) = session.view().resolution;

        egui::ScrollArea::vertical()
            .id_salt("editor")
            .show(ui, |ui| {
                egui::Grid::new("element-grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(t("Kind"));
                        match view.kind {
                            Some(k) => {
                                ui.label(
                                    egui::RichText::new(k.name()).color(color_for(k)).strong(),
                                );
                            }
                            None => {
                                ui.label(&view.name);
                            }
                        }
                        ui.end_row();

                        ui.label(t("Path"));
                        ui.monospace(&view.path);
                        ui.end_row();

                        if matches!(view.kind, Some(Kind::Heading | Kind::FieldHeading)) {
                            ui.label(t("Level"));
                            let mut level = heading_level(&view.attrs);
                            // Taken from the value the field is *given*, so that
                            // bringing a level from outside the range inside it
                            // reads as the refusal it is rather than as a new
                            // value. `heading_level` says what that cost.
                            let before = level;
                            let r =
                                ui.add(egui::DragValue::new(&mut level).range(LEVELS).speed(0.1));
                            // A dragged value arrives when the drag stops and a
                            // typed one when the field loses focus, the same as
                            // the box below; neither fires on the frame the
                            // field is first drawn, which is the frame a clamp
                            // would happen on.
                            if (r.drag_stopped() || r.lost_focus()) && level != before {
                                out.commands.push(Command::SetAttr {
                                    id,
                                    name: "level".into(),
                                    value: Some(level.to_string()),
                                });
                            }
                            ui.end_row();
                        }

                        let class_values: Option<&[&str]> = match view.kind {
                            Some(Kind::List) => Some(&["unordered", "ordered"]),
                            Some(Kind::Picture) => Some(&["undefined", "chart"]),
                            Some(Kind::Value) => Some(&["read_only", "fillable"]),
                            _ => None,
                        };
                        if let Some(values) = class_values {
                            ui.label(t("Class"));
                            let current = view
                                .attrs
                                .iter()
                                .find(|(n, _)| n == "class")
                                .map(|(_, v)| v.as_str())
                                .unwrap_or(values[0]);
                            egui::ComboBox::from_id_salt("class")
                                .selected_text(current)
                                .show_ui(ui, |ui| {
                                    for v in values {
                                        if ui.selectable_label(current == *v, *v).clicked()
                                            && current != *v
                                        {
                                            out.commands.push(Command::SetAttr {
                                                id,
                                                name: "class".into(),
                                                value: Some((*v).to_owned()),
                                            });
                                        }
                                    }
                                });
                            ui.end_row();
                        }

                        if view.kind.is_some_and(Kind::is_semantic) {
                            ui.label(t("Label"));
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.label).hint_text(t("none")),
                            );
                            if r.lost_focus()
                                && self.label.trim() != view.label.as_deref().unwrap_or("")
                            {
                                let value = self.label.trim();
                                out.commands.push(Command::SetLabel {
                                    id,
                                    value: (!value.is_empty()).then(|| value.to_owned()),
                                });
                            }
                            ui.end_row();

                            ui.label(t("Layer"));
                            egui::ComboBox::from_id_salt("layer")
                                .selected_text(&view.layer)
                                .show_ui(ui, |ui| {
                                    for v in ["body", "background", "furniture"] {
                                        if ui.selectable_label(view.layer == v, v).clicked()
                                            && view.layer != v
                                        {
                                            out.commands.push(Command::SetLayer {
                                                id,
                                                value: (v != "body").then(|| v.to_owned()),
                                            });
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(t("Box"));
                            ui.horizontal(|ui| {
                                let mut changed = false;
                                // Only from 0.12 may a point be off the page.
                                let on_page = session.edition() < Edition::V0_12;
                                ui.vertical(|ui| {
                                    for row in self.bounds.chunks_mut(4) {
                                        ui.horizontal(|ui| {
                                            for (i, v) in row.iter_mut().enumerate() {
                                                let axis = if i % 2 == 0 { width } else { height };
                                                let range = if on_page {
                                                    0..=i64::from(axis) - 1
                                                } else {
                                                    i64::from(i32::MIN)..=i64::from(i32::MAX)
                                                };
                                                let r =
                                                    ui.add(egui::DragValue::new(v).range(range));
                                                // A typed value arrives when the field loses
                                                // focus, a dragged one when the drag stops;
                                                // `changed()` fires on neither frame.
                                                changed |= r.drag_stopped() || r.lost_focus();
                                            }
                                        });
                                    }
                                });
                                if changed && view.bounds.as_ref() != Some(&self.bounds) {
                                    out.commands.push(Command::SetBounds {
                                        id,
                                        bounds: Some(self.bounds.clone()),
                                    });
                                }
                                if view.bounds.is_some() {
                                    if ui.small_button(t("Clear")).clicked() {
                                        out.commands.push(Command::SetBounds { id, bounds: None });
                                    }
                                } else if ui.small_button(t("Add")).clicked() {
                                    out.commands.push(Command::SetBounds {
                                        id,
                                        bounds: Some(vec![
                                            0,
                                            0,
                                            i64::from(width) - 1,
                                            i64::from(height) - 1,
                                        ]),
                                    });
                                }
                            });
                            ui.end_row();
                        }
                    });

                ui.add_space(8.0);
                if view.editable_text {
                    ui.label(t("Text"));
                    let body_font = egui::TextStyle::Body.resolve(ui.style());
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut self.text)
                            .layouter(&mut field_layouter(&body_font))
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    // Text made of parts used to be shown here read-only,
                    // under the heading "Text (from its parts)", and that was
                    // the only place the window said why a formatted
                    // paragraph would not open for typing. It is editable
                    // now; what is left to say is what the tags are, so that
                    // the confirm on committing is not the first anybody
                    // hears of them.
                    // What the box is holding, said once. Tags are shown where
                    // they can be read back exactly; where they cannot, the box
                    // holds the words and the commit is what says what it could
                    // not put back.
                    if !view.plain_text {
                        if session.inline_text(TextTarget::Body(id)).is_some() {
                            ui.weak(
                                "Formatting is shown as tags. Edit them like any \
                                 other text; malformed markup is refused rather \
                                 than written.",
                            );
                        } else {
                            ui.weak(
                                "Made of parts with no inline spelling. What can be \
                                 put back is; what cannot, the commit asks about \
                                 first.",
                            );
                        }
                    }
                    let started_from = session
                        .field_text(TextTarget::Body(id))
                        .unwrap_or_else(|| view.body_text.clone());
                    if r.lost_focus() && self.text != started_from {
                        out.commands.push(Command::SetText {
                            id,
                            text: self.text.clone(),
                        });
                    }
                } else if !view.body_text.is_empty() {
                    // Structure rather than text: a list, a table, a group.
                    // Its parts are edited where they are, and since the
                    // first Windows walkthrough that includes a list's items,
                    // which are edited in the document pane.
                    ui.label(t("Text (from its parts)"));
                    let collapsed = view
                        .body_text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    ui.add(egui::Label::new(weak(
                        ui,
                        &collapsed,
                        egui::TextWrapMode::Wrap,
                    )));
                }

                if let Some((table, row, col)) = cell.filter(|(t, ..)| *t == view.id) {
                    let current = session
                        .document()
                        .find(table)
                        .and_then(|el| Grid::parse(el).at(row, col).map(|c| c.kind));
                    if let Some(current) = current {
                        ui.add_space(8.0);
                        ui.label(fill(
                            t("Cell row {row}, column {column}"),
                            &[
                                ("row", &(row + 1).to_string()),
                                ("column", &(col + 1).to_string()),
                            ],
                        ));
                        egui::ComboBox::from_id_salt("cell-kind")
                            .selected_text(cell_kind_name(current))
                            .show_ui(ui, |ui| {
                                for k in CellKind::ALL {
                                    if ui
                                        .selectable_label(current == k, cell_kind_name(k))
                                        .clicked()
                                        && current != k
                                    {
                                        out.commands.push(Command::SetCellKind {
                                            id: table,
                                            row,
                                            col,
                                            kind: k,
                                        });
                                    }
                                }
                            });
                    }
                }

                ui.add_space(8.0);
                if ui.button(t("Remove element…")).clicked() {
                    out.remove = Some(id);
                }

                ui.add_space(12.0);
                ui.label(t("Markup"));
                let mut markup = view.markup.as_str();
                let code_font = egui::TextStyle::Monospace.resolve(ui.style());
                ui.add(
                    egui::TextEdit::multiline(&mut markup)
                        .code_editor()
                        .layouter(&mut field_layouter(&code_font))
                        .desired_width(f32::INFINITY)
                        .interactive(false),
                );
            });
    }
}

/// A document's own words in the weak colour, right-to-left ones in order.
fn weak(ui: &egui::Ui, text: &str, wrap: egui::TextWrapMode) -> Arc<egui::Galley> {
    let text = egui::WidgetText::from(egui::RichText::new(text).weak());
    let width = ui.available_width();
    ordered(
        ui,
        text.into_galley(ui, Some(wrap), width, egui::TextStyle::Body),
    )
}

/// The problems list: every finding, and a click goes to its element.
pub fn problems(ui: &mut egui::Ui, session: &Session, findings: &[Finding], out: &mut Requests) {
    ui.horizontal(|ui| {
        ui.heading(t("Problems"));
        let defects = findings.iter().filter(|f| f.is_defect()).count();
        if findings.is_empty() {
            ui.weak(t("none; the document is valid"));
        } else if defects == 0 {
            ui.weak(t("the document is valid"));
        } else {
            ui.weak(format!("{defects}"));
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("problems")
        .max_height(140.0)
        .show(ui, |ui| {
            for f in findings {
                let line = format!("{} {}  {}", f.layer, f.rule, f.path);
                let r = ui.add(
                    egui::Label::new(egui::RichText::new(&line).monospace())
                        .sense(egui::Sense::click()),
                );
                ui.add(egui::Label::new(egui::RichText::new(&f.message).weak()).wrap());
                if r.clicked() {
                    out.select = Some(Some(f.element));
                    out.go_to_page = session.page_of(f.element);
                }
                ui.add_space(4.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::heading_level;

    fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// The schema's default: a heading with no `level` is a level-1 heading.
    #[test]
    fn a_missing_level_reads_as_one() {
        assert_eq!(heading_level(&attrs(&[])), 1);
        assert_eq!(heading_level(&attrs(&[("label", "x")])), 1);
    }

    #[test]
    fn a_level_inside_the_range_is_itself() {
        for n in [1u32, 2, 6, 7, 40] {
            assert_eq!(heading_level(&attrs(&[("level", &n.to_string())])), n);
        }
    }

    /// Would catch the defect this function was written for. The pane cannot
    /// show a zero, so it shows one; what matters is that the caller can tell
    /// that substitution from an edit, which it does by comparing against what
    /// this returned rather than against what the document said.
    #[test]
    fn a_level_below_the_range_is_shown_as_the_nearest_one() {
        assert_eq!(heading_level(&attrs(&[("level", "0")])), 1);
    }

    /// A level too large for the field, and a level that is not a number at
    /// all, are the same kind of thing: unshowable, and not an edit.
    #[test]
    fn an_unreadable_level_reads_as_one() {
        assert_eq!(heading_level(&attrs(&[("level", "two")])), 1);
        assert_eq!(heading_level(&attrs(&[("level", "-3")])), 1);
        assert_eq!(heading_level(&attrs(&[("level", "")])), 1);
    }

    /// `level="8"` is valid DocLang and carried no finding, and 0.1.0 rewrote
    /// it to 6 on selection because the field's range stopped there. The range
    /// is the schema's now, so eight is eight.
    #[test]
    fn a_deep_level_is_left_alone() {
        assert_eq!(heading_level(&attrs(&[("level", "8")])), 8);
        assert_eq!(heading_level(&attrs(&[("level", "99")])), 99);
    }
}
