use super::save::{
    ask_before_losing, export_path, is_web, remember_active_artboard, report_saved, report_write_error, saved_status, target_path,
    target_path_keeping, view_file, write_encoded, write_named, write_reporting,
};
use super::{EngineError, Progress, Value, VectorcraftApp, Writer, background, cancel, fileio, json, progress};

/// The status once an export was cancelled.
pub const EXPORT_CANCELLED: &str = "Export cancelled";

/// VectorCraft Stitch: what an export's work answers, writing nothing, when one of its files is the
/// one the document was opened from and writing it loses something: that file, which the question
/// then asks about ([`export`]).
const ASKS_ABOUT: &str = "asksAbout";

/// File → Cancel Export (the progress dialog's Cancel): every export running in the background
/// stops and writes nothing more → `{cancelled: n}`.
pub fn cancel_exports(app: &mut VectorcraftApp) -> Value {
    let n = app.background.cancel_exports();
    if n > 0 {
        app.status(EXPORT_CANCELLED);
    }
    json!({ "cancelled": n })
}

/// The progress dialog's Continue in Background: the exports go on, shown in the status bar only
/// → `{hidden: n}`.
pub fn hide_exports(app: &mut VectorcraftApp) -> Value {
    json!({ "hidden": app.background.hide_exports() })
}

/// Export the active document in `format` (default: the path's extension, else PNG) with the
/// `document.export` options in `params` (artboard, range, useArtboards, selectedOnly, ppi, SVG
/// options…): every file it writes (one per artboard, linked images) goes next to `path`. The
/// document keeps its path. → `{path, warnings, files?}` (`files`: every file when there are
/// several).
pub fn export(app: &mut VectorcraftApp, format: Option<&str>, path: Option<String>, params: &Value) -> Result<Value, String> {
    // Options given as anything but an object are none: the path and format still reach the
    // encoder (an exporter plug-in is told the file it writes).
    let params = &if params.is_object() { params.clone() } else { json!({}) };
    let f = fileio::writable_format(format, path.as_deref())?;
    // A Shape Builder merge still being computed for a click is exported with the document.
    let r = app.session.finish_tool_edit();
    crate::canvas::apply_requests(app, r);
    // A `.ai` file names the view's active artboard.
    remember_active_artboard(app);
    let st = app.session.active().ok_or("no document")?;
    let doc = match fileio::export_doc(st, f, params).map_err(|e| e.to_string())? {
        std::borrow::Cow::Borrowed(_) => st.doc.clone(),
        std::borrow::Cow::Owned(d) => std::sync::Arc::new(d),
    };
    let doc = fileio::titled_for_export(&doc, st.path.as_deref(), f.id).map_or(doc, std::sync::Arc::new);
    // VectorCraft Stitch: picked in a save panel, the person is asked, a request's acknowledgeLoss
    // dropped; a pick the question follows.
    let from_panel = path.is_none();
    let path = crate::embroidery::replace_opened::picking(app, |app| export_path(app, path, f))?;
    // VectorCraft Stitch: upstream's switch to SVGZ, moved up from the background export's set-up, so
    // that the question before writing over the opened file and its Save As… see the format written.
    // An SVG given a .svgz name is written compressed.
    let f = match fileio::format_for_name(&path) {
        Some(z) if f.id == "svg" && z.id == "svgz" => z,
        _ => f,
    };
    let mut again = params.clone();
    if let Some(o) = again.as_object_mut() {
        o.insert("format".into(), json!(f.id));
        if from_panel {
            o.remove("acknowledgeLoss");
        }
    }
    if let Some(r) = ask_before_losing(app, &path, f.extensions[0], "file.exportAs", &again) {
        return Ok(r);
    }
    // VectorCraft Stitch: the file the document was opened from, when writing it loses something:
    // every file the export writes (one per artboard beside the name picked, the images it links to)
    // is checked once they are named, before the first is written, and the question then asks about
    // that file ([`ASKS_ABOUT`]).
    let opened = app.session.active().and_then(|st| fileio::OpenedLosses::of(st, &again));
    // VectorCraft Stitch: the exporting document and its record, which the question uses once the
    // export is done (another may be active by then), and the files it encoded, which Replace
    // Anyway writes as they are.
    let exporting = app.session.active().map(|st| st.uid);
    let record = opened.clone();
    let encoded: std::sync::Arc<std::sync::Mutex<Option<crate::embroidery::replace_opened::Encoded>>> = Default::default();
    let keep = encoded.clone();
    // Background Export: encoded and written from this snapshot while editing goes on. The
    // encoder is told the file it writes (an exporter plug-in gets its name and extension).
    let label = format!("Exporting {}", fileio::file_name(&path));
    let (mut params, target) = (params.clone(), path.clone());
    if let Some(o) = params.as_object_mut() {
        o.insert("path".into(), json!(path));
    }
    // The progress dialog's counts and Cancel: a cancelled export stops drawing and never starts
    // writing.
    let progress = Progress::new();
    let (reporting, asked) = (progress.clone(), progress.clone());
    let work = move |write: Writer| {
        progress::scope(&reporting, || {
            cancel::check().map_err(|e| e.to_string())?;
            let enc = fileio::encode_all(&doc, f.id, &params).map_err(|e| e.to_string())?;
            cancel::check().map_err(|e| e.to_string())?;
            // VectorCraft Stitch: the files named, one of them the opened file asks first (`ASKS_ABOUT`),
            // and what the encoder made, with its notes, kept for the question.
            let hit = opened.as_ref().and_then(|opened| enc.named(&doc, &path).into_iter().map(|(n, _)| n).find(|n| opened.lost_by(n)));
            if let Some(name) = hit
                && let Some(record) = opened.clone()
            {
                // A poisoned slot keeps nothing: the question then writes nothing.
                if let Ok(mut slot) = keep.lock() {
                    *slot = Some(crate::embroidery::replace_opened::Encoded { doc: doc.clone(), enc, record });
                }
                return Ok(json!({ ASKS_ABOUT: name }));
            }
            let files = write_encoded(write, &doc, &path, &enc)?;
            let mut out = json!({ "path": files.first().unwrap_or(&path), "warnings": enc.warnings });
            if files.len() > 1 {
                out["files"] = json!(files);
            }
            Ok(out)
        })
    };
    let enabled = app.session.prefs.background_export;
    let failed = target.clone();
    // VectorCraft Stitch: the question's route: the export's params and path, whose extension its
    // Save As… picks a name for (both its answers write what the export encoded).
    let asked_again = again.clone();
    // VectorCraft Stitch: the folders of the request that starts the export, which the question's
    // answer writes inside.
    let scope = vectorcraft_engine::file_access::ScopeHandle::capture();
    let mut r = background::run_with_progress(app, enabled, label, None, Some(progress), work, move |app, r| {
        // A file written before the Cancel arrived is reported as written.
        if r.is_err() && asked.cancelled() {
            app.status(EXPORT_CANCELLED);
            return Ok(json!({ "cancelled": true }));
        }
        let r = r.inspect_err(|e| report_write_error(app, true, &failed, e))?;
        // VectorCraft Stitch: nothing was written; the question asks about the opened file, with the
        // exporting document's record, whichever is active now, and its Replace Anyway writes what
        // the export encoded; when that document has closed, nothing is written, said so.
        if let Some(name) = r.get(ASKS_ABOUT).and_then(Value::as_str) {
            let files = encoded.lock().ok().and_then(|mut f| f.take());
            let open = exporting.filter(|uid| app.session.documents().iter().any(|d| d.uid == *uid));
            let (Some(doc), Some(record), Some(files)) = (open, &record, files) else {
                let file = fileio::file_name(name);
                app.status(crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", &file)]));
                return Ok(Value::Null);
            };
            let words = super::save::loss_words(record.losses(), name);
            let mut params = asked_again.clone();
            if let Some(o) = params.as_object_mut() {
                o.insert("path".into(), json!(failed));
            }
            let ext = fileio::extension(&failed);
            let route = crate::embroidery::replace_opened::Route { command: "file.exportAs".into(), params, ext, options: false };
            let waits = crate::embroidery::replace_opened::ask_encoded(app, words, name, doc, route, files, scope);
            return Ok(crate::embroidery::replace_opened::pending_reply(waits));
        }
        let what = match r["files"].as_array() {
            Some(files) => format!("{} files", files.len()),
            None => r["path"].as_str().unwrap_or_default().to_string(),
        };
        let warnings: Vec<&str> = r["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        app.status(match warnings.first() {
            Some(first) => exported_with_notes(&what, warnings.len(), first),
            None => format!("Exported {what}"),
        });
        Ok(r)
    })?;
    if r.get("path").is_none() {
        r["path"] = json!(target);
    }
    Ok(r)
}

/// The status bar's line for an export of `what` with `n` notes, the first of them `first`.
pub(crate) fn exported_with_notes(what: &str, n: usize, first: &str) -> String {
    let (one, other) = ("Exported {what} with {n} note: {first}", "Exported {what} with {n} notes: {first}");
    crate::i18n::msg_n(n as u64, one, other, &[("what", what), ("first", first)])
}

/// Run an engine command that returns `{dataBase64}` and write the bytes to a picked path
/// (Export Selection, Save for Office Documents, Text Export Options and the presets dialogs'
/// Export…), reported with the first of the command's warnings ([`report_saved`]) → `{path}`, or
/// `{pending}` while the question before writing over the opened file asks ([`run_to_file`]).
// VectorCraft Stitch: `{pending}` too; the question's Replace Anyway runs `id` again.
pub fn save_command_output(app: &mut VectorcraftApp, id: &str, ext: &str, params: Value) -> Result<Value, String> {
    match run_to_file(app, id, ext, id, params)? {
        ToFile::Written(path, v) => {
            report_saved(app, &path, &v);
            Ok(json!({ "path": path }))
        }
        ToFile::Asked(r) => Ok(r),
    }
}

/// Run an engine command that returns `{data}` or `{dataBase64}` and write the bytes to a file
/// picked with file name `name` suggested next to the document (the web downloads them as `name`)
/// → where they went.
pub(crate) fn save_command_output_named(app: &mut VectorcraftApp, id: &str, name: &str, params: Value) -> Result<String, String> {
    let mut v = app.session.execute(id, &params).map_err(|e| e.to_string())?;
    let bytes = take_output(&mut v)?;
    let path = write_named(app, None, name, &bytes)?;
    app.status(format!("Saved {path}"));
    Ok(path)
}

/// The bytes a command returned, taken out of its result `v`, which keeps the rest: binary output
/// comes as base64, text (swatch libraries) as is.
fn take_output(v: &mut Value) -> Result<Vec<u8>, String> {
    let o = v.as_object_mut().ok_or("no data")?;
    let bytes = match (o.remove("dataBase64"), o.remove("data")) {
        (Some(Value::String(b64)), _) => vectorcraft_format::base64_decode(&b64),
        (_, Some(Value::String(text))) => Some(text.into_bytes()),
        _ => None,
    };
    bytes.ok_or_else(|| "no data".into())
}

/// What [`run_to_file`] did with a command's bytes.
// VectorCraft Stitch: written, or asked about first.
pub(crate) enum ToFile {
    /// Written to the path: where, and the command's result without the bytes.
    Written(String, Value),
    /// Not written: the path is the file the document was opened from and writing over it loses
    /// something, so a question asks first (`{pending}`), and its Replace Anyway runs the route again.
    Asked(Value),
}

/// Run an engine command that returns `{dataBase64}` without its `path` and write the bytes to
/// that path (else a picked or suggested name) → the path and the command's result without the
/// data. The command runs before a path is asked for, so bad params never open a save dialog, except
/// for Export Selection without a `format`, which takes it from the picked path. Export Selection
/// with a `format` picks a file with that format's extension in place of `ext`. Over the file the
/// document was opened from, when writing over it loses something, the bytes wait for the question
/// ([`ask_or_refuse_losing`]), whose Replace Anyway runs the route `again` once more.
// VectorCraft Stitch: `again`, and the question before writing over the opened file.
pub(crate) fn run_to_file(app: &mut VectorcraftApp, id: &str, ext: &str, again: &str, mut params: Value) -> Result<ToFile, String> {
    let mut path = params.as_object_mut().and_then(|o| o.remove("path")).and_then(|p| p.as_str().map(str::to_string));
    // VectorCraft Stitch: whether a save panel picks the path (below), or picked it before the
    // dialog that runs this (Export As's own panel): the person chose it then, and is asked, a
    // request's acknowledgeLoss dropped.
    let from_panel = path.is_none() || path.as_deref().is_some_and(|p| crate::embroidery::replace_opened::was_picked(app, p));
    if from_panel && let Some(o) = params.as_object_mut() {
        o.remove("acknowledgeLoss");
    }
    let selection = id == "document.exportSelection";
    let given = params.get("format").and_then(Value::as_str).and_then(fileio::format).filter(|_| selection);
    let ext = given.map_or(ext, |f| f.extensions[0]);
    if let Some(o) = params.as_object_mut()
        && o.get("format").is_none()
        && selection
    {
        // VectorCraft Stitch: a pick the question follows.
        let picked = crate::embroidery::replace_opened::picking(app, |app| target_path_keeping(app, path, ext, |_| true))?;
        let e = Some(fileio::extension(&picked)).filter(|e| !e.is_empty()).unwrap_or_else(|| ext.into());
        o.insert("format".into(), serde_json::json!(e));
        path = Some(picked);
    }
    let mut v = app.session.execute(id, &params).map_err(|e| e.to_string())?;
    let bytes = take_output(&mut v)?;
    let path = match path {
        Some(p) => p,
        // VectorCraft Stitch: a pick the question follows.
        None => crate::embroidery::replace_opened::picking(app, |app| target_path(app, None, ext))?,
    };
    // VectorCraft Stitch: after the command, so that a format only read (a HUS's own) is refused
    // for its format first, and before the bytes are written. The question's Save As… writes the
    // format the route writes: Export Selection's, given or taken from the name picked.
    let written = params.get("format").and_then(Value::as_str).and_then(fileio::format).filter(|_| selection);
    let ext = written.map_or(ext, |f| f.extensions[0]);
    if let Some(r) = ask_or_refuse_losing(app, &path, ext, again, &params, from_panel)? {
        return Ok(ToFile::Asked(r));
    }
    write_reporting(app, &path, &bytes)?;
    Ok(ToFile::Written(path, v))
}

/// VectorCraft Stitch: before writing `path` over the file the active document was opened from,
/// when that loses something (what opening left out, or a SEW's or HUS's own format, which
/// VectorCraft doesn't write), as Save As and Export As check it. Whoever chose the path decides
/// who is asked (the project owner's choice): a path the person picked in a save panel
/// (`from_panel`), even one an agent's route opened, and any path while no agent's request is being
/// answered, ask the person, the question's Replace Anyway running the route `again` with
/// `params`, `path` and `acknowledgeLoss`; a path an agent gave in its request is refused in the
/// engine's own words, as `document.export` is over the control channel → `Some({pending})` while
/// it asks, `None` when nothing is lost.
pub(crate) fn ask_or_refuse_losing(
    app: &mut VectorcraftApp,
    path: &str,
    ext: &str,
    again: &str,
    params: &Value,
    from_panel: bool,
) -> Result<Option<Value>, String> {
    if from_panel || !app.ui.answering_control {
        return Ok(ask_before_losing(app, path, ext, again, params));
    }
    match app.session.active() {
        Some(st) => fileio::check_not_lossy_overwrite(st, path, params, again).map(|()| None).map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

/// File → Save as PDF: `document.exportPdf` with `params` (the Save PDF dialog's options), written
/// to `path` (else a picked or suggested name) → `{path, bytes, warnings}`, or `{pending}` while
/// the question before writing over the opened file asks. With `viewAfterSaving`, the written file
/// opens in the system viewer (not on the web, which downloads it).
pub fn export_pdf(app: &mut VectorcraftApp, params: Value) -> Result<Value, String> {
    let view = params.get("viewAfterSaving").and_then(Value::as_bool).unwrap_or(false);
    // VectorCraft Stitch: the question's Replace Anyway runs `file.export.pdf` again (upstream's e2ddeae50 and
    // 7840dd33a ask here in their own way).
    let (path, mut v) = match run_to_file(app, "document.exportPdf", "pdf", "file.export.pdf", params)? {
        ToFile::Written(path, v) => (path, v),
        ToFile::Asked(r) => return Ok(r),
    };
    if view {
        view_file(app, &path);
    }
    report_saved(app, &path, &v);
    v["path"] = Value::String(path);
    Ok(v)
}

/// `path` as an absolute `file://` URL for the system opener (bytes other than letters, digits and
/// `/-._~:` percent-encoded).
pub(crate) fn file_url(path: &str) -> String {
    let abs = std::path::absolute(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned());
    let abs = abs.replace('\\', "/");
    let mut url = String::from(if abs.starts_with('/') { "file://" } else { "file:///" });
    for b in abs.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            url.push(char::from(b));
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// File → Show in Folder: the document's file in the system file manager.
pub fn reveal(app: &mut VectorcraftApp) -> Result<Value, String> {
    let path = app.session.active().and_then(|d| d.path.clone()).ok_or("the document has never been saved")?;
    reveal_path(app, &path)?;
    Ok(json!({ "path": path }))
}

/// Show the file at `path` in the system file manager (desktop).
pub(crate) fn reveal_path(app: &mut VectorcraftApp, path: &str) -> Result<(), String> {
    app.services.reveal.as_mut().ok_or("no file manager here")?(path)
}

/// Open `path` (a file or a folder) in the system's default app for it (desktop).
pub(crate) fn open_in_app(app: &mut VectorcraftApp, path: &str) -> Result<(), String> {
    app.services.open_file.as_mut().ok_or("no app to open files here")?(path)
}

/// Edit Original: open `path` in the system's default app for it, or with Preferences › File
/// Handling › Use System Defaults for Edit Original off, in the app that made it (#5236): PhotoCraft
/// for a raster image where it is installed. Any other file, or no PhotoCraft, uses the system's app.
pub(crate) fn open_original(app: &mut VectorcraftApp, path: &str) -> Result<(), String> {
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let raster = vectorcraft_engine::cmd::fileio::readable_format(&ext).is_some_and(|f| f.raster);
    if !app.session.prefs.edit_original_system_defaults
        && raster
        && let Some(open) = app.services.open_in_photocraft.as_mut()
        && open(path)?
    {
        return Ok(());
    }
    open_in_app(app, path)
}

/// File → Export for Screens with `document.exportForScreens` params: the files go into `folder`;
/// without one the web downloads them (the ZIP, or each file) and the other frontends get them
/// back as base64. With `openLocation`, the file manager shows the first file written. When an
/// export into a folder or a download has warnings, the status bar shows the first as
/// [`report_saved`] shows a save's notes: "Saved <folder, ZIP or first download> with n notes: …".
pub fn export_for_screens(app: &mut VectorcraftApp, params: Value) -> Result<Value, String> {
    export_files(app, "document.exportForScreens", params)
}

/// [`export_for_screens`] through command `id` (`document.exportForScreens` or `assets.export`; or
/// `assets.export3D`, whose reply takes the same form and which always runs at once).
/// On the desktop with Background Export on, an export into a folder is checked, journaled and
/// prepared from the document as it is now, and the files are encoded and written on the
/// background thread ([`background`]): this returns `{background: true, status}` at once, with the
/// progress dialog's Cancel, and the status bar reports the files once they are written.
pub(crate) fn export_files(app: &mut VectorcraftApp, id: &str, params: Value) -> Result<Value, String> {
    let open_location = params.get("openLocation").and_then(Value::as_bool).unwrap_or(false);
    let folder = params.get("folder").and_then(Value::as_str).unwrap_or_default().to_string();
    // Without a folder the files come back in the reply, which the caller waits for.
    let in_background =
        app.session.prefs.background_export && app.services.write_shared.is_some() && !is_web(app) && !folder.is_empty() && id != "assets.export3D";
    if !in_background {
        // Made at once, after the exports and saves started before it.
        background::wait_all(app);
        let r = app.run(id, params)?;
        return report_exported(app, r, &folder, open_location);
    }
    let export = app.session.prepare_screen_export(id, &params).map_err(|e| e.to_string()).inspect_err(|e| app.ui.status = e.clone())?;
    let label = format!("Exporting {}", fileio::file_name(&folder));
    // The progress dialog counts the files, and its Cancel stops the export before the next one.
    let progress = Progress::of_files();
    let (reporting, asked) = (progress.clone(), progress.clone());
    let work = move |write: Writer| {
        progress::scope(&reporting, || {
            let mut write = |path: &str, bytes: &[u8]| write(path, bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")));
            export.write(&mut write).map_err(|e| e.to_string())
        })
    };
    background::run_with_progress(app, true, label, None, Some(progress), work, move |app, r| {
        // Files written before the Cancel arrived stay in the folder.
        if r.is_err() && asked.cancelled() {
            app.status(EXPORT_CANCELLED);
            return Ok(json!({ "cancelled": true }));
        }
        let r = r.inspect_err(|e| report_write_error(app, true, &folder, e))?;
        report_exported(app, r, &folder, open_location)
    })
}

/// Report the files `r` (the reply of `document.exportForScreens`) in the status bar: the count
/// written into `folder`, else the ZIP or the files downloaded (the web); with `open_location`,
/// the file manager shows the first file written.
fn report_exported(app: &mut VectorcraftApp, r: Value, folder: &str, open_location: bool) -> Result<Value, String> {
    let count = r["files"].as_array().map_or(0, Vec::len);
    let warned = r["warnings"].as_array().is_some_and(|w| !w.is_empty());
    // Files that came back as bytes: (name, base64).
    let returned: Vec<(&str, &str)> = match r["dataBase64"].as_str() {
        Some(zip) => vec![(r["name"].as_str().unwrap_or("Export.zip"), zip)],
        None => {
            r["files"].as_array().into_iter().flatten().filter_map(|f| Some((f.get("name")?.as_str()?, f.get("dataBase64")?.as_str()?))).collect()
        }
    };
    if returned.is_empty() {
        let first = r["path"].as_str().or_else(|| r["files"][0].as_str());
        let mut status = crate::i18n::msg_n(count as u64, "Exported {n} file to {folder}", "Exported {n} files to {folder}", &[("folder", folder)]);
        if warned {
            status = saved_status(r["path"].as_str().unwrap_or(folder), &r);
        }
        if open_location
            && let Some(first) = first
            && let Err(e) = reveal_path(app, first)
        {
            status = format!("{status} ({e})");
        }
        app.status(status);
    } else if let Some(download) = app.services.download.as_mut() {
        // A browser download has no folders: a file from a sub-folder (`2x/Logo@2x.png`) is named alone.
        let returned: Vec<(&str, &str)> = returned.iter().map(|(name, data)| (name.rsplit('/').next().unwrap_or(name), *data)).collect();
        for (name, data) in &returned {
            let bytes = vectorcraft_format::base64_decode(data).ok_or("the export returned unreadable data")?;
            download(name, &bytes)?;
        }
        let what = match returned.as_slice() {
            [(name, _)] => (*name).to_string(),
            files => format!("{} files", files.len()),
        };
        match returned.first().filter(|_| warned) {
            Some((name, _)) => report_saved(app, name, &r),
            None => app.status(format!("Downloaded {what}")),
        }
    }
    Ok(r)
}
