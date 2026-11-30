//! The machine-embroidery interface of VectorCraft Stitch (this fork): what the app shows of a
//! design's stitches. Fork-owned, so that upstream files carry only one-line hooks into it.
//!
//! - [`marks`]: severity marks, drawn in code: error, warning, note, passed.
//! - [`check_marks`]: the Check tab's findings ringed on the canvas.
//! - [`counters`]: the status bar's stitches, threads, thread changes and time.
//! - [`fields`]: the numbers of the embroidery fields (the interface language's decimal mark, each
//!   unit's step).
//! - [`rows`]: a row of the embroidery settings (the Object tab's): a label, a field, where its
//!   value comes from.
//! - [`vocabulary`]: the settings' words (labels, choices, sources, what Auto chose).
//! - [`setup_tab`]: Document Setup's Embroidery tab (the document's fabric, thread and machine).
//! - [`numbers`]: numbers as the interface language writes them, in the embroidery interface's
//!   read-only text.
//! - [`plan_worker`]: the stitch preview's planning thread.
//! - [`stitch_preview`]: when the preview plans, and what it shows meanwhile.
//! - [`stitch_layer`]: the canvas in the stitch view.
//! - [`menu`]: View › Stitch Preview, its options, and the document tab's mode.
//! - [`image_window`]: Digitize Image…, the large window that digitizes an image live.
//! - [`switch`]: the canvas's Art | Stitches switch.
//! - [`notice`]: the canvas's notice while the stitches are planned, or can't be.
//! - [`overlay`]: the selection in the stitch view: entry and exit markers, changed objects.
//! - [`handles`]: the embroidery tool's entry and exit points, in both views.
//! - [`editing`]: stitch editing (the tool in isolation of a stitch object): the chip under
//!   isolation's bar, and Edit Stitches.
//! - [`selection`]: stitch editing's selection on the canvas, its range pills and the live check.
//! - [`task_bar`]: the Contextual Task Bar's stitch actions while stitches are edited.
//! - [`point_dialog`]: the Entry Point and Exit Point dialog (X and Y typed, or Auto).
//! - [`replace_opened`]: the question before writing over the file the document was opened from,
//!   when that loses something.
//! - [`text`]: the embroidery interface's words, in the catalogues' `embroidery` context
//!   ([`crate::et!`], [`crate::etn!`]).
//! - [`zoom`]: View › Zoom to Box (`view.zoomTo`).
//! - [`render_stitches`]: the control channel's picture of the stitches.
//! - [`bounds`]: the canvas's bounds of each open document, measured only where an edit changed it.

pub mod bounds;
pub mod check_marks;
pub mod convert_job;
pub mod counters;
pub mod editing;
pub mod fields;
pub mod fill_angle;
pub mod handles;
pub mod image_window;
pub mod marks;
pub mod menu;
pub mod nearest;
pub mod notice;
pub mod numbers;
pub mod overlay;
pub mod plan_worker;
pub mod point_dialog;
pub mod replace_opened;
pub mod restore_dialog;
pub mod rows;
pub mod selection;
pub mod setup_tab;
pub mod stitch_layer;
pub mod stitch_preview;
pub mod switch;
pub mod task_bar;
pub mod text;
pub mod tool_bar;
pub mod vocabulary;
pub mod zoom;

#[cfg(test)]
mod tests_handles;

use vectorcraft_engine::cmd::embroidery::render::{Look, Region, picture};
use vectorcraft_engine::cmd::embroidery::scene::fabric_color;

use crate::VectorcraftApp;

/// The fork's own state in the app.
#[derive(Default)]
pub struct Embroidery {
    /// The stitch preview's scheduler and the plans it shows.
    pub preview: stitch_preview::StitchPreview,
    /// The canvas's stitch layer.
    pub layer: stitch_layer::StitchLayer,
    /// The selected objects' ends in the plan shown ([`overlay`]).
    pub(crate) ends: overlay::Ends,
    /// The embroidery tool's handles, as last found ([`handles`]).
    pub(crate) handles: handles::Cache,
    /// What stitch editing edits, as last read ([`editing`]).
    pub(crate) editing: editing::Editing,
    /// Stitch editing's selection as drawn, built once a change ([`selection`]).
    pub(crate) selection: selection::Kept,
    /// Nearest Connection under way from the interface ([`nearest`]).
    pub(crate) nearest: nearest::Nearest,
    /// Convert to Manual Stitches under way ([`convert_job`]).
    pub(crate) converting: convert_job::Converting,
    /// Digitize Image…'s window, and what each image's was left with ([`image_window`]).
    pub(crate) image_window: image_window::State,
    /// The Embroidery panel's Sewing order tab.
    pub(crate) order: crate::panels::embroidery::order::OrderState,
    /// The Embroidery panel's Check tab.
    pub(crate) check: crate::panels::embroidery::check::CheckState,
    /// The Embroidery panel's Object tab.
    pub(crate) object: crate::panels::embroidery::object::ObjectState,
    /// The Embroidery panel's Stitches tab.
    pub(crate) stitches: crate::panels::embroidery::stitches::StitchesState,
    /// Document Setup's Embroidery tab, while the dialog is open: what it opened with.
    pub(crate) setup: Option<setup_tab::Opened>,
    /// Document Setup's OK went through with its Embroidery tab since a window that stepped aside
    /// for it cleared this: what the tab held is the document's now, and that window lets go of its
    /// own values of those settings when it comes back ([`image_window::poll`]).
    pub(crate) setup_confirmed: bool,
    /// The status bar's counters.
    pub(crate) counters: counters::Counters,
    /// The canvas's bounds of each open document, measured only where an edit changed it
    /// ([`bounds`]).
    pub bounds: bounds::Bounds,
    /// The question before writing over the file the document was opened from: what it asks about
    /// and runs, which no agent can set ([`replace_opened`]).
    pub(crate) replace: Option<replace_opened::Pending>,
    /// Such questions waiting their turn, first asked first ([`replace_opened::ask`]): asked while
    /// another showed or waited, while a dialog other than the one whose OK ran their route was open,
    /// or a file dialog was, or put aside when another dialog took their place.
    pub(crate) replace_waiting: Vec<replace_opened::Pending>,
    /// The kind of the dialog whose OK runs now, or under which a question's answer runs its route
    /// again: a question that route asks takes that dialog under it ([`replace_opened::confirming`]).
    pub(crate) running_ok: Option<String>,
    /// How many such questions were asked: the last one's id (`replace_opened::Pending::id`).
    pub(crate) questions_asked: u64,
    /// A quit that waits for such questions to be answered ([`replace_opened::quit_after_questions`]).
    pub(crate) quit_after: bool,
    /// The path a route runs with that the person picked in a save panel ([`replace_opened::with_picked`]).
    pub(crate) picked_path: Option<String>,
    /// A save panel picks for a route that asks that question next ([`replace_opened::picking`]).
    pub(crate) asks_next: bool,
    /// The person's yes to writing over the opened file, carried into the format's options dialog
    /// Replace Anyway opened after a save panel's pick: that dialog's kind, the path its OK writes
    /// with the yes, and the question's document ([`replace_opened::with_carried_yes`]).
    pub(crate) carried_yes: Option<replace_opened::CarriedYes>,
    /// The kind of an options dialog whose OK writes now while it is open, and which closes after any
    /// write ([`replace_opened::writing_from`]): a question the write asks remembers that it does.
    pub(crate) writing_from: Option<String>,
}

/// The height of the isolation mode's breadcrumb bar, which upstream draws over the canvas's top
/// after the fork's controls (`chrome::isolation_bar`), points: as it draws it.
const ISOLATION_BAR: f32 = 24.0;

/// The size of the words stitch editing's chip and live check and the Stitches tab draw, points:
/// the interface's small text, one size over the panels' smallest. An estimate.
pub(crate) const WORDS_PT: f32 = 12.0;

/// The one set of limits the active document's stitches are judged by: the document's, for the
/// format the Check tab checks for (the thread palette's unless one is chosen). The Stitches tab,
/// the canvas's edit look, the selection's live check and the Contextual Task Bar read them here.
pub fn limits(app: &VectorcraftApp) -> Option<vectorcraft_engine::cmd::embroidery::StitchLimits> {
    let st = app.session.active()?;
    Some(vectorcraft_engine::cmd::embroidery::StitchLimits::of(&st.doc, app.embroidery.check.format.get(&st.uid).copied()))
}

/// Each frame, before it is drawn: the stitch preview's plans taken in
/// ([`stitch_preview::poll`]), Nearest Connection's search and a convert under way looked at
/// ([`nearest::poll`], [`convert_job::poll`]), the image window closed without Create remembered
/// ([`image_window::poll`]), and what the Stitches tab and the canvas's bounds keep of a document
/// closed let go.
pub fn poll(app: &mut VectorcraftApp, ctx: &egui::Context) {
    stitch_preview::poll(app);
    nearest::poll(app, ctx);
    convert_job::poll(app, ctx);
    image_window::poll(app);
    crate::panels::embroidery::stitches::forget_closed(app);
    bounds::forget_closed(app);
}

/// What the fork draws over the canvas, after it: the selection's markers in the stitch view, the
/// check's marks, the Art | Stitches switch, and the notice under it (both below the isolation
/// mode's bar while it shows).
pub fn canvas_controls(app: &mut VectorcraftApp, ui: &mut egui::Ui) {
    let Some(canvas) = app.canvas_rect.filter(|_| !crate::menus::home_showing(app)) else { return };
    if let Some(view) = app.view().copied() {
        let xf = crate::canvas::Xf::new(canvas, &view);
        overlay::draw(app, &ui.painter_at(canvas), &xf);
        check_marks::draw(app, ui.ctx(), &ui.painter_at(canvas), &xf);
        handles::draw(app, &ui.painter_at(canvas), &xf);
        selection::draw(app, ui, &ui.painter_at(canvas), &xf);
        crate::panels::embroidery::stitches::draw_mark(app, &ui.painter_at(canvas), &xf, ui.ctx().cumulative_pass_nr());
    }
    let isolated = app.ui.screen_mode < 3 && app.session.active().is_some_and(|st| st.isolation.is_some());
    let below = if isolated { egui::Rect::from_min_max(canvas.min + egui::vec2(0.0, ISOLATION_BAR), canvas.max) } else { canvas };
    switch::show(app, ui, below);
    notice::show(app, ui, below);
    editing::show(app, ui, below);
}

/// How long a question that replaces work waits before its buttons answer, seconds: the question
/// before writing over the opened file and the image window's Live bar question (the project
/// owner's choice, 2026-11-28), so that the second click of a double-click, or a key pressed twice,
/// can't answer it. Half a second: Windows' default double-click time, 500 ms
/// (https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setdoubleclicktime),
/// and about how long Chromium ignores input after a sensitive prompt shows
/// (https://chromium.googlesource.com/chromium/src/+/HEAD/docs/security/security-considerations-for-browser-ui.md).
pub(crate) const ANSWER_WAIT_SECS: f64 = 0.5;

/// Whether Command-Period was pressed in this frame on a Mac (in a browser on a Mac too, as egui
/// tells the platform): it cancels the open dialog as Escape does, as in Mac apps (Apple's alerts
/// guidance, https://developer.apple.com/design/human-interface-guidelines/alerts; the project
/// owner's choice, 2026-11-28), and so the progress windows (`export_progress::window`) and the
/// image window's Live bar question; not the update prompt, which `craft-libs` draws and reads
/// Escape for itself. Command matched as egui matches its own chords (`Modifiers::matches_logically`):
/// Shift or Option may be what types the period (French and Belgian AZERTY layouts need Shift), so
/// they make no other chord; with Control it is another one.
pub(crate) fn command_period(ctx: &egui::Context) -> bool {
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    let command = |m: &egui::Modifiers| m.matches_logically(egui::Modifiers::COMMAND) && !m.ctrl;
    mac && ctx.input(|i| {
        i.events
            .iter()
            .any(|e| matches!(e, egui::Event::Key { key: egui::Key::Period, pressed: true, repeat: false, modifiers, .. } if command(modifiers)))
    })
}

/// The fork's work at the frame's end: a click on the status bar's counters acted on, what the frame
/// asked of the stitch preview planned, and the questions before writing over the opened file
/// followed (`replace_opened::end_frame`: one that waits shows, one another dialog replaced waits
/// again, a quit held for them goes on once they are answered, the yes carried into the format's
/// options goes with its dialog and its document, and the keyboard goes back once the question has
/// closed).
pub fn end_frame(app: &mut VectorcraftApp, ctx: &egui::Context) {
    counters::act(app);
    stitch_preview::schedule(app, ctx);
    replace_opened::end_frame(app, ctx);
}

/// The longest a window capture (`ui.screenshot`) waits for the stitch view to be drawn for the
/// document as it is, milliseconds: far longer than a real design plans and draws, so it only ends
/// the wait for a design that is slow to plan. An estimate.
pub const MAX_SCREENSHOT_WAIT_MS: f64 = 5000.0;

/// Whether a window capture should wait: the active document's stitches are being planned, or
/// drawn on the stitch layer's thread, for the document as it is; or the image window is
/// computing.
pub fn holds_screenshots(app: &VectorcraftApp, now: f64) -> bool {
    if image_window::busy(app) {
        return true;
    }
    let Some(uid) = app.session.active().map(|st| st.uid) else { return false };
    app.embroidery.preview.busy(uid, now) || app.embroidery.layer.waiting()
}

/// `ui.inspect`'s `stitchPreview`: the active document's stitch view, how its plan stands
/// (`state`: off, fresh, pending, stale or failed; `planning`, `progress`, `error`, `planMs`,
/// `generation`), whether the canvas draws it (`drawn`), the notice shown (`notice`), and the
/// status bar's counters (`counters`). Null with no document. The Embroidery panel's Object tab is
/// `ui.inspect`'s `embroideryPanel` (`panels::embroidery::inspect`).
pub fn inspect(app: &VectorcraftApp, now: f64) -> serde_json::Value {
    let Some(st) = app.session.active() else { return serde_json::Value::Null };
    let mut v = app.embroidery.preview.inspect(st.uid, now);
    if let Some(o) = v.as_object_mut() {
        o.insert("on".into(), app.session.stitch_view_of(st.uid).on.into());
        o.insert("drawn".into(), app.embroidery.layer.drawn().into());
        o.insert("notice".into(), notice::text(app, now).map(|(t, _)| t).into());
        o.insert("counters".into(), app.embroidery.counters.inspect());
    }
    v
}

/// The control channel's `ui.render {stitchPreview: true}`: artboard `artboard` of the active
/// document drawn as its stitches at `scale` pixels a point, on the fabric, marked as its stitch
/// view marks them (Show Jumps and Cuts, Show Needle Points), with the options the stitch preview
/// plans with, as it draws them (`embroidery.render`'s own drawing).
pub fn render_stitches(app: &mut VectorcraftApp, artboard: usize, scale: f64) -> Result<vectorcraft_render::Rendered, String> {
    let uid = app.session.active().ok_or("no document")?.uid;
    let opts = vectorcraft_engine::EmbroideryOptions::default();
    let view = app.session.stitch_view_of(uid);
    let look = Look { jumps: view.jumps, needle_points: view.needle_points };
    let fabric = fabric_color(&app.session.doc().map_err(|e| e.to_string())?.doc);
    picture(&mut app.session, Region::Artboard(artboard), scale, look, Some(fabric), &opts).map(|(img, _, _)| img).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_fields;
#[cfg(test)]
mod tests_gate;
#[cfg(test)]
mod tests_gate_large;
#[cfg(test)]
mod tests_languages;
#[cfg(test)]
mod tests_overwrite;
#[cfg(test)]
mod tests_preview;
#[cfg(test)]
mod tests_shots;
