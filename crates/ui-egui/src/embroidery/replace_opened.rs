//! The question before writing over the file the document was opened from, when that loses
//! something (`io::save::ask_before_losing` asks it): what opening the file left out, or a SEW's or
//! HUS's own format, which VectorCraft reads but doesn't write. Every route that writes there asks it
//! (Save, Save As, Export As, Export Selection, Save as PDF, Save for Office Documents, Text Export,
//! Print to a file, Save for Web).
//!
//! It is a dialog kind of its own, not the generic confirmation, so that habit can't answer it: it
//! has no default button, since people must read it before they answer, so Enter answers nothing,
//! not even on a button that has the keyboard. Its buttons answer only once it is armed, as the Live
//! bar's question is: a click or key meant for what came before it answers nothing. Escape and
//! Cancel close it and write nothing, which the status bar says, and show again the dialog whose OK
//! asked it (Save PDF, Save for Office Documents, Text Export Options, Print, Save for Web), with the
//! options it had. OK writes the file; only the person at the keyboard can press it, never an agent.
//!
//! It is one of upstream's dialogs ([`SPEC`], a row of the dialog registry). It lives here, in the
//! fork's own files, so that upstream files carry only hooks into it.
//!
//! Fields: `message` (the heading), `detail` (what writing over the file loses), `path` (the file),
//! `__command` and `__params` (the route OK runs again: its params with `acknowledgeLoss`, and with
//! `path` unless it is Save), `__shown` and `__armed` ([`armed`]).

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

/// Ask `message`, with `detail` under it (both in the interface language), before writing `path`;
/// OK runs `command` with `params`. Over the dialog open now, as it is, which Cancel shows again:
/// the dialog whose OK runs the route asks while it is still open.
pub(crate) fn ask(app: &mut VectorcraftApp, message: &str, detail: &str, path: &str, command: &str, params: Value) {
    let under = app.ui.dialog.take().and_then(|d| serde_json::to_value(d).ok());
    let fields = json!({"message": message, "detail": detail, "path": path, "__command": command, "__params": params, crate::dialogs::PARENT: under});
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

/// What writing over the file loses, then Cancel and OK, which answer once the question is
/// [`armed`]. Enter is taken out of this frame's input first, so that it presses neither, even the
/// one with the keyboard (egui presses a focused button on Enter as on Space).
fn body(_: &mut VectorcraftApp, ui: &mut egui::Ui, d: &mut Dialog) -> DialogAction {
    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter, .. })));
    let armed = armed(ui, d);
    let detail = d.str("detail");
    if !detail.is_empty() {
        ui.label(egui::RichText::new(detail).color(Tokens::get(ui.ctx()).text_dim));
    }
    ui.add_space(16.0);
    let mut action = DialogAction::None;
    let row = egui::vec2(ui.min_rect().width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::primary_button(ui, "OK").clicked() && armed {
            action = DialogAction::Confirm;
        }
        ui.add_space(8.0);
        if widgets::secondary_button(ui, "Cancel").clicked() && armed {
            action = DialogAction::Cancel;
        }
    });
    action
}

/// OK: closes, then runs the route again, so that a dialog it opens stays open. Only the person at
/// the keyboard agrees: while automation acts (a control or MCP request, a frame of an agent's
/// input) OK is refused and the question stays open, as plug-in approval refuses it.
fn confirm(app: &mut VectorcraftApp, d: &Dialog) -> DialogResult {
    if app.automation_is_acting() {
        return Err("Only the person at the keyboard can agree to replace the file this document was opened from".into());
    }
    let params = d.fields.get("__params").cloned().unwrap_or_else(|| json!({}));
    app.ui.dialog = None;
    app.run(&d.str("__command"), params)
}
