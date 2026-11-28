//! The question before writing over the file the document was opened from, when that loses
//! something (`io::save::ask_before_losing` asks it): what opening the file left out, or a SEW's or
//! HUS's own format, which VectorCraft reads but doesn't write. Every route that writes there asks it
//! (Save, Save As, Export As, Export Selection, Save as PDF, Save for Office Documents, Text Export,
//! Print to a file, Save for Web).
//!
//! It is a dialog kind of its own, not the generic confirmation, so that habit can't answer it: it
//! has no default button, since people must read it before they answer, so Enter answers nothing,
//! not even on a button that has the keyboard. Escape and Cancel close it and write nothing; OK
//! writes the file.
//!
//! It is one of upstream's dialogs ([`SPEC`], a row of the dialog registry). It lives here, in the
//! fork's own files, so that upstream files carry only hooks into it.
//!
//! Fields: `message` (the heading), `detail` (what writing over the file loses), `path` (the file),
//! `__command` and `__params` (the route OK runs again: its params with `acknowledgeLoss`, and with
//! `path` unless it is Save).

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
/// OK runs `command` with `params`.
pub(crate) fn ask(app: &mut VectorcraftApp, message: &str, detail: &str, path: &str, command: &str, params: Value) {
    let fields = json!({"message": message, "detail": detail, "path": path, "__command": command, "__params": params});
    app.ui.dialog = Some(Dialog::new(KIND, fields));
}

/// What writing over the file loses, then Cancel and OK. Enter is taken out of this frame's input
/// first, so that it presses neither, even the one with the keyboard (egui presses a focused button
/// on Enter as on Space).
fn body(_: &mut VectorcraftApp, ui: &mut egui::Ui, d: &mut Dialog) -> DialogAction {
    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter, .. })));
    let detail = d.str("detail");
    if !detail.is_empty() {
        ui.label(egui::RichText::new(detail).color(Tokens::get(ui.ctx()).text_dim));
    }
    ui.add_space(16.0);
    let mut action = DialogAction::None;
    let row = egui::vec2(ui.min_rect().width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::primary_button(ui, "OK").clicked() {
            action = DialogAction::Confirm;
        }
        ui.add_space(8.0);
        if widgets::secondary_button(ui, "Cancel").clicked() {
            action = DialogAction::Cancel;
        }
    });
    action
}

/// OK: closes, then runs the route again, so that a dialog it opens stays open.
fn confirm(app: &mut VectorcraftApp, d: &Dialog) -> DialogResult {
    let params = d.fields.get("__params").cloned().unwrap_or_else(|| json!({}));
    app.ui.dialog = None;
    app.run(&d.str("__command"), params)
}
