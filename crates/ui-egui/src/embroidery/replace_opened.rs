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
//! for Office Documents, Text Export Options, Print, Save for Web, EPS, DXF, SVG and PNG Options,
//! the save options and an exporter plug-in's parameters), with the options it had; Export As's own
//! dialog, which closes before its save panel, and Save As's panel, which asks as it picks, have
//! none to show again.
//!
//! The keyboard stays in it: Cancel has it when it shows, Tab and Shift+Tab go round its buttons
//! only (it is egui's modal layer), and when it closes the keyboard goes back to the control that
//! had it, or, when a dialog shows again in its place, to that dialog's first field
//! ([`end_frame`]). Screen readers hear it as an alert dialog, described by the loss
//! ([`announce`]).
//!
//! It is one of upstream's dialogs ([`SPEC`], a row of the dialog registry). It lives here, in the
//! fork's own files, so that upstream files carry only hooks into it.
//!
//! The question belongs to the person and to its document (the project owner's choice): what it asks
//! about and runs (the file, the document, the route, its params, its words and its losses) is the
//! app's ([`Pending`], as plug-in approval keeps its own), never in the dialog's fields, which an
//! agent may read (`ui.inspect`'s `ui.dialog`: `message`, `detail`, `intro`, `losses`, `path`) but not set. An
//! agent may only cancel it: its Replace Anyway and Save As… are refused while automation acts. It
//! closes with its document, writing nothing, and answers only on it. Each question has an id of its
//! own ([`Pending::id`]), in its dialog too: a dialog answers only the question it was shown for, and
//! Save As…'s panel, answering later, only its own question, writing nothing once that has gone.
//!
//! The questions show one at a time, in the order asked ([`ask`]): one asked while another shows or
//! waits, while a dialog other than the one whose OK ran its route is open (which keeps its fields
//! and its preview), or while a file dialog is, waits its turn; so does one another dialog took the
//! place of, first, to show again once that dialog has closed.

use serde_json::{Value, json};

use crate::dialogs::{DialogAction, DialogResult, DialogSpec};
use crate::state::Dialog;
use crate::theme::Tokens;
use crate::{VectorcraftApp, widgets};

/// The dialog's kind.
pub const KIND: &str = "replaceOpenedFile";

/// The field of the question's dialog that holds its id ([`Pending::id`]), which no agent can set
/// (`dialogs::accepts_field`): the dialog answers only that question.
const ID: &str = "__question";

/// Its row of the dialog registry. No OK of the shared frame: the body draws the buttons, so the
/// frame's Enter, which presses OK, answers nothing.
pub(crate) const SPEC: DialogSpec =
    DialogSpec { heading: |d| d.str("message"), body_with_actions: Some(body), confirm, ok: None, max_width: Some(MAX_WIDTH), ..DialogSpec::FORM };
/// The question's widest, points: the app's confirmation dialogs' (`dialogs::confirm`'s).
const MAX_WIDTH: f32 = 420.0;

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

/// The route the question runs again: Replace Anyway with `params` (`acknowledgeLoss`, and `path`
/// unless it is Save), Save As… with them under a name picked for a file of extension `ext`, the one
/// the route writes.
pub(crate) struct Route {
    pub(crate) command: String,
    pub(crate) params: Value,
    pub(crate) ext: String,
    /// A save whose panel picked the file: Replace Anyway shows the format's options first, as any
    /// save under another name does, and their OK writes with the person's yes (`io::options_with_yes`).
    pub(crate) options: bool,
}

/// What a background export encoded, kept for its question: the files, named as the export names
/// them under a path ([`Encoded::named`]), the encoder's notes, and the exporting document's record
/// of the file it was opened from.
pub(crate) struct Encoded {
    /// The document as it was exported: its artboards name the files.
    pub(crate) doc: std::sync::Arc<vectorcraft_doc::Document>,
    /// What the encoder made, and its notes.
    pub(crate) enc: vectorcraft_engine::cmd::fileio::Encoded,
    /// The file the exporting document was opened from, and what writing over it loses.
    pub(crate) record: vectorcraft_engine::cmd::fileio::OpenedLosses,
}

impl Encoded {
    /// Every file to write for the export's `path` (one per artboard beside it, the images it links
    /// to), as the export names them.
    fn named(&self, path: &str) -> Vec<(String, std::borrow::Cow<'_, [u8]>)> {
        self.enc.named(&self.doc, path)
    }
}

/// What the question asks about and runs, kept by the app: an agent can't change it.
pub(crate) struct Pending {
    /// Its id, one for each question asked: what answers it is its own dialog ([`ID`]), or its own
    /// Save As… panel ([`save_elsewhere`]).
    pub(crate) id: u64,
    /// The document it was asked for (`DocState::uid`): it closes with it, and answers on it.
    pub(crate) doc: u64,
    /// The file it asks about.
    pub(crate) path: String,
    /// The route Replace Anyway runs again (a background export's question writes what the export
    /// encoded instead, under the route's path, and its Save As… under the name picked).
    pub(crate) route: Route,
    pub(crate) words: Words,
    /// When it first showed (egui's clock), and whether its buttons answer ([`armed`]).
    shown: Option<f64>,
    armed: bool,
    /// Cancel was given the keyboard ([`keep_keyboard`]).
    focused: bool,
    /// Save As… was pressed: its save panel may answer later.
    save_as: bool,
    /// The files a background export encoded when it was started, which Replace Anyway writes as
    /// they are (the project owner's choice): edits made since are not in them.
    encoded: Option<Encoded>,
    /// The dialog it was asked over, as it was: the one whose OK ran its route ([`ask`]), which Cancel
    /// shows again and the route runs again under; none for a question that waited for another.
    under: Option<Value>,
    /// That dialog closes after any write, a failed one too, its alert shown at once
    /// ([`writing_from`]): a failed write of its route ends as that dialog's own OK does.
    under_closes: bool,
    /// The folders the request that asked it may read and write, an agent's when an agent's request
    /// asked it: the person's answer writes inside them, as everything an agent starts does
    /// (upstream's promise, `VectorcraftApp::with_automation_roots`). The person's own questions
    /// have none.
    scope: vectorcraft_engine::file_access::ScopeHandle,
}

/// The question waiting for an answer, if any (for the tests: the app's own code reads its field).
#[cfg(test)]
pub(crate) fn pending(app: &VectorcraftApp) -> Option<&Pending> {
    app.embroidery.replace.as_ref()
}

/// Save As… as the person presses it (for the tests).
#[cfg(test)]
pub(crate) fn choose_save_as(app: &mut VectorcraftApp) -> DialogResult {
    if let Some(q) = app.embroidery.replace.as_mut() {
        q.save_as = true;
    }
    crate::dialogs::confirm(app)
}

/// The field of an options dialog that a save panel opened (Export As › PDF with Use Artboards and
/// › Text) holding the path the person picked there: the dialog's OK runs the route with it as a
/// pick, not as a path given by whoever presses OK ([`with_picked`]).
pub(crate) const PICKED: &str = "__picked";

/// Mark the dialog open now as opened with `path`, which the person picked in a save panel.
pub(crate) fn mark_picked(app: &mut VectorcraftApp, path: &str) {
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert(PICKED.into(), json!(path));
    }
}

/// Run `write`, the OK of options dialog `d`, with `d` still open, and close it after only while it
/// still is the open dialog, as Save PDF's OK does (the project owner's choice, 2026-11-28): a
/// question the write asked (replace the file the document was opened from?) takes its place, and
/// its Cancel brings `d` back with its fields; another dialog the write opened stays. A write that
/// failed closes it too, as before, and its alert ("Can't save…"), which waited for the open
/// dialog, shows at once, as it did when the dialog closed before the write.
pub(crate) fn writing_from(
    app: &mut VectorcraftApp,
    d: &Dialog,
    write: impl FnOnce(&mut VectorcraftApp) -> Result<Value, String>,
) -> Result<Value, String> {
    let was = app.embroidery.writing_from.replace(d.kind.clone());
    let r = write(app);
    app.embroidery.writing_from = was;
    if app.ui.dialog.as_ref().is_some_and(|o| o.kind == d.kind) {
        app.ui.dialog = None;
        crate::dialogs::confirm::show_waiting(app);
    }
    r
}

/// Run `route`, the OK of dialog `d`, with its `path` taken as the person's pick when the dialog
/// was opened with it from a save panel ([`mark_picked`]) and it is unchanged: the person who chose
/// it is asked, whoever presses OK.
pub(crate) fn with_picked<R>(app: &mut VectorcraftApp, d: &Dialog, route: impl FnOnce(&mut VectorcraftApp) -> R) -> R {
    let path = d.str("path");
    let picked = (!path.is_empty() && d.str(PICKED) == path).then_some(path);
    picked_while(app, picked, route)
}

/// Run `route` with `path` taken as picked in a save panel (none: as given).
fn picked_while<R>(app: &mut VectorcraftApp, path: Option<String>, route: impl FnOnce(&mut VectorcraftApp) -> R) -> R {
    let was = std::mem::replace(&mut app.embroidery.picked_path, path);
    let r = route(app);
    app.embroidery.picked_path = was;
    r
}

/// Was `path` picked by the person in a save panel, so that they are asked about it?
pub(crate) fn was_picked(app: &VectorcraftApp, path: &str) -> bool {
    app.embroidery.picked_path.as_deref() == Some(path)
}

/// Run `pick`, a save panel's pick for a route that asks this question next when the name picked
/// is the opened file: the panel's own question whether to replace that file is then left out, so
/// that one question is asked (`io::save`'s `pick_finished`). Routes that don't ask keep it.
pub(crate) fn picking<R>(app: &mut VectorcraftApp, pick: impl FnOnce(&mut VectorcraftApp) -> R) -> R {
    let was = std::mem::replace(&mut app.embroidery.asks_next, true);
    let r = pick(app);
    app.embroidery.asks_next = was;
    r
}

/// After a panic the guard caught (a bug), as the file dialogs' own state is let go
/// (`Picks::recover`): what the question's routes set while they ran (a pick it follows, a path the
/// person picked, the dialog whose OK ran, one writing while open) is let go too.
pub(crate) fn recover(app: &mut VectorcraftApp) {
    let e = &mut app.embroidery;
    e.asks_next = false;
    e.picked_path = None;
    e.running_ok = None;
    e.writing_from = None;
}

/// Does the route picking a name now ask this question next ([`picking`])?
pub(crate) fn asks_next(app: &VectorcraftApp) -> bool {
    app.embroidery.asks_next
}

/// The refusal of an agent's answer: it may only cancel the question.
pub(crate) const ONLY_THE_PERSON: &str = "Only the person at the keyboard can answer this question; an agent can only cancel it";

/// Ask with `words` before writing `path` for the active document; Replace Anyway runs `command`
/// with `params` on it. The dialog whose OK runs the route, still open as it asks ([`confirming`]),
/// goes under the question as it is, which Cancel shows again. The question waits its turn
/// ([`show_or_wait`]) while another shows or waits, while any other dialog is open (it takes no
/// dialog's place: that one keeps its fields and its preview), or while a file dialog is. The dialog
/// holds the words for an agent to read; the app keeps what it runs ([`Pending`]). → whether it
/// waits.
pub(crate) fn ask(app: &mut VectorcraftApp, words: Words, path: &str, route: Route) -> bool {
    let Some(doc) = app.session.active().map(|st| st.uid) else { return false };
    let running = app.embroidery.running_ok.as_deref();
    let own = app.ui.dialog.as_ref().is_some_and(|d| d.kind != KIND && running == Some(d.kind.as_str()));
    let closes = own && app.ui.dialog.as_ref().is_some_and(|d| app.embroidery.writing_from.as_deref() == Some(d.kind.as_str()));
    let under = if own { app.ui.dialog.take().and_then(|d| serde_json::to_value(d).ok()) } else { None };
    let mut q = new_pending(app, doc, words, path, route, None, under);
    q.under_closes = closes;
    show_or_wait(app, q)
}

/// Run `f`, the OK of a dialog of kind `kind` (`dialogs::confirm`, marked), or a question's route run
/// again under that dialog ([`rerun`]; none: under none): a question asked meanwhile takes that
/// dialog under it ([`ask`]).
pub(crate) fn confirming<R>(app: &mut VectorcraftApp, kind: Option<&str>, f: impl FnOnce(&mut VectorcraftApp) -> R) -> R {
    let was = std::mem::replace(&mut app.embroidery.running_ok, kind.map(str::to_string));
    let r = f(app);
    app.embroidery.running_ok = was;
    r
}

/// The question about `path` for document `doc`, as it is first asked, with an id of its own, over
/// the dialog `under` (as it was).
fn new_pending(
    app: &mut VectorcraftApp,
    doc: u64,
    words: Words,
    path: &str,
    route: Route,
    encoded: Option<Encoded>,
    under: Option<Value>,
) -> Pending {
    app.embroidery.questions_asked = app.embroidery.questions_asked.wrapping_add(1);
    let id = app.embroidery.questions_asked;
    let scope = vectorcraft_engine::file_access::ScopeHandle::capture();
    Pending {
        id,
        doc,
        path: path.to_string(),
        route,
        words,
        shown: None,
        armed: false,
        focused: false,
        save_as: false,
        encoded,
        under,
        under_closes: false,
        scope,
    }
}

/// Show question `q` now, or keep it waiting its turn while another question shows or waits, a
/// dialog is open or a file dialog is → whether it waits.
fn show_or_wait(app: &mut VectorcraftApp, q: Pending) -> bool {
    let held_back =
        app.embroidery.replace.is_some() || !app.embroidery.replace_waiting.is_empty() || app.ui.dialog.is_some() || app.file_dialog_open();
    if held_back {
        app.embroidery.replace_waiting.push(q);
    } else {
        show(app, q);
    }
    held_back
}

/// The reply of a request whose route asked the question: `{pending}`, and `waiting: true` when it
/// waits its turn (behind another question, an open dialog or a file dialog), so that an agent knows
/// the open dialog isn't the question.
pub(crate) fn pending_reply(waits: bool) -> Value {
    if waits { json!({ "pending": KIND, "waiting": true }) } else { json!({ "pending": KIND }) }
}

/// Show question `q`, over the dialog it was asked over (as it was, which Cancel shows again).
fn show(app: &mut VectorcraftApp, q: Pending) {
    let w = &q.words;
    let fields = json!({
        "message": w.message, "detail": w.detail, "intro": w.intro, "losses": w.losses, "path": q.path,
        crate::dialogs::PARENT: q.under, ID: q.id,
    });
    app.ui.dialog = Some(Dialog::new(KIND, fields));
    app.embroidery.replace = Some(q);
}

/// The heading question dialog `d` is drawn with: the words the app keeps for the question it shows
/// ([`Pending::words`]), as the rest of its body is, never the dialog's own `message`, which a dialog
/// carried under another could hold (`dialogs::show`, marked); none for a question the app no longer
/// keeps, which closes as Cancel → `None` for any other kind of dialog.
pub(crate) fn heading(app: &VectorcraftApp, d: &Dialog) -> Option<String> {
    let id = question_id(d);
    let words = app.embroidery.replace.as_ref().filter(|q| Some(q.id) == id).map(|q| q.words.message.clone());
    (d.kind == KIND).then(|| words.unwrap_or_default())
}

/// The id of the question dialog `d` shows, if it is one ([`ID`]).
fn question_id(d: &Dialog) -> Option<u64> {
    (d.kind == KIND).then(|| d.fields.get(ID).and_then(Value::as_u64)).flatten()
}

/// The most dialogs over the question looked through for it ([`holds`]): the question whether to
/// replace another file is the one dialog shown over it, with the question under it, so a few more
/// are plenty (an estimate).
const MOST_OVER: usize = 4;

/// Does dialog `d` hold question `id`: is it the question's dialog, or one shown over it that shows it
/// again when it closes (the question whether to replace another file)?
fn holds(d: &Dialog, id: u64) -> bool {
    if question_id(d) == Some(id) {
        return true;
    }
    let mut under = crate::dialogs::parent(d);
    for _ in 0..MOST_OVER {
        let Some(u) = under else { return false };
        if question_id(&u) == Some(id) {
            return true;
        }
        under = crate::dialogs::parent(&u);
    }
    false
}

/// The dialog question `q` was asked over, as it was.
fn dialog_under(q: &Pending) -> Option<Dialog> {
    q.under.as_ref().and_then(|v| serde::Deserialize::deserialize(v).ok())
}

/// Ask, for document `doc`, whether to write `files`, which a background export encoded when it was
/// started and which go over `path`, the file `doc` was opened from: Replace Anyway writes them as
/// they are, and Save As… under the name picked (the project owner's choices, 2026-11-28 and
/// 2026-11-29: edits made since are in neither), for a file of `route`'s extension. Asked from the
/// export's completion, it
/// takes no dialog under it and waits its turn as every question does ([`show_or_wait`]): while any
/// dialog is open, as messages from background work wait.
///
/// It is answered inside `scope`, the folders of the request that started the export: its
/// completion runs outside them.
pub(crate) fn ask_encoded(
    app: &mut VectorcraftApp,
    words: Words,
    path: &str,
    doc: u64,
    route: Route,
    files: Encoded,
    scope: vectorcraft_engine::file_access::ScopeHandle,
) -> bool {
    let mut q = new_pending(app, doc, words, path, route, Some(files), None);
    q.scope = scope;
    show_or_wait(app, q)
}

/// The questions that waited, in the order asked, once none shows and no dialog or file dialog is
/// open (each frame): the first whose document is still open shows; those whose document has closed
/// meanwhile are let go, saying that nothing was written.
fn show_waiting(app: &mut VectorcraftApp) {
    while app.embroidery.replace.is_none() && app.ui.dialog.is_none() && !app.file_dialog_open() && !app.embroidery.replace_waiting.is_empty() {
        let q = app.embroidery.replace_waiting.remove(0);
        if app.session.documents().iter().any(|d| d.uid == q.doc) {
            show(app, q);
        } else {
            nothing_written(app, &q.path);
        }
    }
}

/// Cancel or Escape on question `d`, which closes as any dialog does (showing the dialog it was
/// asked over again): the status bar says that nothing was written, and the app lets go of it, of
/// the question `d` was shown for only.
pub(crate) fn cancelled(app: &mut VectorcraftApp, d: &Dialog) {
    let id = question_id(d);
    let path = app.embroidery.replace.take_if(|q| Some(q.id) == id).map_or_else(|| d.str("path"), |q| q.path);
    nothing_written(app, &path);
}

/// The status bar says that nothing was written over `path`.
fn nothing_written(app: &mut VectorcraftApp, path: &str) {
    let name = vectorcraft_engine::cmd::fileio::file_name(path);
    app.status(crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", &name)]));
}

/// Do the question's buttons answer in this frame? As the Live bar's question
/// (`image_window::live_bar`): once half a second (`super::ANSWER_WAIT_SECS`) has passed since it
/// first showed with no mouse button, Enter or Space held (what presses a button), as of the frame
/// before. So the second click of a double-click, a key pressed twice or a click meant for the
/// dialog before it answers nothing. Escape isn't held back: the shortcuts close any dialog at once.
fn armed(ui: &egui::Ui, q: &mut Pending) -> bool {
    let now = ui.input(|i| i.time);
    let shown = *q.shown.get_or_insert(now);
    let was = q.armed;
    if !was {
        let held = ui.input(|i| i.pointer.any_down() || i.key_down(egui::Key::Enter) || i.key_down(egui::Key::Space));
        let wait = super::ANSWER_WAIT_SECS;
        if now - shown >= wait && !held {
            q.armed = true;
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
/// and on macOS and Linux, where Cancel comes just before the action, at the row's end. On Windows
/// habit then lands on Cancel, where the app's other dialogs put OK; on macOS and Linux the action
/// stays last, as those platforms have it, and the arming and Cancel's keyboard guard it.
pub(crate) fn order(windows: bool) -> [Answer; 3] {
    if windows { [Answer::Replace, Answer::SaveAs, Answer::Cancel] } else { [Answer::SaveAs, Answer::Cancel, Answer::Replace] }
}

/// The list of what is lost: the most of it shown before it scrolls, points (about five lines of the
/// interface's text), and the room above and below it, points (an estimate).
const LIST_HEIGHT: f32 = 96.0;
const LIST_GAP: f32 = 6.0;
/// The room between two buttons, points (as the shared frame's).
const BUTTON_GAP: f32 = 8.0;
/// The room above the buttons, points (as the shared frame's, `dialogs::show`).
const ABOVE_BUTTONS: f32 = 16.0;
/// The buttons' words' size, points (`widgets::buttons`' primary and secondary buttons').
const BUTTON_TEXT: f32 = 12.5;
/// The dialog buttons' height, least width and room around their words, points, and their corners'
/// radius (`widgets::buttons`' primary and secondary buttons').
const BUTTON_HEIGHT: f32 = 28.0;
const BUTTON_LEAST_WIDTH: f32 = 72.0;
const BUTTON_PADDING: f32 = 32.0;
const BUTTON_CORNER: u8 = 6;
/// How much of the error colour a destructive button shows while hovered: a shade darker (an
/// estimate).
const HOVER_SHADE: f32 = 0.85;
/// How much of the error colour Replace Anyway's fill shows: a darker shade of it, so that its white
/// words reach WCAG 2.2's 4.5:1 for text of their size (success criterion 1.4.3,
/// https://www.w3.org/TR/WCAG22/#contrast-minimum): about 4.9:1 on the app's error colour, which
/// itself gives about 4.0:1. An estimate, held by `replace_anyways_words_are_readable_on_its_fill`.
const DESTRUCTIVE_SHADE: f32 = 0.88;

/// The ring around the button that has the keyboard: its width and its gap from the button, points
/// (estimates), and its corners' radius, the button's grown by the gap, so that the ring follows them.
const RING_WIDTH: f32 = 2.0;
const RING_GAP_POINTS: u8 = 2;
const RING_GAP: f32 = RING_GAP_POINTS as f32;
const RING_CORNER: u8 = BUTTON_CORNER + RING_GAP_POINTS;

/// Where egui's memory keeps the control that had the keyboard when the question showed, and the
/// question's layer: `(Option<egui::Id>, egui::LayerId)`.
fn focus_back_id() -> egui::Id {
    egui::Id::unique("replace-opened-focus-back")
}

/// Each frame, after the dialogs: the question showing follows its document and its dialog (closed
/// with its document, waiting again, first, when another dialog took its place:
/// [`follow_its_dialog`]); a question waiting shows when nothing holds it back ([`show_waiting`]); a
/// quit held for the questions goes on once they are answered ([`quit_once_answered`]); the yes
/// carried into the format's options goes with that dialog, which closes with the question's
/// document ([`drop_carried_yes`]). Once the question has closed, the keyboard goes back to the
/// control that had it when the question showed, when no dialog is open (one shown again in its
/// place gives it to its own first field, once egui's modal layer has gone). Not while the
/// question's window is still egui's modal layer, as it is for a frame after it closes: the controls
/// behind it drop the keyboard then.
pub(crate) fn end_frame(app: &mut VectorcraftApp, ctx: &egui::Context) {
    follow_its_dialog(app);
    show_waiting(app);
    quit_once_answered(app);
    drop_carried_yes(app);
    // The question, or a dialog over it that shows it again (the question whether to replace another
    // file), keeps what had the keyboard before the question.
    let over = |d: &Dialog| app.embroidery.replace.as_ref().is_some_and(|q| holds(d, q.id));
    if app.ui.dialog.as_ref().is_some_and(|d| d.kind == KIND || over(d)) {
        return;
    }
    let Some((back, layer)) = ctx.data_mut(|m| m.get_temp::<(Option<egui::Id>, egui::LayerId)>(focus_back_id())) else { return };
    if ctx.memory(|m| m.top_modal_layer()) == Some(layer) {
        return;
    }
    ctx.data_mut(|m| m.remove::<(Option<egui::Id>, egui::LayerId)>(focus_back_id()));
    // A dialog shown in the question's place gives the keyboard to its own first field.
    if let Some(back) = back
        && app.ui.dialog.is_none()
    {
        ctx.memory_mut(|m| m.request_focus(back));
    }
}

/// The person's yes that Replace Anyway carries into the format's options dialog it opened
/// ([`carry_yes`]): that dialog's kind, the file its OK writes, and the question's document, whose
/// save it is.
pub(crate) struct CarriedYes {
    kind: String,
    path: String,
    doc: u64,
}

/// The params of a save that the format's options dialog's OK runs, with the person's yes to
/// writing over the opened file when Replace Anyway opened that dialog for this path ([`carry_yes`])
/// and the question's document is the active one: the person's OK of it carries the yes, so that
/// nothing asks twice; an agent's OK doesn't, and is asked about again (`io::save`, marked).
pub(crate) fn with_carried_yes(app: &VectorcraftApp, p: &Value) -> Value {
    let mut p = p.clone();
    let Some(yes) = &app.embroidery.carried_yes else { return p };
    let its_ok = app.embroidery.running_ok.as_deref() == Some(yes.kind.as_str()) && !app.automation_is_acting();
    let its_document = app.session.active().is_some_and(|st| st.uid == yes.doc);
    if its_ok
        && its_document
        && p.get("path").and_then(Value::as_str) == Some(yes.path.as_str())
        && let Some(o) = p.as_object_mut()
    {
        o.insert("acknowledgeLoss".into(), json!(true));
    }
    p
}

/// The format's options dialog open now, which Replace Anyway opened for a save to `path` of the
/// active document (the question's, which Replace Anyway made active), carries the person's yes into
/// its OK ([`with_carried_yes`]).
pub(crate) fn carry_yes(app: &mut VectorcraftApp, path: &str) {
    let doc = app.session.active().map(|st| st.uid);
    app.embroidery.carried_yes = app.ui.dialog.as_ref().zip(doc).map(|(d, doc)| CarriedYes { kind: d.kind.clone(), path: path.to_string(), doc });
}

/// The yes carried into a format's options dialog goes with that dialog, and that dialog with the
/// question's document: when the document closes, or another is made active (the menu bar can, under
/// an open dialog), the dialog closes, writing nothing, which the status bar says, as the question
/// does.
fn drop_carried_yes(app: &mut VectorcraftApp) {
    let Some(yes) = &app.embroidery.carried_yes else { return };
    if app.ui.dialog.as_ref().is_none_or(|d| d.kind != yes.kind) {
        app.embroidery.carried_yes = None;
        return;
    }
    if app.session.active().is_none_or(|st| st.uid != yes.doc) {
        let path = yes.path.clone();
        app.embroidery.carried_yes = None;
        app.ui.dialog = None;
        nothing_written(app, &path);
    }
}

/// Quitting (File › Quit, or the window's close button) while a question shows or waits: the
/// questions show first, as unsaved changes do, and the quit goes on once every one has been
/// answered, whatever the answers (the project owner's choice, 2026-11-29) → `{pending}` while they
/// wait; `None` when there is none, and the quit goes on now.
pub(crate) fn quit_after_questions(app: &mut VectorcraftApp) -> Option<Value> {
    if app.embroidery.replace.is_none() && app.embroidery.replace_waiting.is_empty() {
        return None;
    }
    app.embroidery.quit_after = true;
    Some(json!({ "pending": KIND }))
}

/// A quit the questions held back goes on once none shows or waits: it asks about unsaved changes,
/// then quits, as Quit does.
fn quit_once_answered(app: &mut VectorcraftApp) {
    if !app.embroidery.quit_after || app.embroidery.replace.is_some() || !app.embroidery.replace_waiting.is_empty() {
        return;
    }
    app.embroidery.quit_after = false;
    if let Err(e) = crate::unsaved::close_all(app, "quit") {
        app.status(e);
    }
}

/// The question showing follows its document and its dialog: it closes when its document does,
/// writing nothing, which the status bar says; when another dialog took its place, it waits its turn
/// again, first, and shows once that dialog has closed ([`show_waiting`]), waiting its arming time
/// again.
fn follow_its_dialog(app: &mut VectorcraftApp) {
    let Some(q) = &app.embroidery.replace else { return };
    let held = app.ui.dialog.as_ref().is_some_and(|d| holds(d, q.id));
    if !app.session.documents().iter().any(|d| d.uid == q.doc) {
        let path = q.path.clone();
        app.embroidery.replace = None;
        if held {
            app.ui.dialog = None;
        }
        nothing_written(app, &path);
    } else if !held && let Some(mut q) = app.embroidery.replace.take() {
        q.shown = None;
        q.armed = false;
        q.focused = false;
        app.embroidery.replace_waiting.insert(0, q);
    }
}

/// The question keeps the keyboard in this frame: its window is egui's modal layer, so that Tab and
/// Shift+Tab go round its buttons and nothing behind it takes the keyboard or a click; when it first
/// shows, what has the keyboard is kept for [`end_frame`] → whether Cancel is to take the keyboard:
/// when it shows, and when it shows again from under a file dialog (`covered` while that dialog is
/// open, [`body`]).
fn keep_keyboard(ui: &egui::Ui, q: &mut Pending, covered: bool) -> bool {
    ui.ctx().memory_mut(|m| m.set_modal_layer(ui.layer_id()));
    if q.focused || covered {
        return false;
    }
    q.focused = true;
    // A question asked again before the keyboard went back keeps what had it before the first.
    let kept = ui.ctx().data_mut(|m| m.get_temp::<(Option<egui::Id>, egui::LayerId)>(focus_back_id())).is_some();
    if !kept {
        let before = ui.ctx().memory(|m| m.focused());
        ui.ctx().data_mut(|m| m.insert_temp(focus_back_id(), (before, ui.layer_id())));
    }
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
        let corner = egui::CornerRadius::same(RING_CORNER);
        ui.painter().rect_stroke(r.rect.expand(RING_GAP), corner, egui::Stroke::new(RING_WIDTH, t.accent), egui::StrokeKind::Outside);
    }
}

/// Replace Anyway's fill: a darker shade of the error colour ([`DESTRUCTIVE_SHADE`]), darker still
/// while `hovered` ([`HOVER_SHADE`]).
pub(super) fn destructive_fill(t: &Tokens, hovered: bool) -> egui::Color32 {
    let share = if hovered { DESTRUCTIVE_SHADE * HOVER_SHADE } else { DESTRUCTIVE_SHADE };
    let shade = |c: u8| (f32::from(c) * share).round().clamp(0.0, 255.0) as u8;
    let e = t.error;
    egui::Color32::from_rgb(shade(e.r()), shade(e.g()), shade(e.b()))
}

/// The button that replaces the file, in the destructive style: a shade of the error colour with
/// white words, never the accent of a routine OK.
fn destructive_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let galley = ui.painter().layout_no_wrap(text.to_string(), crate::theme::semibold(BUTTON_TEXT), egui::Color32::WHITE);
    let size = egui::vec2((galley.size().x + BUTTON_PADDING).max(BUTTON_LEAST_WIDTH), BUTTON_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = destructive_fill(&t, resp.hovered());
    ui.painter().rect_filled(rect, egui::CornerRadius::same(BUTTON_CORNER), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, egui::Color32::WHITE);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    resp
}

/// What writing over the file loses, in the words' own colour, then the buttons in the platform's
/// [`order`], which answer once the question is [`armed`]. Enter is taken out of this frame's input
/// first, so that it presses none, even the one with the keyboard (egui presses a focused button on
/// Enter as on Space).
fn body(app: &mut VectorcraftApp, ui: &mut egui::Ui, d: &mut Dialog) -> DialogAction {
    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter, .. })));
    // Shown with nothing kept for it (the app let go of it, or another question is kept since): as
    // Cancel.
    // Covered by a file dialog (Save As…'s panel shown off the window's thread, as on macOS and
    // Linux, or the menu bar's Save As): not armed meanwhile, so that it waits its half second again
    // once that dialog closes, whatever it answered, and Cancel takes the keyboard again then.
    let covered = app.file_dialog_open();
    let id = question_id(d);
    let Some(q) = app.embroidery.replace.as_mut().filter(|q| Some(q.id) == id) else { return DialogAction::Cancel };
    if covered {
        q.shown = None;
        q.armed = false;
        q.focused = false;
    }
    let armed = !covered && armed(ui, q);
    let focus_cancel = keep_keyboard(ui, q, covered);
    announce(ui, &q.words.detail);
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(q.words.intro.as_str()).color(t.text));
    ui.add_space(LIST_GAP);
    egui::ScrollArea::vertical().max_height(LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
        for loss in &q.words.losses {
            ui.label(egui::RichText::new(format!("•  {loss}")).color(t.text));
        }
    });
    ui.add_space(LIST_GAP);
    ui.label(egui::RichText::new(crate::et!("Save As… keeps the file as it is.")).color(t.text));
    ui.add_space(ABOVE_BUTTONS);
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
        Some(answer @ (Answer::Replace | Answer::SaveAs)) => {
            q.save_as = answer == Answer::SaveAs;
            DialogAction::Confirm
        }
        Some(Answer::Cancel) => DialogAction::Cancel,
        None => DialogAction::None,
    }
}

/// Replace Anyway: runs the route again on the question's document; Save As… ([`save_elsewhere`]) when
/// it was pressed. Each shows the dialog the question was asked over again first ([`rerun`]). Only the
/// person at the keyboard answers: while automation acts (a control or MCP request, a frame of an
/// agent's input) both are refused and the question stays open, as plug-in approval refuses it. Only
/// the question `d` was shown for is answered ([`ID`]).
fn confirm(app: &mut VectorcraftApp, d: &Dialog) -> DialogResult {
    if app.automation_is_acting() {
        return Err(ONLY_THE_PERSON.into());
    }
    // A dialog shown again from before, or one the app let go of, answers nothing and goes, as a
    // dialog closed before its file dialog answered does.
    let id = question_id(d);
    let Some(q) = app.embroidery.replace.take_if(|q| Some(q.id) == id) else {
        app.ui.dialog = None;
        app.status(crate::picks::dialog_gone());
        return Ok(Value::Null);
    };
    let scope = q.scope.clone();
    in_its_scope(&scope, || answer(app, q))
}

/// The person's answer to question `q`, inside the folders of the request that asked it.
fn answer(app: &mut VectorcraftApp, q: Pending) -> DialogResult {
    if !on_its_document(app, q.doc) {
        app.ui.dialog = None;
        nothing_written(app, &q.path);
        return Ok(Value::Null);
    }
    if q.save_as {
        return save_elsewhere(app, q);
    }
    if let Some(files) = &q.encoded {
        app.ui.dialog = None;
        let path = q.route.params.get("path").and_then(Value::as_str).unwrap_or(&q.path);
        return write_encoded(app, files, path);
    }
    let under = dialog_under(&q);
    let Route { command, params, options, .. } = q.route;
    if options {
        return rerun(app, under, q.under_closes, |app| crate::io::options_with_yes(app, &command, &params));
    }
    rerun(app, under, q.under_closes, |app| app.run(&command, params))
}

/// Run the route again with `under`, the dialog the question was asked over, shown again first, so
/// that it isn't lost: a question asked again takes it under it ([`confirming`]), and the write ends
/// as that dialog's own OK does: one that succeeds closes it if it is still the open dialog; one that
/// fails leaves it open, unless it `closes` after any write ([`writing_from`]), when it closes too and
/// the write's alert shows at once.
fn rerun(app: &mut VectorcraftApp, under: Option<Dialog>, closes: bool, run: impl FnOnce(&mut VectorcraftApp) -> DialogResult) -> DialogResult {
    let kind = under.as_ref().map(|d| d.kind.clone());
    app.ui.dialog = under;
    let r = confirming(app, kind.as_deref(), run);
    if (r.is_ok() || closes)
        && let Some(kind) = kind
        && app.ui.dialog.as_ref().is_some_and(|d| d.kind == kind)
    {
        app.ui.dialog = None;
        crate::dialogs::confirm::show_waiting(app);
    }
    r
}

/// Write `files`, a background export's as it encoded them, under `path`, the export's, as the export
/// writes its own → the first file's path. The status bar says what was written, with the encoder's
/// notes, as the export's own completion does (counting the export's files, not the images they link
/// to); a write that fails says so in an alert, as the export's own failure does.
fn write_encoded(app: &mut VectorcraftApp, files: &Encoded, path: &str) -> DialogResult {
    let named = files.named(path);
    for (p, bytes) in &named {
        if let Err(e) = crate::io::write_to(&mut app.services, p, bytes) {
            crate::io::report_write_error(app, true, path, &e);
            return Err(e);
        }
    }
    let own: Vec<&str> = named.iter().take(files.enc.files.len()).map(|(p, _)| p.as_str()).collect();
    let first = own.first().copied().unwrap_or(path).to_string();
    let what = if own.len() > 1 { format!("{} files", own.len()) } else { first.clone() };
    let notes = &files.enc.warnings;
    app.status(match notes.first() {
        Some(note) => crate::io::exported_with_notes(&what, notes.len(), note),
        None => format!("Exported {what}"),
    });
    Ok(json!({ "path": first }))
}

/// Save As… on a background export's question, for document `doc`: `files`, as the export encoded
/// them, written under `path`, picked in Save As…'s panel, as Replace Anyway writes them under the
/// export's own. When one of them, so named, is the file the document was opened from, the question
/// asks again about it, for the same files under that name.
fn write_encoded_as(app: &mut VectorcraftApp, doc: u64, mut route: Route, files: Encoded, path: &str) -> DialogResult {
    // The question's own dialog: it is answered.
    app.ui.dialog = None;
    let hit = files.named(path).into_iter().map(|(n, _)| n).find(|n| files.record.lost_by(n));
    let Some(hit) = hit else { return write_encoded(app, &files, path) };
    let words = crate::io::loss_words(files.record.losses(), &hit);
    if let Some(o) = route.params.as_object_mut() {
        o.insert("path".into(), json!(path));
    }
    // Asked again inside the same folders: this runs inside them.
    let waits = ask_encoded(app, words, &hit, doc, route, files, vectorcraft_engine::file_access::ScopeHandle::capture());
    Ok(pending_reply(waits))
}

/// Make document `uid` the active one, as a save panel's answer does for what asked → false when it
/// is gone.
fn on_its_document(app: &mut VectorcraftApp, uid: u64) -> bool {
    let Some(i) = app.session.documents().iter().position(|d| d.uid == uid) else { return false };
    app.session.active_index() == Some(i) || app.run("document.activate", json!({ "index": i })).is_ok()
}

/// The question whether to replace another file (`picks::ask_to_replace`), `d`, shown over the
/// question (its Save As…'s pick, or the menu bar's Save As, named a file that exists): only the
/// person answers it, as the question itself, so its OK is refused while automation acts (a control
/// or MCP request, a frame of an agent's input) and it stays open (`dialogs::confirm`'s replace
/// question, marked) → the refusal.
pub(crate) fn refused_over_question(app: &VectorcraftApp, d: &Dialog) -> Option<String> {
    let over = app.embroidery.replace.as_ref().is_some_and(|q| crate::dialogs::parent(d).is_some_and(|p| holds(&p, q.id)));
    (over && app.automation_is_acting()).then(|| ONLY_THE_PERSON.to_string())
}

/// Run `f` inside the folders of the request that asked a question (`scope`, [`Pending::scope`]),
/// unless what runs it now is itself confined (an agent's request inside its folders): the
/// question's folders never take the place of a confined request's own.
pub(super) fn in_its_scope<T>(scope: &vectorcraft_engine::file_access::ScopeHandle, f: impl FnOnce() -> T) -> T {
    if vectorcraft_engine::file_access::current().is_some() { f() } else { scope.clone().run(f) }
}

/// Save As…: the route again with the same options, written under a name picked in a save panel for
/// a file of the route's type, suggesting `{stem} copy`, never the file asked about (picked anyway,
/// the route asks again). Save's route is Save As, and Text Export's its own (`save_command_output`),
/// so that it asks again too. The panel comes first: cancelled, the question stays; shown off the UI
/// thread, its answer comes later to this question alone, by its id ([`answered_later`]), never to
/// the dialog's OK that showed the question. Shown again, the question waits its arming time again.
fn save_elsewhere(app: &mut VectorcraftApp, mut q: Pending) -> DialogResult {
    q.shown = None;
    q.armed = false;
    // Shown again, Cancel is given the keyboard again.
    q.focused = false;
    let pick = crate::io::copy_name_pick(app, &q.route.ext, &q.path);
    let (id, again) = (q.id, pick.clone());
    let later = crate::picks::Entry::Call(std::rc::Rc::new(move |app: &mut VectorcraftApp| answered_later(app, id, &again)));
    match crate::picks::as_own_entry(app, later, |app| picking(app, |app| crate::io::pick_named(app, &pick))) {
        Ok(path) => write_elsewhere(app, q, path),
        Err(e) => {
            app.embroidery.replace = Some(q);
            Err(e)
        }
    }
}

/// Save As…'s panel, shown off the UI thread, answered `pick` for question `id`: the copy is written
/// when that question is still the one showing; otherwise (cancelled, closed with its document, put
/// aside by another dialog) nothing is written, the open dialog stays, and the status bar says that
/// the dialog closed before its panel answered. The answer is the person's, whatever the frame it
/// comes in carries (an agent's input).
fn answered_later(app: &mut VectorcraftApp, id: u64, pick: &crate::FilePick) {
    if app.ui.dialog.as_ref().is_none_or(|d| question_id(d) != Some(id)) {
        app.status(crate::picks::dialog_gone());
        return;
    }
    let Some(q) = app.embroidery.replace.take_if(|q| q.id == id) else {
        app.status(crate::picks::dialog_gone());
        return;
    };
    match picking(app, |app| crate::io::pick_named(app, pick)) {
        // Written inside the folders of the request that asked it, never in place of a confined
        // request's own.
        Ok(path) => {
            let scope = q.scope.clone();
            if let Err(e) = in_its_scope(&scope, || write_elsewhere(app, q, path)) {
                app.status(e);
            }
        }
        // Asked first whether to replace another file the name became, or shown once more: the
        // question stays.
        Err(e) => {
            app.embroidery.replace = Some(q);
            if e != "cancelled" {
                app.status(e);
            }
        }
    }
}

/// Write question `q`'s route under `path`, picked in Save As…'s panel, the dialog the question was
/// asked over shown again first; a background export's question writes what the export encoded
/// instead ([`write_encoded_as`]).
fn write_elsewhere(app: &mut VectorcraftApp, q: Pending, path: String) -> DialogResult {
    if let Some(files) = q.encoded {
        return write_encoded_as(app, q.doc, q.route, files, &path);
    }
    let (under, q_closes) = (dialog_under(&q), q.under_closes);
    let Route { command, mut params, ext, .. } = q.route;
    if let Some(o) = params.as_object_mut() {
        o.remove("acknowledgeLoss");
        o.insert("path".into(), json!(path));
    }
    // The name was picked in a panel: the route takes it so.
    rerun(app, under, q_closes, move |app| {
        picked_while(app, Some(path), |app| match command.as_str() {
            "file.save" => app.run("file.saveAs", params),
            "document.export" => crate::io::save_command_output(app, "document.export", &ext, params),
            _ => app.run(&command, params),
        })
    })
}
