//! The document pane: the tree rendered as a reader would see it, and
//! edited in place.
//!
//! Every block the session hands over is drawn in its own shape: headings
//! by level, paragraphs from their runs, lists with their markers, tables as
//! a grid, pictures from their `src`, code and formulas set apart. A click
//! selects a block; a second click on a block whose text is plain opens it
//! for typing, in a field where the text was, and the field commits when it
//! is left. Nothing here touches the tree: the pane draws view-models and
//! hands back commands.
//!
//! Author: David M. Anderson
//! Built with AI assistance (Claude, Anthropic)

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align, Color32, FontId, Galley, Key, Sense, Stroke, StrokeKind, TextFormat,
    TextureHandle, TextureOptions, Vec2,
};
use potext::fill;
use segler_core::blocks::{Block, CellBlock, Cue, Run, Style};
use segler_core::doclang::Kind;
use segler_core::otsl::CellKind;
use segler_core::session::{Command, Session, TextTarget};
use segler_core::tree::ElementId;

use crate::i18n::t;

use crate::page::color_for;
use crate::right_to_left::ordered;

/// What the pane asked for this frame.
#[derive(Default)]
pub struct Actions {
    pub select: Option<Option<ElementId>>,
    pub select_cell: Option<(ElementId, usize, usize)>,
    pub commands: Vec<Command>,
}

/// What is being typed into, and what has been typed so far.
struct Editing {
    target: Target,
    buffer: String,
    started_from: String,
    /// The field takes focus on its first frame.
    fresh: bool,
}

impl Editing {
    fn new(target: Target, buffer: String) -> Editing {
        Editing {
            target,
            started_from: buffer.clone(),
            buffer,
            fresh: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Element(ElementId),
    Cell(ElementId, usize, usize),
    /// A list item, by the list's id and the item's position from zero. An
    /// `ldiv` is an empty separator and the item's content is the siblings
    /// after it, so there is no element to name here - the same reason
    /// `Cell` carries a row and a column.
    Item(ElementId, usize),
    Turn(ElementId, usize, usize),
    Times(ElementId, usize),
}

#[derive(Default)]
pub struct DocumentPane {
    editing: Option<Editing>,
    /// Decoded picture textures by `src` URI; `None` where decoding failed.
    pictures: HashMap<String, Option<TextureHandle>>,
}

/// The selection as the pane needs it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub element: Option<ElementId>,
    pub cell: Option<(ElementId, usize, usize)>,
}

impl DocumentPane {
    pub fn forget(&mut self) {
        self.editing = None;
        self.pictures.clear();
    }

    /// Stop any in-place edit without committing it.
    pub fn cancel_edit(&mut self) {
        self.editing = None;
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        blocks: &[Block],
        selection: Selection,
        scroll_to_selection: bool,
    ) -> Actions {
        let mut actions = Actions::default();
        egui::ScrollArea::vertical()
            .id_salt("document")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(820.0));
                ui.add_space(12.0);
                let mut cx = Cx {
                    session,
                    selection,
                    scroll_to_selection,
                    actions: &mut actions,
                    editing: &mut self.editing,
                    pictures: &mut self.pictures,
                };
                for block in blocks {
                    cx.block(ui, block);
                    ui.add_space(8.0);
                }
                ui.add_space(40.0);
            });
        actions
    }
}

/// Everything a block needs while it draws.
struct Cx<'a> {
    session: &'a Session,
    selection: Selection,
    scroll_to_selection: bool,
    actions: &'a mut Actions,
    editing: &'a mut Option<Editing>,
    pictures: &'a mut HashMap<String, Option<TextureHandle>>,
}

impl Cx<'_> {
    fn block(&mut self, ui: &mut egui::Ui, block: &Block) {
        match block {
            Block::Heading {
                id, level, runs, ..
            } => {
                let size = match level {
                    1 => 26.0,
                    2 => 22.0,
                    3 => 19.0,
                    _ => 16.5,
                };
                let base = style(true, false);
                self.text_block(
                    ui,
                    *id,
                    runs,
                    FontId::proportional(size),
                    base,
                    None,
                    Kind::Heading,
                );
            }
            Block::Paragraph {
                id,
                kind,
                runs,
                blocks,
                ..
            } => {
                let (font, base, color) = match kind {
                    Kind::PageHeader | Kind::PageFooter | Kind::Footnote => (
                        FontId::proportional(12.5),
                        Style::default(),
                        Some(ui.visuals().weak_text_color()),
                    ),
                    Kind::Caption => {
                        let s = style(false, true);
                        (
                            FontId::proportional(13.5),
                            s,
                            Some(ui.visuals().weak_text_color()),
                        )
                    }
                    Kind::Key => {
                        let s = style(true, false);
                        (FontId::proportional(15.0), s, None)
                    }
                    _ => (FontId::proportional(15.0), Style::default(), None),
                };
                self.text_block(ui, *id, runs, font, base, color, *kind);
                if !blocks.is_empty() {
                    ui.indent(("para", id), |ui| {
                        for b in blocks {
                            self.block(ui, b);
                        }
                    });
                }
            }
            Block::List { id, ordered, items } => {
                let selected = self.selection.element == Some(*id);
                let (response, _) = framed(ui, *id, selected, color_for(Kind::List), |ui| {
                    for (n, item) in items.iter().enumerate() {
                        ui.horizontal_top(|ui| {
                            let marker = item.marker.clone().unwrap_or_else(|| {
                                if *ordered {
                                    format!("{}.", n + 1)
                                } else {
                                    "•".to_owned()
                                }
                            });
                            ui.add_sized(
                                [28.0, 18.0],
                                egui::Label::new(egui::RichText::new(marker).size(15.0)),
                            );
                            ui.vertical(|ui| {
                                // An item edits in place like a paragraph,
                                // and until 0.1.0's first walkthrough it did
                                // not: the runs were drawn as a bare label
                                // with no click sense at all, so a misread
                                // line in a list was the one line in a
                                // document that could not be corrected.
                                let target = Target::Item(*id, n);
                                if self.editing.as_ref().is_some_and(|e| e.target == target) {
                                    let list = *id;
                                    self.editor(ui, FontId::proportional(15.0), move |text| {
                                        Command::SetListItemText {
                                            id: list,
                                            item: n,
                                            text,
                                        }
                                    });
                                    return;
                                }
                                if !item.runs.is_empty() {
                                    let text = layout(
                                        ui,
                                        &item.runs,
                                        FontId::proportional(15.0),
                                        Style::default(),
                                        ui.visuals().text_color(),
                                        ui.available_width(),
                                    );
                                    let label =
                                        ui.add(egui::Label::new(text).wrap().sense(Sense::click()));
                                    // The `ldiv` is what the tree and the
                                    // element pane know an item by, so a
                                    // click selects that rather than the list.
                                    if label.clicked() {
                                        self.actions.select = Some(Some(item.id));
                                        self.actions.select_cell = None;
                                    }
                                    if label.double_clicked() {
                                        let buffer = self.buffer_for(
                                            TextTarget::Item { id: *id, item: n },
                                            || runs_text(&item.runs),
                                        );
                                        *self.editing = Some(Editing::new(target, buffer));
                                    }
                                }
                                for b in &item.blocks {
                                    self.block(ui, b);
                                }
                            });
                        });
                    }
                });
                self.select_on_click(ui, &response, *id);
            }
            Block::Table {
                id,
                kind,
                captions,
                rows,
                cols,
                cells,
            } => {
                let selected = self.selection.element == Some(*id);
                for c in captions {
                    let s = style(false, true);
                    let text = layout(
                        ui,
                        c,
                        FontId::proportional(13.5),
                        s,
                        ui.visuals().weak_text_color(),
                        ui.available_width(),
                    );
                    ui.add(egui::Label::new(text).wrap());
                }
                let (response, _) = framed(ui, *id, selected, color_for(*kind), |ui| {
                    self.table(ui, *id, *rows, *cols, cells);
                });
                self.select_on_click(ui, &response, *id);
            }
            Block::Picture {
                id,
                src,
                captions,
                blocks,
                ..
            } => {
                let selected = self.selection.element == Some(*id);
                let (response, _) = framed(ui, *id, selected, color_for(Kind::Picture), |ui| {
                    match src.as_deref().and_then(|s| self.picture(ui.ctx(), s)) {
                        Some(tex) => {
                            let [w, h] = tex.size();
                            let width = ui.available_width().min(w as f32);
                            let size = Vec2::new(width, width * h as f32 / w.max(1) as f32);
                            ui.add(egui::Image::from_texture((tex.id(), size)));
                        }
                        None => {
                            let label = match src {
                                Some(s) => fill(t("picture: {src}"), &[("src", s)]),
                                None => t("picture").to_owned(),
                            };
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 80.0),
                                Sense::hover(),
                            );
                            ui.painter().rect_stroke(
                                rect,
                                4.0,
                                Stroke::new(1.0, ui.visuals().weak_text_color()),
                                StrokeKind::Inside,
                            );
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                label,
                                FontId::proportional(13.0),
                                ui.visuals().weak_text_color(),
                            );
                            // Without an image, the text the model found
                            // inside is all there is to show.
                            for b in blocks {
                                self.block(ui, b);
                            }
                        }
                    }
                    for c in captions {
                        let s = style(false, true);
                        let text = layout(
                            ui,
                            c,
                            FontId::proportional(13.5),
                            s,
                            ui.visuals().weak_text_color(),
                            ui.available_width(),
                        );
                        ui.add(egui::Label::new(text).wrap());
                    }
                });
                self.select_on_click(ui, &response, *id);
            }
            Block::Code {
                id, language, text, ..
            } => {
                let selected = self.selection.element == Some(*id);
                if let Some(l) = language {
                    ui.small(l);
                }
                let (response, label) = framed(ui, *id, selected, color_for(Kind::Code), |ui| {
                    self.mono_block(ui, *id, text, false)
                });
                self.select_on_click(ui, &response, *id);
                if label.is_some_and(|l| l.clicked()) {
                    self.actions.select = Some(Some(*id));
                }
            }
            Block::Formula { id, text, .. } => {
                let selected = self.selection.element == Some(*id);
                let (response, label) = framed(ui, *id, selected, color_for(Kind::Formula), |ui| {
                    self.mono_block(ui, *id, text, true)
                });
                self.select_on_click(ui, &response, *id);
                if label.is_some_and(|l| l.clicked()) {
                    self.actions.select = Some(Some(*id));
                }
            }
            Block::Container { id, kind, blocks } => {
                let selected = self.selection.element == Some(*id);
                let (response, _) = framed(ui, *id, selected, color_for(*kind), |ui| {
                    ui.small(kind.name());
                    for b in blocks {
                        self.block(ui, b);
                    }
                });
                self.select_on_click(ui, &response, *id);
            }
            Block::Track { id, cover, cues } => {
                let selected = self.selection.element == Some(*id);
                let (response, _) = framed(ui, *id, selected, color_for(Kind::Track), |ui| {
                    for recording in self.session.recordings_of(*id) {
                        ui.weak(fill(t("recording: {name}"), &[("name", &recording.name)]));
                    }
                    if let Some(src) = cover {
                        self.thumbnail(ui, src);
                    }
                    let timed = cues.iter().any(|cue| !cue.start.is_empty());
                    for (n, cue) in cues.iter().enumerate() {
                        self.cue(ui, *id, n, cue, timed);
                    }
                });
                self.select_on_click(ui, &response, *id);
            }
            Block::PageBreak => {
                ui.separator();
            }
            Block::Other { id, name, runs } => {
                let selected = self.selection.element == Some(*id);
                let (response, _) =
                    framed(ui, *id, selected, ui.visuals().weak_text_color(), |ui| {
                        ui.small(format!("<{name}>"));
                        let text = layout(
                            ui,
                            runs,
                            FontId::proportional(15.0),
                            Style::default(),
                            ui.visuals().text_color(),
                            ui.available_width(),
                        );
                        ui.add(egui::Label::new(text).wrap());
                    });
                self.select_on_click(ui, &response, *id);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text_block(
        &mut self,
        ui: &mut egui::Ui,
        id: ElementId,
        runs: &[Run],
        font: FontId,
        base: Style,
        color: Option<Color32>,
        kind: Kind,
    ) {
        let selected = self.selection.element == Some(id);
        let target = Target::Element(id);
        if self.editing.as_ref().is_some_and(|e| e.target == target) {
            self.editor(ui, font, |text| Command::SetText { id, text });
            return;
        }
        let color = color.unwrap_or(ui.visuals().text_color());
        let text = layout(ui, runs, font, base, color, ui.available_width() - 12.0);
        let (response, label) = framed(ui, id, selected, color_for(kind), |ui| {
            let text = if runs.is_empty() {
                egui::WidgetText::from(egui::RichText::new(t("(empty)")).weak().italics())
            } else {
                text.into()
            };
            ui.add(egui::Label::new(text).wrap().sense(Sense::click()))
        });
        self.select_on_click(ui, &response, id);
        if label.clicked() {
            self.actions.select = Some(Some(id));
            self.actions.select_cell = None;
        }
        if response.double_clicked() || label.double_clicked() {
            let buffer = self.buffer_for(TextTarget::Body(id), String::new);
            *self.editing = Some(Editing::new(target, buffer));
        }
    }

    fn mono_block(
        &mut self,
        ui: &mut egui::Ui,
        id: ElementId,
        text: &str,
        italic: bool,
    ) -> Option<egui::Response> {
        let target = Target::Element(id);
        if self.editing.as_ref().is_some_and(|e| e.target == target) {
            self.editor(ui, FontId::monospace(13.5), |text| Command::SetText {
                id,
                text,
            });
            return None;
        }
        let mut rich = egui::RichText::new(text).monospace();
        if italic {
            rich = rich.italics();
        }
        let response = ui.add(egui::Label::new(rich).wrap().sense(Sense::click()));
        if response.double_clicked() {
            let buffer = self.buffer_for(TextTarget::Body(id), || text.to_owned());
            *self.editing = Some(Editing::new(target, buffer));
        }
        Some(response)
    }

    /// What an edit field starts from.
    ///
    /// The markup where the body carries formatting that can be spelled as
    /// tags, so that `The <bold>western approaches</bold> are wide` is what a
    /// person sees and edits and nothing can be lost; the plain words
    /// otherwise, which is every ordinary line and is why an angle bracket
    /// needs no escaping in one.
    fn buffer_for(&self, target: TextTarget, plain: impl FnOnce() -> String) -> String {
        self.session.field_text(target).unwrap_or_else(plain)
    }

    /// The in-place text field. Commits on losing focus, cancels on Escape.
    fn editor(&mut self, ui: &mut egui::Ui, font: FontId, make: impl FnOnce(String) -> Command) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        let response = ui.add(
            egui::TextEdit::multiline(&mut editing.buffer)
                .layouter(&mut field_layouter(&font))
                .font(font.clone())
                .desired_width(f32::INFINITY)
                .desired_rows(1),
        );
        if editing.fresh {
            response.request_focus();
            editing.fresh = false;
            return;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            *self.editing = None;
            return;
        }
        if response.lost_focus() {
            if let Some(done) = self.editing.take() {
                if done.buffer != done.started_from {
                    self.actions.commands.push(make(done.buffer));
                }
            }
        }
    }

    fn table(
        &mut self,
        ui: &mut egui::Ui,
        id: ElementId,
        rows: usize,
        cols: usize,
        cells: &[CellBlock],
    ) {
        if rows == 0 || cols == 0 {
            ui.weak(t("(empty table)"));
            return;
        }
        let col_w = (ui.available_width() / cols as f32).max(40.0);
        for r in 0..rows {
            // Draw the row's cells at fixed widths, then paint borders and
            // fills to the row's full height, so the grid holds its columns
            // whatever a cell contains.
            let mut drawn: Vec<(egui::Rect, Option<&CellBlock>)> = Vec::new();
            // Fills go under the text, so their slots in the paint list are
            // reserved before the row draws and filled in after it.
            let slots: Vec<egui::layers::ShapeIdx> = (0..cols)
                .map(|_| ui.painter().add(egui::Shape::Noop))
                .collect();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let mut c = 0;
                while c < cols {
                    let cell = cells.iter().find(|cell| cell.row == r && cell.col == c);
                    let span = cell.map_or(1, |cell| cell.colspan.max(1));
                    let w = col_w * span as f32;
                    let inner = ui.allocate_ui_with_layout(
                        Vec2::new(w, 0.0),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(w);
                            match cell {
                                Some(cell) => self.cell(ui, id, cell, w),
                                None => {
                                    ui.allocate_space(Vec2::new(w, 24.0));
                                }
                            }
                        },
                    );
                    drawn.push((inner.response.rect, cell));
                    c += span;
                }
            });
            let bottom = drawn
                .iter()
                .map(|(rect, _)| rect.bottom())
                .fold(f32::MIN, f32::max);
            let painter = ui.painter();
            for (n, (rect, cell)) in drawn.iter().enumerate() {
                let full = egui::Rect::from_min_max(rect.min, egui::Pos2::new(rect.max.x, bottom));
                let fill = match cell {
                    Some(cell) if self.selection.cell == Some((id, cell.row, cell.col)) => {
                        ui.visuals().selection.bg_fill.gamma_multiply(0.35)
                    }
                    // The faint background is invisible against a dark panel;
                    // the inactive-widget fill reads in both themes.
                    Some(cell) if cell.kind.is_header() => ui.visuals().widgets.inactive.bg_fill,
                    Some(_) => Color32::TRANSPARENT,
                    None => ui.visuals().faint_bg_color.gamma_multiply(0.5),
                };
                if fill != Color32::TRANSPARENT {
                    if let Some(slot) = slots.get(n) {
                        painter.set(*slot, egui::Shape::rect_filled(full, 0.0, fill));
                    }
                }
                painter.rect_stroke(
                    full,
                    0.0,
                    Stroke::new(1.0, ui.visuals().weak_text_color().gamma_multiply(0.5)),
                    StrokeKind::Inside,
                );
            }
        }
    }

    /// One cell's content, drawn at the cell's width. The text is the
    /// clickable thing, so it sits above the table's frame in the hit test.
    fn cell(&mut self, ui: &mut egui::Ui, table: ElementId, cell: &CellBlock, width: f32) {
        let target = Target::Cell(table, cell.row, cell.col);
        let pad = 4.0;
        ui.add_space(pad);
        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(width - 2.0 * pad);
                if self.editing.as_ref().is_some_and(|e| e.target == target) {
                    let (t, r, c) = (table, cell.row, cell.col);
                    self.editor(ui, FontId::proportional(14.0), move |text| {
                        Command::SetCellText {
                            id: t,
                            row: r,
                            col: c,
                            text,
                        }
                    });
                    return;
                }
                let base = style(cell.kind.is_header(), false);
                let text = layout(
                    ui,
                    &cell.runs,
                    FontId::proportional(14.0),
                    base,
                    ui.visuals().text_color(),
                    ui.available_width(),
                );
                let text: egui::WidgetText = if cell.runs.is_empty() && cell.blocks.is_empty() {
                    egui::RichText::new(" ").size(14.0).into()
                } else {
                    text.into()
                };
                let response = ui.add_sized(
                    Vec2::new(ui.available_width(), 16.0),
                    egui::Label::new(text).wrap().sense(Sense::click()),
                );
                if response.clicked() {
                    self.actions.select = Some(Some(table));
                    self.actions.select_cell = Some((table, cell.row, cell.col));
                }
                if response.double_clicked() {
                    let buffer = self.buffer_for(
                        TextTarget::Cell {
                            id: table,
                            row: cell.row,
                            col: cell.col,
                        },
                        || {
                            cell.runs
                                .iter()
                                .map(|r| r.text.as_str())
                                .collect::<String>()
                        },
                    );
                    *self.editing = Some(Editing::new(target, buffer));
                }
                for b in &cell.blocks {
                    self.block(ui, b);
                }
            });
        });
        ui.add_space(pad);
    }

    fn cue(&mut self, ui: &mut egui::Ui, track: ElementId, n: usize, cue: &Cue, timed: bool) {
        if let Some((chapter, runs)) = &cue.chapter {
            ui.add_space(6.0);
            let chapter = *chapter;
            self.editable_runs(
                ui,
                Target::Element(chapter),
                TextTarget::Body(chapter),
                chapter,
                runs,
                FontId::proportional(17.0),
                Style::default(),
                move |text| Command::SetText { id: chapter, text },
            );
        }
        ui.horizontal_top(|ui| {
            let time = match &cue.end {
                Some(end) => format!("{} – {end}", cue.start),
                None => cue.start.clone(),
            };
            let target = Target::Times(track, n);
            let editing = self.editing.as_ref().is_some_and(|e| e.target == target);
            let width = if timed || editing { 110.0 } else { 16.0 };
            ui.allocate_ui(Vec2::new(width, 18.0), |ui| {
                ui.set_width(width);
                if editing {
                    self.editor(ui, FontId::monospace(13.0), move |text| {
                        Command::SetCueTimes {
                            id: track,
                            cue: n,
                            text,
                        }
                    });
                    return;
                }
                // A cue without a time shows a dash, so that one can be given.
                let shown = if time.is_empty() { "–" } else { &time };
                let label = ui.add(
                    egui::Label::new(egui::RichText::new(shown).monospace().weak())
                        .sense(Sense::click()),
                );
                if label.clicked() {
                    self.actions.select = Some(Some(cue.bdiv));
                    self.actions.select_cell = None;
                }
                if label.double_clicked() {
                    *self.editing = Some(Editing::new(target, time.clone()));
                }
            });
            ui.vertical(|ui| {
                if let Some(src) = &cue.frame {
                    self.thumbnail(ui, src);
                }
                if let Some(src) = &cue.audio {
                    ui.weak(fill(t("audio clip: {src}"), &[("src", src)]));
                }
                for (k, turn) in cue.turns.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if let Some((voice, runs)) = &turn.speaker {
                            let voice = *voice;
                            let bold = Style {
                                bold: true,
                                ..Style::default()
                            };
                            if runs.is_empty() {
                                ui.weak(t("(no name)"));
                            } else {
                                self.editable_runs(
                                    ui,
                                    Target::Element(voice),
                                    TextTarget::Body(voice),
                                    voice,
                                    runs,
                                    FontId::proportional(15.0),
                                    bold,
                                    move |text| Command::SetText { id: voice, text },
                                );
                            }
                            ui.label(": ");
                        }
                        ui.vertical(|ui| {
                            if !turn.runs.is_empty() || turn.blocks.is_empty() {
                                self.editable_runs(
                                    ui,
                                    Target::Turn(track, n, k),
                                    TextTarget::Turn {
                                        id: track,
                                        cue: n,
                                        turn: k,
                                    },
                                    cue.bdiv,
                                    &turn.runs,
                                    FontId::proportional(15.0),
                                    Style::default(),
                                    move |text| Command::SetTurnText {
                                        id: track,
                                        cue: n,
                                        turn: k,
                                        text,
                                    },
                                );
                            }
                            for b in &turn.blocks {
                                self.block(ui, b);
                            }
                        });
                    });
                }
            });
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn editable_runs(
        &mut self,
        ui: &mut egui::Ui,
        target: Target,
        text_target: TextTarget,
        select: ElementId,
        runs: &[Run],
        font: FontId,
        base: Style,
        make: impl FnOnce(String) -> Command,
    ) {
        if self.editing.as_ref().is_some_and(|e| e.target == target) {
            self.editor(ui, font, make);
            return;
        }
        let text = if runs.is_empty() {
            egui::WidgetText::from(egui::RichText::new(t("(empty)")).weak().italics())
        } else {
            layout(
                ui,
                runs,
                font,
                base,
                ui.visuals().text_color(),
                ui.available_width(),
            )
            .into()
        };
        let label = ui.add(egui::Label::new(text).wrap().sense(Sense::click()));
        if label.clicked() {
            self.actions.select = Some(Some(select));
            self.actions.select_cell = None;
        }
        if label.double_clicked() {
            let buffer = self.buffer_for(text_target, || runs_text(runs));
            *self.editing = Some(Editing::new(target, buffer));
        }
    }

    fn thumbnail(&mut self, ui: &mut egui::Ui, src: &str) {
        match self.picture(ui.ctx(), src) {
            Some(tex) => {
                let [w, h] = tex.size();
                let width = (w as f32).min(160.0);
                let size = Vec2::new(width, width * h as f32 / w.max(1) as f32);
                ui.add(egui::Image::from_texture((tex.id(), size)));
            }
            None => {
                ui.weak(fill(t("picture: {src}"), &[("src", src)]));
            }
        }
    }

    fn select_on_click(&mut self, ui: &egui::Ui, response: &egui::Response, id: ElementId) {
        if response.clicked() {
            self.actions.select = Some(Some(id));
            self.actions.select_cell = None;
        }
        // Only when the block is out of view; see the structure pane for
        // why asking to scroll at all costs a frame.
        if self.selection.element == Some(id)
            && self.selection.cell.is_none()
            && self.scroll_to_selection
            && !ui.clip_rect().contains_rect(response.rect)
        {
            response
                .scroll_to_me_animation(Some(Align::Center), egui::style::ScrollAnimation::none());
        }
    }

    fn picture(&mut self, ctx: &egui::Context, src: &str) -> Option<TextureHandle> {
        if let Some(cached) = self.pictures.get(src) {
            return cached.clone();
        }
        let bytes = if let Some(rest) = src.strip_prefix("data:") {
            // data:<mime>;base64,<payload>
            rest.split_once(";base64,").and_then(|(_, payload)| {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD
                    .decode(payload.trim())
                    .ok()
            })
        } else {
            self.session.part(src).ok().flatten()
        };
        let handle = bytes
            .and_then(|b| image::load_from_memory(&b).ok())
            .map(|img| {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [w as usize, h as usize],
                    rgba.as_raw(),
                );
                ctx.load_texture(format!("picture-{src}"), color, TextureOptions::LINEAR)
            });
        self.pictures.insert(src.to_owned(), handle.clone());
        handle
    }
}

fn style(bold: bool, italic: bool) -> Style {
    Style {
        bold,
        italic,
        ..Default::default()
    }
}

/// A block's frame: a hairline in the element's colour when selected,
/// nothing otherwise, and a click anywhere on it.
///
/// The click sense is registered before the children draw, over the area
/// the frame covered last frame, so that anything drawn inside it this
/// frame sits on top and takes its own clicks; a sense registered after the
/// children would be the topmost widget and swallow them. The true rect is
/// remembered under a hover-only sense, which intercepts nothing.
fn framed<R>(
    ui: &mut egui::Ui,
    id: ElementId,
    selected: bool,
    color: Color32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Response, R) {
    let id = ui.make_persistent_id(("block", id));
    let early = ui
        .ctx()
        .read_response(id.with("rect"))
        .map(|last| ui.interact(last.rect, id, Sense::click()));
    let frame = egui::Frame::new()
        .inner_margin(6.0)
        .corner_radius(3.0)
        .stroke(if selected {
            Stroke::new(1.5, color)
        } else {
            Stroke::NONE
        })
        .fill(if selected {
            color.gamma_multiply(0.08)
        } else {
            Color32::TRANSPARENT
        });
    let inner = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui)
    });
    ui.interact(inner.response.rect, id.with("rect"), Sense::hover());
    (early.unwrap_or(inner.response), inner.inner)
}

/// Lay runs out as one text, styles applied per run.
fn layout(
    ui: &egui::Ui,
    runs: &[Run],
    font: FontId,
    base: Style,
    color: Color32,
    wrap_width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width.max(50.0);
    for run in runs {
        let mut style = run.style;
        style.bold |= base.bold;
        style.italic |= base.italic;
        let mut font_id = font.clone();
        if style.preformatted {
            font_id = FontId::monospace(font.size * 0.9);
        }
        if style.superscript || style.subscript {
            font_id.size *= 0.75;
        }
        let mut format = TextFormat {
            font_id,
            color: if style.bold {
                color.gamma_multiply(1.15)
            } else {
                color
            },
            italics: style.italic || style.handwriting,
            ..Default::default()
        };
        if style.underline {
            format.underline = Stroke::new(1.0, color);
        }
        if style.strikethrough {
            format.strikethrough = Stroke::new(1.0, color);
        }
        if style.superscript {
            format.valign = Align::TOP;
        } else if style.subscript {
            format.valign = Align::BOTTOM;
        }
        // egui has no bold face by default; weight is shown by a slightly
        // brighter colour and, for headings, by size.
        job.append(&run.text, 0.0, format);
    }
    ordered(ui, ui.fonts_mut(|fonts| fonts.layout_job(job)))
}

/// The layout of a text field, which is egui's own with right-to-left words in
/// reading order.
pub fn field_layouter(
    font: &FontId,
) -> impl FnMut(&egui::Ui, &dyn egui::TextBuffer, f32) -> Arc<Galley> + '_ {
    move |ui, text, wrap_width| {
        let color = ui.visuals().widgets.inactive.text_color();
        let mut job = LayoutJob::simple(text.as_str().to_owned(), font.clone(), color, wrap_width);
        job.keep_trailing_whitespace = true;
        ordered(ui, ui.fonts_mut(|fonts| fonts.layout_job(job)))
    }
}

/// The cell kinds a person may choose in the element pane.
pub fn cell_kind_name(k: CellKind) -> &'static str {
    match k {
        CellKind::Full => t("cell"),
        CellKind::Empty => t("empty"),
        CellKind::ColumnHeader => t("column header"),
        CellKind::RowHeader => t("row header"),
        CellKind::Corner => t("corner"),
        CellKind::SectionRow => t("section row"),
    }
}

/// The text of a sequence of runs, which is what a list item's editor starts
/// from.
///
/// The runs rather than an element view, because a list item is not an
/// element: there is no `body_text` to ask for.
fn runs_text(runs: &[Run]) -> String {
    runs.iter()
        .map(|r| r.text.as_str())
        .collect::<String>()
        .trim()
        .to_owned()
}
