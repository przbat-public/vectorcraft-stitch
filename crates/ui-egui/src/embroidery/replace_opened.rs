//! The question before writing over the file the document was opened from, when that loses
//! something (`io::save::ask_before_losing` asks it): what opening the file left out, or a SEW's or
//! HUS's own format, which VectorCraft reads but doesn't write. Every route that writes there asks it
//! (Save, Save As, Export As, Export Selection, Save as PDF, Save for Office Documents, Text Export,
//! Print to a file, Save for Web).
//!
//! It is a dialog kind of its own, not the generic confirmation, so that habit can't answer it: it
//! has no default button, since people must read it before they answer, so Enter answers nothing,
//! not even on a button that has the keyboard. Its buttons answer only once it is armed, as the Live
//! bar's question is: a click or key meant for what came before it answers nothing. They say what
//! they do, in the platform's order ([`order`]): Replace Anyway, in the destructive style, writes the
//! file, and only the person at the keyboard can press it, never an agent; Save As… writes the
//! route's output under a name picked in a save panel instead; Escape and Cancel close it and write
//! nothing, which the status bar says, and show again the dialog whose OK asked it (Save PDF, Save
//! for Office Documents, Text Export Options, Print, Save for Web), with the options it had.
//!
//! The keyboard stays in it: Cancel has it when it shows, Tab and Shift+Tab go round its buttons
//! only (it is egui's modal layer), and when it closes the keyboard goes back to the control that
//! had it ([`end_frame`]). Screen readers hear it as an alert dialog, described by the loss
//! ([`announce`]).
//!
//! It is one of upstream's dialogs ([`SPEC`], a row of the dialog registry). It lives here, in the
//! fork's own files, so that upstream files carry only hooks into it.
//!
//! Fields: `message` (the heading), `detail` (one sentence of what writing over the file loses, every
//! note quoted: screen readers' description), `intro` and `losses` (the line over the list of what is
//! lost, and every note of it, each a line of the list, which scrolls when long), `path` (the file),
//! `__command` and `__params` (the route OK runs again: its params with `acknowledgeLoss`, and with
//! `path` unless it is Save), `__shown` and `__armed` ([`armed`]), `__saveAs` (Save As… pressed),
//! `__focused` (Cancel was given the keyboard).

use serde_json::{Value, json};

use crate::dialogs::{DialogAction, DialogResult, DialogSpec};
use crate::state::Dialog;
use crate::theme::Tokens;
use crate::{VectorcraftApp, widgets};

/// The dialog's kind.
pub const KIND: &str = "replaceOpenedFile";

/// Its row of the dialog registry. No OK of the shared frame: the body draws the buttons, so the
/// frame's Enter, which presses OK, answers nothing.
pub(crate) const SPEC: DialogSpec =
    DialogSpec { heading: |d| d.str("message"), body_with_actions: Some(body), confirm, ok: None, max_width: Some(420.0), ..DialogSpec::FORM };

/// The question's words, in the interface language.
pub(crate) struct Words {
    /// The heading, which leads with what is lost.
    pub message: String,
    /// One sentence of what writing over the file loses, quoting every note: screen readers' description
    /// of the question.
    pub detail: String,
    /// The line over the list of what is lost.
    pub intro: String,
    /// Every note of what is lost, each a line of the list.
    pub losses: Vec<String>,
}

/// Ask with `words` before writing `path`; Replace Anyway runs `command` with `params`. Over the
/// dialog open now, as it is, which Cancel shows again: the dialog whose OK runs the route asks
/// while it is still open.
pub(crate) fn ask(app: &mut VectorcraftApp, words: Words, path: &str, command: &str, params: Value) {
    let under = app.ui.dialog.take().and_then(|d| serde_json::to_value(d).ok());
    let Words { message, detail, intro, losses } = words;
    let fields = json!({
        "message": message, "detail": detail, "intro": intro, "losses": losses, "path": path,
        "__command": command, "__params": params, crate::dialogs::PARENT: under,
    });
    app.ui.dialog = Some(Dialog::new(KIND, fields));
}

/// Cancel or Escape on question `d`, which closes as any dialog does (showing the dialog it was
/// asked over again): the status bar says that nothing was written.
pub(crate) fn cancelled(app: &mut VectorcraftApp, d: &Dialog) {
    let name = vectorcraft_engine::cmd::fileio::file_name(&d.str("path"));
    app.status(crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", &name)]));
}

/// The field that holds when the question first showed, in seconds of egui's clock.
const SHOWN: &str = "__shown";
/// The field that says its buttons answer.
const ARMED: &str = "__armed";

/// Do the question's buttons answer in this frame? As the Live bar's question
/// (`image_window::live_bar`): once the double-click time has passed since it first showed with no
/// mouse button, Enter or Space held (what presses a button), as of the frame before. So the second
/// click of a double-click, a key pressed twice or a click meant for the dialog before it answers
/// nothing. Escape isn't held back: the shortcuts close any dialog at once.
fn armed(ui: &egui::Ui, d: &mut Dialog) -> bool {
    let now = ui.input(|i| i.time);
    let shown = d.fields.entry(SHOWN).or_insert(json!(now)).as_f64().unwrap_or(now);
    let was = d.bool(ARMED);
    if !was {
        let held = ui.input(|i| i.pointer.any_down() || i.key_down(egui::Key::Enter) || i.key_down(egui::Key::Space));
        let wait = ui.ctx().options(|o| o.input_options.max_double_click_delay);
        if now - shown >= wait && !held {
            d.fields.insert(ARMED.into(), json!(true));
        } else {
            // Armed without more input once the time has passed.
            ui.ctx().request_repaint_after_secs((wait - (now - shown)).max(0.0) as f32);
        }
    }
    was
}

/// The question's answers, one per button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Replace Anyway: writes over the file.
    Replace,
    /// Save As…: writes the route's output under another name.
    SaveAs,
    /// Cancel: writes nothing.
    Cancel,
}

/// The buttons left to right on Windows (`windows`), where the action comes first and Cancel last,
/// and on macOS and Linux, where Cancel comes just before the action, at the row's end. Habit then
/// lands on Cancel on each: unlike the app's other dialogs, whose OK is last everywhere.
pub(crate) fn order(windows: bool) -> [Answer; 3] {
    if windows { [Answer::Replace, Answer::SaveAs, Answer::Cancel] } else { [Answer::SaveAs, Answer::Cancel, Answer::Replace] }
}

/// The list of what is lost: the most of it shown before it scrolls, and the room above and below
/// it, points (about five lines of the interface's text).
const LIST_HEIGHT: f32 = 96.0;
const LIST_GAP: f32 = 6.0;
/// The field Save As… sets before it confirms.
const SAVE_AS: &str = "__saveAs";
/// The room between two buttons, points (as the shared frame's).
const BUTTON_GAP: f32 = 8.0;
/// The dialog buttons' height, least width and room around their words, points, and their corners'
/// radius (`widgets::buttons`' primary and secondary buttons').
const BUTTON_HEIGHT: f32 = 28.0;
const BUTTON_LEAST_WIDTH: f32 = 72.0;
const BUTTON_PADDING: f32 = 32.0;
const BUTTON_CORNER: u8 = 6;
/// How much of the error colour a destructive button shows while hovered: a shade darker.
const HOVER_SHADE: f32 = 0.85;

/// The field that says Cancel was given the keyboard.
const FOCUSED: &str = "__focused";
/// The ring around the button that has the keyboard: its width and its gap from the button, points.
const RING_WIDTH: f32 = 2.0;
const RING_GAP: f32 = 2.0;

/// Where egui's memory keeps the control that had the keyboard when the question showed, and the
/// question's layer: `(Option<egui::Id>, egui::LayerId)`.
fn focus_back_id() -> egui::Id {
    egui::Id::unique("replace-opened-focus-back")
}

/// Each frame, after the dialogs: once the question has closed, the keyboard goes back to the
/// control that had it when the question showed (a dialog shown again in its place gives it to its
/// first field next, as dialogs do when they open). Not while the question's window is still egui's
/// modal layer, as it is for a frame after it closes: the controls behind it drop the keyboard then.
pub(crate) fn end_frame(app: &VectorcraftApp, ctx: &egui::Context) {
    if app.ui.dialog.as_ref().is_some_and(|d| d.kind == KIND) {
        return;
    }
    let Some((back, layer)) = ctx.data_mut(|m| m.get_temp::<(Option<egui::Id>, egui::LayerId)>(focus_back_id())) else { return };
    if ctx.memory(|m| m.top_modal_layer()) == Some(layer) {
        return;
    }
    ctx.data_mut(|m| m.remove::<(Option<egui::Id>, egui::LayerId)>(focus_back_id()));
    if let Some(back) = back {
        ctx.memory_mut(|m| m.request_focus(back));
    }
}

/// The question keeps the keyboard in this frame: its window is egui's modal layer, so that Tab and
/// Shift+Tab go round its buttons and nothing behind it takes the keyboard or a click; when it first
/// shows, what has the keyboard is kept for [`end_frame`] → whether Cancel is to take the keyboard.
fn keep_keyboard(ui: &egui::Ui, d: &mut Dialog) -> bool {
    ui.ctx().memory_mut(|m| m.set_modal_layer(ui.layer_id()));
    if d.bool(FOCUSED) {
        return false;
    }
    d.fields.insert(FOCUSED.into(), json!(true));
    let before = ui.ctx().memory(|m| m.focused());
    ui.ctx().data_mut(|m| m.insert_temp(focus_back_id(), (before, ui.layer_id())));
    true
}

/// The question's window for screen readers and automation that finds controls by role: an alert
/// dialog, modal, labelled by its heading (the window's title) and described by `detail`, what
/// writing over the file loses. The window's node is its area's move widget (egui's `Area` names it
/// `layer.with("move")`).
fn announce(ui: &egui::Ui, detail: &str) {
    let window = ui.layer_id().id.with("move");
    ui.ctx().accesskit_node_builder(window, |node| {
        node.set_role(egui::accesskit::Role::AlertDialog);
        node.set_modal();
        node.set_description(detail);
    });
}

/// A ring around `r` while it has the keyboard.
fn ringed(ui: &egui::Ui, r: &egui::Response) {
    if r.has_focus() {
        let t = Tokens::get(ui.ctx());
        let corner = egui::CornerRadius::same(BUTTON_CORNER.saturating_add(2));
        ui.painter().rect_stroke(r.rect.expand(RING_GAP), corner, egui::Stroke::new(RING_WIDTH, t.accent), egui::StrokeKind::Outside);
    }
}

/// The button that replaces the file, in the destructive style: the error colour with white words,
/// never the accent of a routine OK.
fn destructive_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let galley = ui.painter().layout_no_wrap(text.to_string(), crate::theme::semibold(12.5), egui::Color32::WHITE);
    let size = egui::vec2((galley.size().x + BUTTON_PADDING).max(BUTTON_LEAST_WIDTH), BUTTON_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let shade = |c: u8| (f32::from(c) * HOVER_SHADE).round().clamp(0.0, 255.0) as u8;
    let e = t.error;
    let fill = if resp.hovered() { egui::Color32::from_rgb(shade(e.r()), shade(e.g()), shade(e.b())) } else { e };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(BUTTON_CORNER), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, egui::Color32::WHITE);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    resp
}

/// What writing over the file loses, in the words' own colour, then the buttons in the platform's
/// [`order`], which answer once the question is [`armed`]. Enter is taken out of this frame's input
/// first, so that it presses none, even the one with the keyboard (egui presses a focused button on
/// Enter as on Space).
fn body(_: &mut VectorcraftApp, ui: &mut egui::Ui, d: &mut Dialog) -> DialogAction {
    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter, .. })));
    let armed = armed(ui, d);
    let focus_cancel = keep_keyboard(ui, d);
    announce(ui, &d.str("detail"));
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(d.str("intro")).color(t.text));
    ui.add_space(LIST_GAP);
    let losses: Vec<String> =
        d.fields.get("losses").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    egui::ScrollArea::vertical().max_height(LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
        for loss in &losses {
            ui.label(egui::RichText::new(format!("•  {loss}")).color(t.text));
        }
    });
    ui.add_space(LIST_GAP);
    ui.label(egui::RichText::new(crate::et!("Save As… keeps the file as it is.")).color(t.text));
    ui.add_space(16.0);
    let mut pressed = None;
    let row = egui::vec2(ui.min_rect().width(), ui.spacing().interact_size.y);
    // Right to left: the last button first.
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        for (i, answer) in order(cfg!(windows)).into_iter().rev().enumerate() {
            if i > 0 {
                ui.add_space(BUTTON_GAP);
            }
            let r = match answer {
                Answer::Replace => destructive_button(ui, crate::et!("Replace Anyway")),
                Answer::SaveAs => widgets::secondary_button(ui, "Save As…"),
                Answer::Cancel => widgets::secondary_button(ui, "Cancel"),
            };
            if answer == Answer::Cancel && focus_cancel {
                r.request_focus();
            }
            ringed(ui, &r);
            if r.clicked() && armed {
                pressed = Some(answer);
            }
        }
    });
    match pressed {
        Some(Answer::Replace) => {
            d.fields.remove(SAVE_AS);
            DialogAction::Confirm
        }
        Some(Answer::SaveAs) => {
            d.fields.insert(SAVE_AS.into(), json!(true));
            DialogAction::Confirm
        }
        Some(Answer::Cancel) => DialogAction::Cancel,
        None => DialogAction::None,
    }
}

/// Replace Anyway: closes, then runs the route again, so that a dialog it opens stays open. Only the
/// person at the keyboard agrees: while automation acts (a control or MCP request, a frame of an
/// agent's input) it is refused and the question stays open, as plug-in approval refuses it. Save
/// As… ([`save_elsewhere`]) when it was pressed.
fn confirm(app: &mut VectorcraftApp, d: &Dialog) -> DialogResult {
    if d.bool(SAVE_AS) {
        return save_elsewhere(app, d);
    }
    if app.automation_is_acting() {
        return Err("Only the person at the keyboard can agree to replace the file this document was opened from".into());
    }
    let params = d.fields.get("__params").cloned().unwrap_or_else(|| json!({}));
    app.ui.dialog = None;
    app.run(&d.str("__command"), params)
}

/// Save As…: the route again with the same options, written under a name picked in a save panel for
/// a file of this one's type, not over it (over it, the route asks again). Save's route is Save As.
/// A save panel shown off the UI thread runs this again when it answers (`dialogs::confirm` runs it
/// as an entry); meanwhile the question stays open, its Replace Anyway its own again.
fn save_elsewhere(app: &mut VectorcraftApp, d: &Dialog) -> DialogResult {
    if let Some(open) = app.ui.dialog.as_mut().filter(|q| q.kind == KIND) {
        open.fields.remove(SAVE_AS);
    }
    let ext = vectorcraft_engine::cmd::fileio::extension(&d.str("path"));
    let path = crate::io::target_path(app, None, &ext)?;
    let mut params = d.fields.get("__params").cloned().unwrap_or_else(|| json!({}));
    if let Some(o) = params.as_object_mut() {
        o.remove("acknowledgeLoss");
        o.insert("path".into(), json!(path));
    }
    let command = d.str("__command");
    let command = if command == "file.save" { "file.saveAs" } else { command.as_str() };
    app.ui.dialog = None;
    app.run(command, params)
}
