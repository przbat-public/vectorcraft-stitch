//! Writing a command's output over the file the document was opened from (VectorCraft Stitch).
//! The interface's routes that write the bytes themselves (Export Selection; Save as PDF and the
//! Save PDF dialog, which Export As › PDF with Use Artboards also opens; Save for Office Documents;
//! Export As › Text; Print to a file and the Print dialog), and Save for Web, whose files the
//! engine writes, ask first, as Save As and Export As do, when writing over that file loses
//! something: an opened HUS, which VectorCraft doesn't write, or a PES whose opening left its own
//! section out. The file is left as it was until Replace Anyway, which writes it; no Enter answers
//! the question, which has no default button. Over the control channel, given the path by the agent,
//! they are refused in the engine's own words, as `document.export` is there, unless the request says
//! `acknowledgeLoss: true`; when the person picked the file in a save panel the agent's route opened,
//! the person is asked (`the_person_who_picked_the_file_is_asked`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use egui::accesskit::{self, Node, NodeId, Role};
use serde_json::{Value, json};
use vectorcraft_engine::{EMBROIDERY_LOSS_NOTES, EMBROIDERY_NOT_WRITTEN_NOTE, Session};
use vectorcraft_testkit::machine_files::{Lzh, hus};

use crate::control::ControlRequest;
use crate::state::Dialog;
use crate::{Services, VectorcraftApp, dialogs};

/// A HUS record that sews, and the one that ends the design (the test kit's `hus` lists the kinds).
const SEWS: u8 = 0x80;
const ENDS: u8 = 0x90;
/// The zigzag's stitches, and its moves in tenths of a millimetre: along, then up or down.
const STITCHES: usize = 20;
const ALONG: i8 = 10;
const ACROSS: i8 = 20;
/// The number of the design's one thread in HUS's chart.
const THREAD: u16 = 3;
/// Where a PES header gives its PEC part's position, a little-endian u32 (as `format/pes.rs` reads it).
const PEC_POSITION: std::ops::Range<usize> = 8..12;
/// What a PDF file starts with.
const PDF_MAGIC: &[u8] = b"%PDF-";
/// What a PES file starts with.
const PES_MAGIC: &[u8] = b"#PES";
/// What a PNG file starts with.
const PNG_SIGNATURE: &[u8] = b"\x89PNG";
/// Save for Office Documents' resolution in the tests, pixels per inch (its smallest choice).
const OFFICE_PPI: u32 = 72;
/// Another of its resolutions, which isn't its default, pixels per inch.
const OFFICE_PPI_CHANGED: u32 = 300;
/// The kind of the Text Export Options dialog (`dialogs/text_export.rs`, a private module).
const TEXT_EXPORT: &str = "txtOptions";
/// The kind of the Print dialog (`dialogs/print.rs`'s `KIND`, which only the dialogs module reaches).
const PRINT_DIALOG: &str = "print";
/// The kind of the Save PDF dialog (`dialogs/save_pdf.rs`, a private module).
const SAVE_PDF_DIALOG: &str = "savePdf";
/// A PDF version the Save PDF dialog writes that isn't its default (1.7).
const OLDER_PDF: &str = "1.4";
/// What a file marked as opened holds before anything writes over it.
const AS_OPENED: &[u8] = b"as opened";
/// Notes a document is marked with, as if opening its file had left each out: more than three.
const FIVE_NOTES: [&str; 5] = ["hidden type", "hidden layers", "a pattern drawn as shapes", "art far off the page", "the file's own section"];
/// The note a document marked as opened carries, as if opening its file had left text out.
const HIDDEN_TYPE: &str = "hidden type";
/// The engine's words when it refuses to write over a file VectorCraft can't write again.
const NOT_WRITTEN_AGAIN: &str = "VectorCraft can't write it again as it is";
/// The kind of the question before writing over the opened file.
const LOSS_QUESTION: &str = super::replace_opened::KIND;
/// Words of the refusal of an agent's answer to that question.
const ONLY_THE_PERSON: &str = "Only the person at the keyboard";
/// Its buttons that write over the file and under another name.
const REPLACE_ANYWAY: &str = "Replace Anyway";
const SAVE_AS: &str = "Save As…";

/// A HUS of a short zigzag in one thread.
fn hus_file() -> Vec<u8> {
    let zigzag = (0..STITCHES).map(|i| (SEWS, ALONG, if i % 2 == 0 { ACROSS } else { -ACROSS }));
    let records: Vec<(u8, i8, i8)> = zigzag.chain([(ENDS, 0, 0)]).collect();
    hus(&records, &[THREAD], b"overwrit", &Lzh::default())
}

/// A PES as PE-Design writes one: a red rectangle the engine writes as PES, given a section of its
/// own before the PEC part and the header pointing past it, so that opening it says it leaves that
/// section out (as the engine's `writing_over_a_file_whose_opening_left_something_out_asks_first`
/// builds one).
fn pes_file() -> Vec<u8> {
    let mut s = Session::new();
    let steps = [
        ("file.new", json!({"width": 100, "height": 100, "artboards": 1})),
        ("paint.setStroke", json!({"none": true})),
        ("paint.setFill", json!({"color": "#cc2222"})),
        ("shape.rectangle", json!({"x": 20, "y": 20, "width": 40, "height": 30})),
    ];
    for (id, p) in steps {
        s.execute(id, &p).unwrap();
    }
    let r = s.execute("document.export", &json!({"format": "pes"})).unwrap();
    let pes = vectorcraft_format::base64_decode(r["dataBase64"].as_str().unwrap()).unwrap();
    let at = u32::from_le_bytes(pes[PEC_POSITION].try_into().unwrap()) as usize;
    let section = b"CEmbOne and its stitches, as PE-Design keeps them";
    let mut out = pes[..at].to_vec();
    out.extend_from_slice(section);
    out[PEC_POSITION].copy_from_slice(&u32::try_from(at + section.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&pes[at..]);
    out
}

/// The two opened files and the note the question names for each: a HUS (its own format, which
/// VectorCraft reads but doesn't write) and a PES with its own section (what opening left out).
fn cases() -> [(&'static str, Vec<u8>, &'static str); 2] {
    [("design.hus", hus_file(), EMBROIDERY_NOT_WRITTEN_NOTE), ("design.pes", pes_file(), EMBROIDERY_LOSS_NOTES[0])]
}

/// Services that read and write real files.
fn files() -> Services {
    Services {
        read: Some(Box::new(|p: &str| std::fs::read(p).map_err(|e| e.to_string()))),
        write: Some(Box::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string()))),
        ..Default::default()
    }
}

/// An app that reads and writes real files.
fn app() -> VectorcraftApp {
    VectorcraftApp::new(Session::new(), files())
}

/// The same app answering control requests, and a way to send it one.
fn controlled() -> (VectorcraftApp, Sender<ControlRequest>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (app().with_control(rx), tx)
}

fn request(app: &mut VectorcraftApp, tx: &Sender<ControlRequest>, method: &str, params: Value) -> Value {
    let (req, reply) = ControlRequest::new(method, params);
    tx.send(req).unwrap();
    app.drain_control(&egui::Context::default());
    reply.try_recv().unwrap()
}

/// A fresh folder for one test.
fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vc-ui-overwrite-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn path_in(d: &Path, name: &str) -> String {
    d.join(name).to_string_lossy().into_owned()
}

/// `bytes` written to `name` in `d` and opened in `app`, its design selected → the file's path.
fn opened(app: &mut VectorcraftApp, d: &Path, name: &str, bytes: &[u8]) -> String {
    let path = path_in(d, name);
    std::fs::write(&path, bytes).unwrap();
    crate::io::open_path(app, &path).unwrap();
    app.run("select.all", json!({})).unwrap();
    path
}

/// A new document in `app`, marked as if it had been opened from `name` in `d` and opening it had
/// left something out (as upstream's own test of Save As marks one), the file holding [`AS_OPENED`],
/// and the save panel answering that file → its path. For the routes whose save panel can only pick
/// a name of the route's own format (a PDF), where a HUS or PES name can't be picked.
fn marked_as_opened(app: &mut VectorcraftApp, d: &Path, name: &str) -> String {
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 1})).unwrap();
    let path = path_in(d, name);
    std::fs::write(&path, AS_OPENED).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(path.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    let picked = path.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    path
}

/// The detail of the question before writing over the opened file, which is the open dialog.
fn question(app: &VectorcraftApp) -> String {
    let open = app.ui.dialog.as_ref().map(|d| d.kind.clone());
    let d = app.ui.dialog.as_ref().filter(|d| d.kind == LOSS_QUESTION);
    d.unwrap_or_else(|| panic!("the question isn't the open dialog: {open:?}")).str("detail")
}

/// The command the question's Replace Anyway runs (the route again, with `acknowledgeLoss`), which
/// the app keeps.
fn runs_on_ok(app: &VectorcraftApp) -> String {
    super::replace_opened::pending(app).map(|q| q.route.command.clone()).unwrap_or_default()
}

/// Replace Anyway on the question (`dialogs::confirm`, standing for the person's click): it writes,
/// and asks nothing more.
fn ok(app: &mut VectorcraftApp) {
    dialogs::confirm(app).unwrap();
    assert!(app.ui.dialog.is_none(), "a dialog after OK: {:?}", app.ui.dialog.as_ref().map(|d| &d.kind));
}

/// The bytes command `id` makes with `params`, as it returns them.
fn output(app: &mut VectorcraftApp, id: &str, params: Value) -> Vec<u8> {
    let r = app.session.execute(id, &params).unwrap();
    vectorcraft_format::base64_decode(r["dataBase64"].as_str().unwrap()).unwrap()
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// Export Selection given the opened file's path (a request's path; the Command Palette and a
/// shortcut pick it in the save panel: `export_selection_picking_the_opened_file_asks_or_refuses_its_format`)
/// asks first, naming what writing over the file loses, leaves the file as it was, and Replace Anyway
/// writes what the command makes; another file is written at once.
#[test]
fn export_selection_over_the_opened_file_asks_first() {
    let d = dir("selection");
    for (name, bytes, note) in cases() {
        let mut app = app();
        let path = opened(&mut app, &d, name, &bytes);
        let other = path_in(&d, "other.dst");
        let r = app.run("document.exportSelection", json!({"path": other, "format": "dst"})).unwrap();
        assert!(r.get("pending").is_none() && std::fs::metadata(&other).is_ok(), "{name}: another file is written at once: {r}");
        let r = app.run("document.exportSelection", json!({"path": path, "format": "dst"})).unwrap();
        assert_eq!(r["pending"], LOSS_QUESTION, "{name}: {r}");
        assert!(question(&app).contains(note), "{name}: {}", question(&app));
        assert_eq!(runs_on_ok(&app), "document.exportSelection", "{name}");
        assert_eq!(read(&path), bytes, "{name}: nothing is written before OK");
        ok(&mut app);
        assert_eq!(read(&path), output(&mut app, "document.exportSelection", json!({"format": "dst"})), "{name}");
        std::fs::remove_file(&other).unwrap();
    }
    std::fs::remove_dir_all(d).ok();
}

/// What a gzip file starts with (a VectorCraft document saved with Use Compression).
const GZIP_MAGIC: &[u8] = &[0x1f, 0x8b];
/// What a legacy `.ai` file (version 7) starts with: PostScript's comment.
const POSTSCRIPT_MAGIC: &[u8] = b"%!PS-Adobe";
/// Where the rectangle of the SVG options' test starts across, points: more decimals than one.
const FINE_X: f64 = 10.12345;

/// Save As of the document marked as opened from `name`, its save panel picking that file, asks
/// first; Replace Anyway then shows the format's options (dialog `options_kind`), as any save under
/// another name does (the project owner's choice), with nothing written yet, and their OK, `field`
/// set to `value`, writes with the person's yes, asking nothing more → the file written.
fn options_after_replace_anyway(tag: &str, name: &str, options_kind: &str, field: &str, value: Value) -> Vec<u8> {
    let d = dir(tag);
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, name);
    app.run("shape.rectangle", json!({"x": FINE_X, "y": 10, "width": 40, "height": 30})).unwrap();
    assert_eq!(app.run("file.saveAs", json!({})).unwrap()["pending"], LOSS_QUESTION, "{name}");
    dialogs::confirm(&mut app).unwrap();
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(options_kind), true), "{name}: the format's options, nothing written yet");
    app.ui.dialog.as_mut().unwrap().fields.insert(field.into(), value);
    let _ = dialogs::confirm(&mut app);
    crate::background::wait_all(&mut app);
    assert_ne!(kind(&app), Some(LOSS_QUESTION), "{name}: no second question");
    let written = read(&path);
    std::fs::remove_dir_all(d).ok();
    written
}

/// A PDF: Save PDF shows after Replace Anyway, and its PDF version is the one written.
#[test]
fn replace_anyway_after_a_save_panel_shows_save_pdf() {
    let written = options_after_replace_anyway("options-pdf", "design.pdf", SAVE_PDF_DIALOG, "compatibility", json!(OLDER_PDF));
    assert!(written.starts_with(format!("%PDF-{OLDER_PDF}").as_bytes()), "written as PDF {OLDER_PDF}");
}

/// A VectorCraft document: the save options show, and Use Compression chosen there is used.
#[test]
fn replace_anyway_after_a_save_panel_shows_the_native_save_options() {
    let written = options_after_replace_anyway("options-native", "design.vectorcraft", dialogs::save_options::KIND, "compress", json!(true));
    assert!(written.starts_with(GZIP_MAGIC), "written compressed");
}

/// A `.ai`: the save options show, and the Version chosen there (legacy, 7) is used.
#[test]
fn replace_anyway_after_a_save_panel_shows_the_ai_save_options() {
    let written = options_after_replace_anyway("options-ai", "design.ai", dialogs::save_options::KIND, "aiVersion", json!("7"));
    assert!(written.starts_with(POSTSCRIPT_MAGIC), "written as a legacy .ai");
}

/// An SVG: SVG Options show, their OK asks no second question, and their decimals are used.
#[test]
fn replace_anyway_after_a_save_panel_shows_svg_options_and_asks_once() {
    let written = options_after_replace_anyway("options-svg", "design.svg", dialogs::svg_options::KIND, "decimals", json!(1));
    let text = String::from_utf8_lossy(&written);
    assert!(text.contains("10.1") && !text.contains("10.12"), "one decimal: {text}");
}

/// An agent can't make its own path the person's pick: `ui.dialog.set` refuses the mark of a path
/// picked in a save panel on Save PDF, whole (nothing is set), and the opened file's path the agent
/// then sets is its own, refused in the engine's words, not asked of the person.
#[test]
fn an_agent_cant_make_its_path_the_persons_pick() {
    let d = dir("pick-mark");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.export.pdf", "params": {}}));
    assert_eq!((r["ok"].clone(), kind(&app)), (json!(true), Some(SAVE_PDF_DIALOG)), "Save PDF opens: {r}");
    let marked = json!({"fields": [{"field": "path", "value": path}, {"field": super::replace_opened::PICKED, "value": path}]});
    let set = request(&mut app, &tx, "ui.dialog.set", marked);
    request(&mut app, &tx, "ui.dialog.set", json!({"field": "path", "value": path}));
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    let refused = r["error"].as_str().is_some_and(|e| e.contains("acknowledgeLoss"));
    assert_eq!(
        (set["ok"].clone(), refused, read(&path) == AS_OPENED),
        (json!(false), true, true),
        "the mark refused, the path the agent's: {set} {r}"
    );
    std::fs::remove_dir_all(d).ok();
}

/// The exporter plug-in the parameters' test installs (plug-ins are the whole process's: it removes
/// it again), and its file's extension.
const TEST_EXPORTER: &str = "test.overwrite.parameters";
const TEST_EXPORTER_EXT: &str = "tov";

/// An exporter plug-in's parameters dialog writes while still open, as EPS and SVG Options do: its OK
/// over the opened file asks, and Cancel on the question brings it back with its fields.
#[test]
fn cancel_on_the_question_brings_back_an_exporters_parameters() {
    use vectorcraft_plugins::wat as tpl;
    let d = dir("exporter-parameters");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, &format!("opened.{TEST_EXPORTER_EXT}"));
    let params = r#"{"density":{"type":"number","min":0,"max":10,"default":4}}"#;
    let manifest = tpl::exporter(TEST_EXPORTER, &format!(r#"["{TEST_EXPORTER_EXT}"]"#), params);
    let wasm = wat::parse_str(tpl::echo_exporter(&manifest, tpl::Echo::Params)).unwrap();
    app.run("plugin.install", json!({"dataBase64": vectorcraft_format::base64_encode(&wasm)})).unwrap();
    // Export As's OK: its save panel picks the opened file, then the exporter's parameters.
    app.run("file.exportAs", json!({"format": TEST_EXPORTER_EXT})).unwrap();
    let _ = dialogs::confirm(&mut app);
    let parameters = kind(&app) == Some(dialogs::plugin::EXPORT_KIND);
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("density".into(), json!(7));
    }
    let before = app.ui.dialog.as_ref().map(options);
    let asked = dialogs::confirm(&mut app).ok().and_then(|r| r["pending"].as_str().map(str::to_string));
    dialogs::cancel(&mut app);
    let back = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::plugin::EXPORT_KIND).map(options);
    app.run("plugin.remove", json!({"id": TEST_EXPORTER})).unwrap();
    assert!(parameters, "the exporter's parameters after the panel");
    assert_eq!(asked.as_deref(), Some(LOSS_QUESTION), "their OK asks");
    assert_eq!(back, before, "Cancel brings them back with their fields");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// The yes Replace Anyway carries into Save PDF is the person's: an agent's OK of that dialog asks
/// the person again, and writes nothing.
#[test]
fn an_agents_ok_of_the_options_replace_anyway_opened_asks_again() {
    let d = dir("options-agent");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "design.pdf");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    assert_eq!(app.run("file.saveAs", json!({})).unwrap()["pending"], LOSS_QUESTION);
    dialogs::confirm(&mut app).unwrap();
    assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "Save PDF after Replace Anyway");
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    crate::background::wait_all(&mut app);
    assert_eq!((r["result"]["pending"].as_str(), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "asked again: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// The kind of PNG Options (`dialogs/png_options.rs`'s kind for a PNG).
const PNG_OPTIONS: &str = "pngOptions";

/// Export As PNG… with no path, its save panel given a name the app completes to the opened file,
/// asks one question, the loss's, at PNG Options' OK: none about replacing a file first.
#[test]
fn export_as_png_picking_the_opened_file_asks_one_question() {
    let d = dir("png-one-question");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.png");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let typed = path_in(&d, "opened");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let _ = app.run("file.export.png", json!({}));
    assert_eq!(kind(&app), Some(PNG_OPTIONS), "PNG Options, not a question about replacing the file");
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "the loss's question at its OK");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Over the control channel, Export As PNG… with no path picks in its save panel, which the person
/// answered with the opened file: a request's `acknowledgeLoss` doesn't carry into PNG Options, whose
/// OK then asks the person rather than writes.
#[test]
fn export_as_pngs_panel_drops_a_requests_yes() {
    let d = dir("png-request-yes");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.png");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.export.png", "params": {"acknowledgeLoss": true}}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(kind(&app), Some(PNG_OPTIONS));
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    crate::background::wait_all(&mut app);
    assert_eq!((r["result"]["pending"].as_str(), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "the person asked, nothing written: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// A legacy `.ai` save, Version 7 chosen in the save options after Save As's panel, writes a file per
/// artboard: the one that is the opened file (`poster-Back.ai`) is asked about before anything is
/// written, over the save options, which Cancel brings back; Replace Anyway writes both artboards'
/// files.
#[test]
fn a_legacy_ai_saves_file_per_artboard_is_asked_about() {
    let d = dir("legacy-ai");
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 2})).unwrap();
    for (index, name) in [(0, "Front"), (1, "Back")] {
        app.run("artboard.rename", json!({"index": index, "name": name})).unwrap();
    }
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let back = path_in(&d, "poster-Back.ai");
    std::fs::write(&back, AS_OPENED).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(back.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    let poster = path_in(&d, "poster.ai");
    app.services.pick_save = Some(Box::new(move |_| Some(poster.clone())));
    app.run("file.saveAs", json!({})).unwrap();
    assert_eq!(kind(&app), Some(dialogs::save_options::KIND), "the save options after the panel");
    app.ui.dialog.as_mut().unwrap().fields.insert("aiVersion".into(), json!("7"));
    let before = options(app.ui.dialog.as_ref().unwrap());
    let r = dialogs::confirm(&mut app);
    let asked = super::replace_opened::pending(&app).map(|q| q.path.clone());
    assert_eq!(asked.as_deref(), Some(back.as_str()), "asked about the Back artboard's file: {r:?}");
    assert_eq!(read(&back), AS_OPENED, "nothing written");
    dialogs::cancel(&mut app);
    let open = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::save_options::KIND).map(options);
    assert_eq!(open, Some(before), "Cancel brings back the save options");
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "asked again");
    ok(&mut app);
    crate::background::wait_all(&mut app);
    assert_ne!(read(&back), AS_OPENED, "Replace Anyway writes it");
    assert!(std::fs::metadata(path_in(&d, "poster-Front.ai")).is_ok(), "and the Front artboard's");
    std::fs::remove_dir_all(d).ok();
}

/// Save As… on the question Export Selection asked, its format taken from the opened PES picked in
/// its save panel, offers and writes that format: its panel suggests a `.pes` copy, and the copy is a
/// PES; no `.png` is written.
#[test]
fn save_as_on_export_selections_question_writes_the_format_picked() {
    let d = dir("selection-save-as");
    let mut app = app();
    let bytes = pes_file();
    let path = opened(&mut app, &d, "design.pes", &bytes);
    let picked = path.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    assert_eq!(app.run("document.exportSelection", json!({})).unwrap()["pending"], LOSS_QUESTION);
    let suggested = panel_answering(&mut app, Some(path_in(&d, "copy")));
    super::replace_opened::choose_save_as(&mut app).unwrap();
    let suggests_pes = suggested.borrow().first().is_some_and(|n| n.ends_with(" copy.pes"));
    let pes = std::fs::read(path_in(&d, "copy.pes")).unwrap_or_default().starts_with(PES_MAGIC);
    let png = std::fs::metadata(path_in(&d, "copy.png")).is_ok();
    assert_eq!((suggests_pes, pes, png), (true, true, false), "a .pes suggested, a PES written, no .png: {:?}", suggested.borrow());
    assert_eq!(read(&path), bytes);
    std::fs::remove_dir_all(d).ok();
}

/// Export Selection with no format, the save panel picking the opened file: the format comes from
/// its name, so a PES asks first and Replace Anyway writes it, and a HUS is refused as a format VectorCraft
/// doesn't write, never asked about (the check comes after the command's own).
#[test]
fn export_selection_picking_the_opened_file_asks_or_refuses_its_format() {
    let d = dir("picked");
    for (name, bytes, _) in cases() {
        let mut app = app();
        let path = opened(&mut app, &d, name, &bytes);
        let picked = path.clone();
        app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
        let r = app.run("document.exportSelection", json!({}));
        if name.ends_with(".hus") {
            let e = r.unwrap_err();
            assert!(e.contains("can be opened but not written"), "{e}");
            assert!(app.ui.dialog.is_none(), "{name}: not asked");
            assert_eq!(read(&path), bytes, "{name}");
            continue;
        }
        assert_eq!(r.unwrap()["pending"], LOSS_QUESTION, "{name}");
        assert_eq!(runs_on_ok(&app), "document.exportSelection", "{name}");
        assert_eq!(read(&path), bytes, "{name}: nothing is written before OK");
        ok(&mut app);
        let written = read(&path);
        assert!(written.starts_with(PES_MAGIC) && written != bytes, "{name}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// Save as PDF given the opened file's path asks first; so does the Save PDF dialog's OK (as
/// Export As › PDF with Use Artboards and File › Save as PDF… open it), whose question stays open
/// when the dialog closes, and Replace Anyway writes the PDF; another file is written at once.
#[test]
fn save_as_pdf_over_the_opened_file_asks_first() {
    let d = dir("pdf");
    for (name, bytes, note) in cases() {
        let mut app = app();
        let path = opened(&mut app, &d, name, &bytes);
        let other = path_in(&d, "other.pdf");
        let r = app.run("file.export.pdf", json!({"path": other})).unwrap();
        assert!(r.get("pending").is_none() && read(&other).starts_with(PDF_MAGIC), "{name}: another file is written at once: {r}");
        assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION, "{name}");
        assert_eq!(runs_on_ok(&app), "file.export.pdf", "{name}");
        dialogs::cancel(&mut app);
        crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
        assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "{name}");
        assert!(question(&app).contains(note), "{name}: {}", question(&app));
        assert_eq!(runs_on_ok(&app), "file.export.pdf", "{name}: the dialog's OK runs again");
        assert_eq!(read(&path), bytes, "{name}: nothing is written before OK");
        ok(&mut app);
        assert!(read(&path).starts_with(PDF_MAGIC), "{name}");
        std::fs::remove_file(&other).unwrap();
    }
    std::fs::remove_dir_all(d).ok();
}

/// Save for Office Documents' dialog and Print to a PDF file, given the opened HUS's path, ask
/// first, the dialog keeping the question open when it closes; Replace Anyway writes them.
#[test]
fn save_for_office_and_print_to_a_file_ask_first() {
    let d = dir("office-print");
    let [(name, bytes, note), _] = cases();
    let mut app = app();
    let path = opened(&mut app, &d, name, &bytes);
    let office = json!({"ppi": OFFICE_PPI, "transparent": false, "artboard": 0});
    let mut fields = office.clone();
    fields["path"] = json!(path);
    app.ui.dialog = Some(Dialog::new(dialogs::office_export::KIND, fields));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    assert!(question(&app).contains(note), "{}", question(&app));
    assert_eq!(runs_on_ok(&app), "document.exportForOffice");
    assert_eq!(read(&path), bytes, "nothing is written before OK");
    ok(&mut app);
    assert_eq!(read(&path), output(&mut app, "document.exportForOffice", office));
    // Print… to a PDF file, over the HUS again (the document still came from it).
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(app.run("file.print", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    assert!(question(&app).contains(note), "{}", question(&app));
    assert_eq!(runs_on_ok(&app), "file.print");
    assert_eq!(read(&path), bytes, "nothing is printed before OK");
    ok(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC));
    std::fs::remove_dir_all(d).ok();
}

/// Export As › PDF with Use Artboards and Export As › Text, the save panel picking the file the
/// document was opened from: the dialog each opens (Save PDF, Text Export Options) asks first on
/// OK and keeps the question open, and Replace Anyway writes the file. As in upstream's own test of Save As,
/// the document is a new one marked as if opening the file had left something out.
#[test]
fn export_as_pdf_with_artboards_and_text_ask_first() {
    let d = dir("export-as");
    for (format, name, kind, again) in
        [("pdf", "opened.pdf", SAVE_PDF_DIALOG, "file.export.pdf"), ("txt", "opened.txt", TEXT_EXPORT, "document.export")]
    {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, name);
        app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
        app.run("file.exportAs", json!({"format": format, "useArtboards": format == "pdf"})).unwrap();
        // Export As's OK: the save panel, then the format's dialog.
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.kind.as_str()), Some(kind), "{format}");
        assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "{format}");
        assert!(question(&app).contains(HIDDEN_TYPE), "{format}: {}", question(&app));
        assert_eq!(runs_on_ok(&app), again, "{format}");
        assert_eq!(read(&path), AS_OPENED, "{format}: nothing is written before OK");
        ok(&mut app);
        assert_ne!(read(&path), AS_OPENED, "{format}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// File › Print… with Print to File (its Printer list's PDF File, chosen when there is no print
/// service), the save panel picking the file the document was opened from: after Print the question
/// is the open dialog and the file is untouched, and Replace Anyway writes the PDF and leaves no dialog.
#[test]
fn print_to_a_file_from_its_dialog_asks_first() {
    let d = dir("print-dialog");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    app.run("file.print", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.kind.as_str()), Some(PRINT_DIALOG));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    assert!(question(&app).contains(HIDDEN_TYPE), "{}", question(&app));
    assert_eq!(runs_on_ok(&app), "file.print");
    assert_eq!(read(&path), AS_OPENED, "nothing is printed before OK");
    ok(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC));
    std::fs::remove_dir_all(d).ok();
}

/// Save as PDF's dialog with no path, its save panel (`run_to_file`'s own) picking the file the
/// document was opened from, as upstream's 7840dd33a tests it: the question is the open dialog and
/// the file is untouched; Replace Anyway writes the PDF.
#[test]
fn save_as_pdf_picking_the_opened_file_in_its_panel_asks_first() {
    let d = dir("pdf-picked");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    crate::dialogs::open_save_pdf(&mut app, &json!({})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    assert!(question(&app).contains(HIDDEN_TYPE), "{}", question(&app));
    assert_eq!(runs_on_ok(&app), "file.export.pdf");
    assert_eq!(read(&path), AS_OPENED, "nothing is written before OK");
    ok(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC));
    std::fs::remove_dir_all(d).ok();
}

/// One frame of the dialogs with Enter pressed (`pressed`) or let go.
fn enter(app: &mut VectorcraftApp, ctx: &egui::Context, pressed: bool) {
    let key = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    let mut out = ctx.run_ui(egui::RawInput { events: vec![key], ..Default::default() }, |ui| dialogs::show(app, ui.ctx()));
    out.textures_delta.clear();
}

/// The kind of the open dialog.
fn kind(app: &VectorcraftApp) -> Option<&str> {
    app.ui.dialog.as_ref().map(|d| d.kind.as_str())
}

/// The question a save panel's pick raised over `path` (which holds `before`), with the Enter that
/// closed the panel still held: neither that Enter nor a new one answers it, since it has no
/// default button, and the file stays as it was; a click on Replace Anyway (`dialogs::confirm`
/// standing for it) writes the file.
fn enter_never_answers(app: &mut VectorcraftApp, path: &str, before: &[u8], route: &str) {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    assert!(!question(app).is_empty(), "{route}: the question asks");
    enter(app, &ctx, true);
    assert_eq!(kind(app), Some(LOSS_QUESTION), "{route}: the Enter still held isn't the question's");
    assert_eq!(read(path), before, "{route}: nothing written");
    enter(app, &ctx, false);
    enter(app, &ctx, true);
    crate::background::wait_all(app);
    assert_eq!(kind(app), Some(LOSS_QUESTION), "{route}: a new Enter answers nothing either");
    assert_eq!(read(path), before, "{route}: nothing written yet");
    // Replace Anyway; a save the panel picked shows the format's options next (Save PDF, the project
    // owner's choice), and their OK writes.
    dialogs::confirm(app).unwrap();
    if kind(app) == Some(SAVE_PDF_DIALOG) {
        dialogs::confirm(app).unwrap();
    }
    assert!(app.ui.dialog.is_none(), "{route}: a dialog after Replace Anyway: {:?}", kind(app));
    crate::background::wait_all(app);
    assert_ne!(read(path), before, "{route}: a click on Replace Anyway writes");
}

/// The question answers no Enter, neither the one that closed the save panel nor a new one: Export
/// Selection from the Command Palette and Export As › PES, the panel picking the opened PES; and
/// Save As, Save as PDF's dialog with no path, Print…, Save for Web and EPS Options opened on its
/// own, the panel picking the file a new document is marked as opened from.
#[test]
fn enter_never_answers_the_question() {
    let d = dir("held-enter");
    for route in ["document.exportSelection", "file.exportAs"] {
        let mut app = app();
        let bytes = pes_file();
        let path = opened(&mut app, &d, "design.pes", &bytes);
        let picked = path.clone();
        app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
        if route == "file.exportAs" {
            // Export As's own dialog first; its OK opens the save panel.
            app.run(route, json!({"format": "pes"})).unwrap();
            dialogs::confirm(&mut app).unwrap();
        } else {
            app.run(route, json!({})).unwrap();
        }
        enter_never_answers(&mut app, &path, &bytes, route);
    }
    for (route, name) in [
        ("file.saveAs", "opened.pdf"),
        (SAVE_PDF_DIALOG, "opened.pdf"),
        (PRINT_DIALOG, "opened.pdf"),
        ("file.saveForWeb", "opened.png"),
        ("ui.epsOptionsDialog", "opened.eps"),
    ] {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, name);
        // Some art: an EPS of no art isn't written.
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        match route {
            SAVE_PDF_DIALOG => crate::dialogs::open_save_pdf(&mut app, &json!({})).map(|_| ()).unwrap(),
            PRINT_DIALOG => app.run("file.print", json!({})).map(|_| ()).unwrap(),
            "file.saveForWeb" => app.run(route, json!({"format": "png24"})).map(|_| ()).unwrap(),
            _ => app.run(route, json!({})).map(|_| ()).unwrap(),
        }
        // A dialog's own OK, then the save panel.
        if matches!(route, SAVE_PDF_DIALOG | PRINT_DIALOG | "ui.epsOptionsDialog") {
            dialogs::confirm(&mut app).unwrap();
        }
        enter_never_answers(&mut app, &path, AS_OPENED, route);
    }
    std::fs::remove_dir_all(d).ok();
}

/// The room the app's window has in the frame tests.
const SCREEN: egui::Vec2 = egui::vec2(1600.0, 900.0);
/// A frame's length in the frame tests, seconds (a 60 Hz screen's).
const FRAME: f64 = 1.0 / 60.0;
/// A moment before the questions' half-second wait is over, seconds.
const BEFORE_HALF_SECOND: f64 = 0.4;
/// Notes enough for the question's list to scroll (it shows about five).
const LONG_LIST: usize = 30;
/// The most the question is tall with a list that scrolls, points: its heading, the lines over and
/// under the list, the list's most (96 points), the buttons and the window's margins (an estimate).
const QUESTION_MOST_HEIGHT: f64 = 320.0;

/// A context for whole frames of the app, its accessibility tree on.
fn frame_context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx
}

/// One whole frame of the app (its logic and its window) at `time`, in seconds, with `events` →
/// the nodes of its accessibility tree.
fn app_frame(app: &mut VectorcraftApp, ctx: &egui::Context, time: f64, events: Vec<egui::Event>) -> Vec<(NodeId, Node)> {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let mut raw = egui::RawInput { time: Some(time), screen_rect: Some(screen), events, ..Default::default() };
    // An agent's input waiting (`ui.click`, `ui.key`) comes in this frame, as the hosts take it.
    app.raw_input_hook(ctx, &mut raw);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default()
}

/// The button labelled `label` among `nodes`.
fn button<'a>(nodes: &'a [(NodeId, Node)], label: &str) -> (NodeId, &'a Node) {
    let found = nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some(label));
    found.map(|(id, n)| (*id, n)).unwrap_or_else(|| panic!("no {label} button"))
}

/// The middle of node `n` on the screen.
fn middle(n: &Node) -> egui::Pos2 {
    let b = n.bounds().expect("a node with bounds");
    egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// The primary mouse button pressed (`down`) or let go at `at`.
fn mouse(at: egui::Pos2, down: bool) -> Vec<egui::Event> {
    let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
    vec![egui::Event::PointerMoved(at), press]
}

/// `key` pressed (`down`) or let go.
fn key(key: egui::Key, down: bool) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: down, repeat: false, modifiers: Default::default() }
}

/// A screen reader's request to give node `id` the keyboard.
fn focus(id: NodeId) -> egui::Event {
    let request = accesskit::ActionRequest { action: accesskit::Action::Focus, target_node: id, target_tree: accesskit::TreeId::ROOT, data: None };
    egui::Event::AccessKitActionRequest(request)
}

/// The app's frames one after another, from a clock of their own.
struct Frames {
    ctx: egui::Context,
    time: f64,
}

impl Frames {
    /// The first frames of the app: the interface's fonts are the context's after them.
    fn new(app: &mut VectorcraftApp) -> Self {
        let mut f = Frames { ctx: frame_context(), time: 0.0 };
        f.next(app, vec![]);
        f.next(app, vec![]);
        f
    }

    /// The next frame, one frame's length later, with `events` → its accessibility tree.
    fn next(&mut self, app: &mut VectorcraftApp, events: Vec<egui::Event>) -> Vec<(NodeId, Node)> {
        self.time += FRAME;
        app_frame(app, &self.ctx, self.time, events)
    }

    /// A frame `seconds` after the last one, with nothing pressed.
    fn after(&mut self, app: &mut VectorcraftApp, seconds: f64) -> Vec<(NodeId, Node)> {
        self.time += seconds;
        app_frame(app, &self.ctx, self.time, vec![])
    }

    /// Frames until the input an agent sent has all come in (one of its events a frame, as the
    /// hosts take it), and one more for what it pressed to answer.
    fn delivered(&mut self, app: &mut VectorcraftApp) {
        while !app.synthetic.is_empty() {
            self.next(app, vec![]);
        }
        self.next(app, vec![]);
    }

    /// How long the question waits before its buttons answer.
    fn wait(&self) -> f64 {
        super::ANSWER_WAIT_SECS
    }

    /// The next frame, as [`Frames::next`] with nothing pressed → the shapes it painted, each group
    /// of shapes taken apart.
    fn painted(&mut self, app: &mut VectorcraftApp) -> Vec<egui::Shape> {
        self.time += FRAME;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
        let mut raw = egui::RawInput { time: Some(self.time), screen_rect: Some(screen), ..Default::default() };
        app.raw_input_hook(&self.ctx, &mut raw);
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
        let (mut shapes, mut todo) = (vec![], out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>());
        while let Some(shape) = todo.pop() {
            match shape {
                egui::Shape::Vec(group) => todo.extend(group),
                shape => shapes.push(shape),
            }
        }
        shapes
    }
}

/// A click on `at` over two frames (pressed, let go).
fn click(f: &mut Frames, app: &mut VectorcraftApp, at: egui::Pos2) {
    f.next(app, mouse(at, true));
    f.next(app, mouse(at, false));
}

/// The question's buttons answer only once it is armed, as the Live bar's question is: within half a
/// second of the question showing (egui sizes a new window in its first frame), a click on Replace
/// Anyway, Enter, and Space on Replace Anyway with the keyboard answer nothing; once that time has
/// passed with nothing held, a click on it writes the file. Escape closes the question at once.
#[test]
fn a_click_or_key_as_the_question_shows_answers_nothing() {
    let d = dir("armed");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    let ask = |app: &mut VectorcraftApp| {
        crate::dialogs::open_save_pdf(app, &json!({"path": path})).unwrap();
        assert_eq!(dialogs::confirm(app).unwrap()["pending"], LOSS_QUESTION);
    };
    ask(&mut app);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let (ok_id, ok_node) = button(&nodes, REPLACE_ANYWAY);
    let ok_at = middle(ok_node);
    click(&mut f, &mut app, ok_at);
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "a click as it shows answers nothing");
    f.next(&mut app, vec![key(egui::Key::Enter, true)]);
    f.next(&mut app, vec![key(egui::Key::Enter, false)]);
    f.next(&mut app, vec![focus(ok_id)]);
    f.next(&mut app, vec![key(egui::Key::Space, true)]);
    f.next(&mut app, vec![key(egui::Key::Space, false)]);
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "nor Enter, nor Space on Replace Anyway");
    assert!(f.time < f.wait(), "all within the wait: {}", f.time);
    let wait = f.wait();
    f.after(&mut app, wait);
    click(&mut f, &mut app, ok_at);
    crate::background::wait_all(&mut app);
    assert_ne!(kind(&app), Some(LOSS_QUESTION), "a click on Replace Anyway once armed answers");
    assert!(read(&path).starts_with(PDF_MAGIC), "and writes");
    // Escape at once.
    std::fs::write(&path, AS_OPENED).unwrap();
    ask(&mut app);
    f.next(&mut app, vec![]);
    f.next(&mut app, vec![key(egui::Key::Escape, true)]);
    assert_ne!(kind(&app), Some(LOSS_QUESTION), "Escape closes it at once");
    assert_eq!(read(&path), AS_OPENED, "writing nothing");
    std::fs::remove_dir_all(d).ok();
}

/// The fields of `d` but its own state (`__` fields).
fn options(d: &Dialog) -> serde_json::Map<String, Value> {
    d.fields.iter().filter(|(k, _)| !k.starts_with("__")).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Open the dialog of `kind` on the document marked as opened from `path`, writing there: Save PDF
/// and Save for Web given the path, Save for Office Documents and Text Export Options with their
/// fields (two of Save for Office's changed from its defaults), and Print, whose save panel picks
/// the path.
fn open_writing_over(app: &mut VectorcraftApp, kind: &str, path: &str) {
    match kind {
        SAVE_PDF_DIALOG => crate::dialogs::open_save_pdf(app, &json!({"path": path})).map(|_| ()).unwrap(),
        PRINT_DIALOG => app.run("file.print", json!({})).map(|_| ()).unwrap(),
        dialogs::save_for_web::KIND => {
            crate::dialogs::save_for_web::open(app).unwrap();
            let fields = &mut app.ui.dialog.as_mut().unwrap().fields;
            fields.insert("path".into(), json!(path));
            fields.insert("format".into(), json!("png24"));
        }
        TEXT_EXPORT => {
            let fields = json!({"format": "txt", "path": path, "encoding": "utf8", "lineEndings": "lf", "selectionOnly": false});
            app.ui.dialog = Some(Dialog::new(TEXT_EXPORT, fields));
        }
        _ => {
            let fields = json!({"ppi": OFFICE_PPI_CHANGED, "transparent": true, "artboard": 0, "path": path});
            app.ui.dialog = Some(Dialog::new(dialogs::office_export::KIND, fields));
        }
    }
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.kind.as_str()), Some(kind));
}

/// Command, as a Mac's host sends it: both of egui's flags for it.
const MAC_COMMAND: egui::Modifiers = egui::Modifiers { alt: false, ctrl: false, shift: false, mac_cmd: true, command: true };

/// Period pressed with `modifiers`.
fn period(modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key: egui::Key::Period, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// On a Mac, Command-Period cancels the progress window that an export, an open, a plug-in run and
/// Image Trace show, as Escape does: its Cancel.
#[test]
fn command_period_cancels_the_progress_window_on_a_mac() {
    let ctx = egui::Context::default();
    ctx.set_os(egui::os::OperatingSystem::Mac);
    let mut pressed = None;
    let mut out = ctx.run_ui(egui::RawInput { events: vec![period(MAC_COMMAND)], ..Default::default() }, |ui| {
        pressed = crate::export_progress::window(ui.ctx(), "command-period-progress", "Exporting", |_| {});
    });
    out.textures_delta.clear();
    assert_eq!(pressed, Some(crate::export_progress::Pressed::Cancel));
}

/// On a Mac, Command-Period cancels the question with Shift held too, which some layouts need to type
/// the period (French and Belgian AZERTY): the chord is matched as egui matches its own.
#[test]
fn command_period_with_shift_cancels_the_question_on_a_mac() {
    let d = dir("command-period-shift");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    f.ctx.set_os(egui::os::OperatingSystem::Mac);
    open_writing_over(&mut app, SAVE_PDF_DIALOG, &path);
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let shifted = egui::Modifiers { shift: true, ..MAC_COMMAND };
    f.next(&mut app, vec![period(shifted)]);
    assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "cancelled: Save PDF again");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// On a Mac, Command-Period with a dropdown open in a dialog closes the dropdown, as Escape does, and
/// leaves the dialog open.
#[test]
fn command_period_closes_a_dropdown_open_in_a_dialog() {
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    let mut f = Frames::new(&mut app);
    f.ctx.set_os(egui::os::OperatingSystem::Mac);
    crate::dialogs::open_save_pdf(&mut app, &json!({})).unwrap();
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    // A dropdown in Save PDF's own window: the app's bars behind the dialog have dropdowns too.
    let window = nodes.iter().find(|(_, n)| n.role() == Role::Window && n.label() == Some("Save PDF")).map(|(id, _)| *id).expect("Save PDF's window");
    let inside = under(&nodes, window);
    let dropdown =
        nodes.iter().find(|(id, n)| n.role() == Role::ComboBox && inside.contains(id)).map(|(_, n)| middle(n)).expect("a dropdown in Save PDF");
    click(&mut f, &mut app, dropdown);
    f.next(&mut app, vec![]);
    assert!(egui::Popup::is_any_open(&f.ctx), "the dropdown opened");
    f.next(&mut app, vec![period(MAC_COMMAND)]);
    f.next(&mut app, vec![]);
    let closed = !egui::Popup::is_any_open(&f.ctx);
    assert_eq!((closed, kind(&app)), (true, Some(SAVE_PDF_DIALOG)), "the dropdown closed, the dialog open");
}

/// Cancel on the question a dialog's OK raised shows that dialog again, with the options it had,
/// and the status bar says that nothing was written; so does Escape. For the Save PDF, Save for
/// Office Documents, Text Export Options, Print and Save for Web dialogs.
#[test]
fn cancel_on_the_question_brings_back_its_dialog() {
    let d = dir("cancel-back");
    let dialogs_writing = [
        (SAVE_PDF_DIALOG, "opened.pdf"),
        (dialogs::office_export::KIND, "opened.png"),
        (TEXT_EXPORT, "opened.txt"),
        (PRINT_DIALOG, "opened.pdf"),
        (dialogs::save_for_web::KIND, "opened.png"),
    ];
    for (dialog, name) in dialogs_writing {
        for escape in [false, true] {
            let mut app = app();
            let path = marked_as_opened(&mut app, &d, name);
            // Type, so that Text Export has some to write.
            app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
            let mut f = Frames::new(&mut app);
            open_writing_over(&mut app, dialog, &path);
            let before = options(app.ui.dialog.as_ref().unwrap());
            assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "{dialog}");
            if escape {
                f.next(&mut app, vec![key(egui::Key::Escape, true)]);
            } else {
                dialogs::cancel(&mut app);
            }
            let back = app.ui.dialog.as_ref().filter(|d| d.kind == dialog).map(options);
            assert_eq!(back, Some(before), "{dialog}, Escape {escape}: the dialog again, its options as they were");
            assert_eq!(read(&path), AS_OPENED, "{dialog}: nothing written");
            let said = crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", name)]);
            assert_eq!(app.ui.status, said, "{dialog}: the status bar says so");
        }
    }
    std::fs::remove_dir_all(d).ok();
}

/// On a Mac, Command-Period cancels the question as Escape does (the project owner's choice, after
/// Apple's alerts guidance): the file stays as it was, the Save PDF dialog whose OK asked is back
/// with its options, and the status bar says nothing was written. Elsewhere, Ctrl+Period is no
/// answer.
#[test]
fn command_period_cancels_the_question_on_a_mac() {
    let d = dir("command-period");
    // As the hosts send Command on a Mac: both of egui's flags for it.
    let command = egui::Modifiers { mac_cmd: true, command: true, ..Default::default() };
    let elsewhere = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    for (os, modifiers, cancels) in [(egui::os::OperatingSystem::Mac, command, true), (egui::os::OperatingSystem::Nix, elsewhere, false)] {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let mut f = Frames::new(&mut app);
        f.ctx.set_os(os);
        open_writing_over(&mut app, SAVE_PDF_DIALOG, &path);
        let before = options(app.ui.dialog.as_ref().unwrap());
        assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
        f.next(&mut app, vec![]);
        let period = egui::Event::Key { key: egui::Key::Period, physical_key: None, pressed: true, repeat: false, modifiers };
        f.next(&mut app, vec![period]);
        if cancels {
            let back = app.ui.dialog.as_ref().filter(|d| d.kind == SAVE_PDF_DIALOG).map(options);
            assert_eq!(back, Some(before), "the Save PDF dialog again, its options as they were");
            let said = crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", "opened.pdf")]);
            assert_eq!(app.ui.status, said, "the status bar says so");
        } else {
            assert_eq!(kind(&app), Some(LOSS_QUESTION), "{os:?}: the question stays");
        }
        assert_eq!(read(&path), AS_OPENED, "{os:?}: nothing written");
    }
    std::fs::remove_dir_all(d).ok();
}

/// Cancel on the question brings back the options dialog whose OK asked it, with the fields it had,
/// and writes nothing: EPS, DXF, SVG and PNG Options after Export As's save panel picked the opened
/// file, and the save options of a `.ai` that name the opened one, as the web's Save As has them
/// (the project owner's choice: they write while still open, as Save PDF does). Export As's own
/// dialog, which closes before its panel, isn't brought back, nor Save As's panel, which asks as it
/// picks.
#[test]
fn cancel_on_the_question_brings_back_the_options_dialog() {
    let d = dir("options-back");
    for (format, name) in [("eps", "opened.eps"), ("dxf", "opened.dxf"), ("svg", "opened.svg"), ("png", "opened.png"), ("ai", "opened.ai")] {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, name);
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        if format == "ai" {
            // Save As's panel asks as it picks the file; the save options ask at their OK where they
            // name the file themselves, as on the web.
            let f = vectorcraft_engine::cmd::fileio::format("ai").unwrap();
            let mut fields = dialogs::save_options::option_values(&mut app, f);
            fields.extend([
                ("__action".into(), json!("file.saveAs")),
                ("__pick".into(), json!(true)),
                ("path".into(), json!(path)),
                ("format".into(), json!("ai")),
            ]);
            app.ui.dialog = Some(Dialog::new(dialogs::save_options::KIND, Value::Object(fields)));
        } else {
            app.run("file.exportAs", json!({"format": format})).unwrap();
            // Export As's own dialog, then its save panel (answering the opened file).
            dialogs::confirm(&mut app).unwrap();
        }
        let options = app.ui.dialog.clone().unwrap_or_else(|| panic!("{format}: an options dialog"));
        assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "{format}: {}", options.kind);
        dialogs::cancel(&mut app);
        let back = app.ui.dialog.as_ref().filter(|o| o.kind == options.kind).map(|o| o.fields.clone());
        assert_eq!(back, Some(options.fields.clone()), "{format}: {} again, its fields as they were", options.kind);
        assert_eq!(read(&path), AS_OPENED, "{format}: nothing written");
    }
    std::fs::remove_dir_all(d).ok();
}

/// Replace Anyway's white words reach WCAG 2.2's 4.5:1 against its fill, hovered or not, in every
/// theme (success criterion 1.4.3, https://www.w3.org/TR/WCAG22/#contrast-minimum).
#[test]
fn replace_anyways_words_are_readable_on_its_fill() {
    for b in crate::theme::Brightness::ALL {
        let t = crate::theme::Tokens::for_brightness(b);
        for hovered in [false, true] {
            let ratio = contrast(egui::Color32::WHITE, super::replace_opened::destructive_fill(&t, hovered));
            assert!(ratio >= WCAG_TEXT_CONTRAST, "{}, hovered {hovered}: {ratio:.2}:1", b.label());
        }
    }
}

/// WCAG 2.2's least contrast for text under 18 points, or 14 points bold: 4.5:1.
const WCAG_TEXT_CONTRAST: f64 = 4.5;

/// The contrast of `a` against `b`, as WCAG 2.2 measures it: their relative luminances, each plus
/// 0.05, the lighter over the darker (https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio and
/// https://www.w3.org/TR/WCAG22/#dfn-relative-luminance, whose sRGB coefficients these are).
fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
    let linear = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    let luminance = |c: egui::Color32| 0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b());
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The heading of the question before writing over the file named `name`.
fn heading(name: &str) -> String {
    crate::i18n::fmt(crate::et!("Replacing “{name}” loses this for good"), &[("name", name)])
}

/// Save as PDF's save panel answering the opened file's name without its extension: the extension
/// the app adds names the file the document was opened from, which the panel didn't ask about, and
/// the one question then is the question before writing over it, whose heading leads with the loss,
/// not the question whether to replace the file followed by it. The file is untouched until Replace Anyway.
#[test]
fn a_name_completed_to_the_opened_file_asks_one_question() {
    let d = dir("one-question");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "design.pdf");
    let typed = path_in(&d, "design");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    crate::dialogs::open_save_pdf(&mut app, &json!({})).unwrap();
    let _ = dialogs::confirm(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "one question, the loss's");
    assert_eq!(app.ui.dialog.as_ref().unwrap().str("message"), heading("design.pdf"));
    assert_eq!(read(&path), AS_OPENED, "nothing written before OK");
    ok(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC));
    std::fs::remove_dir_all(d).ok();
}

/// An action recorded while the person pressed Replace Anyway on the question keeps no yes: Text Export over
/// the opened file runs `document.export` again with the path and `acknowledgeLoss`, which the
/// journal keeps and an action leaves out, so that the step played again over that file is refused.
#[test]
fn an_action_recorded_through_the_question_keeps_no_yes() {
    let d = dir("action");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.txt");
    app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
    let start = app.session.journal.len();
    let fields = json!({"format": "txt", "path": path, "encoding": "utf8", "lineEndings": "lf", "selectionOnly": false});
    app.ui.dialog = Some(Dialog::new(TEXT_EXPORT, fields));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    ok(&mut app);
    assert_ne!(read(&path), AS_OPENED, "OK wrote");
    let journal = app.session.journal.since(start).to_vec();
    assert!(journal.iter().any(|(id, p)| id == "document.export" && p["acknowledgeLoss"] == true), "the journal keeps the yes: {journal:?}");
    // Text Export runs it first without the path (it writes the bytes itself), then OK with it.
    let steps = app.session.journal_for_action(start);
    let found = steps.iter().find(|(id, p)| id == "document.export" && p["path"] == json!(path));
    let (_, export) = found.unwrap_or_else(|| panic!("the export over the file recorded: {steps:?}"));
    assert!(export.get("acknowledgeLoss").is_none(), "an action doesn't: {export}");
    // The step played again over the file as it was opened: refused, the file untouched.
    std::fs::write(&path, AS_OPENED).unwrap();
    let e = app.session.execute("document.export", export).unwrap_err().to_string();
    assert!(e.contains("acknowledgeLoss: true"), "{e}");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A step saved with the yes to writing over the opened file (`acknowledgeLoss`) never plays it: in
/// a set file loaded with `ui.actionSet.load`, or in a set kept with the preferences, played with
/// `ui.action.play` over the opened file, it is refused in the engine's words and the file stays as
/// it was. Batch… plays the same steps (`included_commands`), without the yes too.
#[test]
fn a_saved_steps_yes_is_never_played() {
    let d = dir("saved-yes");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.txt");
    app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
    let params = json!({"path": path, "format": "txt", "acknowledgeLoss": true});
    let step = json!({"command": "document.export", "params": params});
    let file =
        json!({"format": crate::panels::actions::ACTIONS_EXT, "version": 1, "name": "Shared", "actions": [{"name": "Export", "steps": [step]}]});
    app.run(crate::panels::actions::LOAD_SET, json!({"data": file.to_string()})).unwrap();
    let kept = crate::panels::actions::Action::new("Kept export", vec![("document.export".into(), params)]);
    app.ui.action_sets.push(crate::panels::actions::ActionSet::new("Kept", vec![kept]));
    for name in ["Export", "Kept export"] {
        let e = app.run(crate::panels::actions::PLAY_ACTION, json!({"action": name})).unwrap_err();
        assert!(e.contains("acknowledgeLoss: true"), "{name}: refused in the engine's words: {e}");
        assert_eq!(read(&path), AS_OPENED, "{name}: nothing written");
    }
    let batch = app.ui.action_sets.iter().flat_map(|s| &s.actions).flat_map(|a| a.included_commands()).collect::<Vec<_>>();
    assert!(batch.iter().all(|step| step["params"].get("acknowledgeLoss").is_none()), "what Batch… plays: {batch:?}");
    std::fs::remove_dir_all(d).ok();
}

/// An action recorded with the Actions panel while the person answered Replace Anyway (Text Export
/// over the opened file), and played with `ui.action.play`, is refused: the recording keeps no yes.
#[test]
fn an_action_recorded_in_the_panel_through_the_question_is_refused() {
    let d = dir("recorded-panel");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.txt");
    app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
    let name = app.run(crate::panels::actions::START_RECORDING, json!({})).unwrap()["name"].as_str().unwrap().to_string();
    let fields = json!({"format": "txt", "path": path, "encoding": "utf8", "lineEndings": "lf", "selectionOnly": false});
    app.ui.dialog = Some(Dialog::new(TEXT_EXPORT, fields));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    ok(&mut app);
    assert_ne!(read(&path), AS_OPENED, "Replace Anyway wrote");
    app.run(crate::panels::actions::STOP_RECORDING, json!({})).unwrap();
    std::fs::write(&path, AS_OPENED).unwrap();
    let e = app.run(crate::panels::actions::PLAY_ACTION, json!({"action": name})).unwrap_err();
    assert!(e.contains("acknowledgeLoss: true"), "refused in the engine's words: {e}");
    assert_eq!(read(&path), AS_OPENED, "nothing written");
    std::fs::remove_dir_all(d).ok();
}

/// The question's buttons say what they do: Replace Anyway (no OK), Save As… and Cancel, in the
/// platform's order: on Windows the action first and Cancel last, on macOS and Linux Cancel just
/// before the action. Save As… writes the route's output with the options its dialog had (a PDF 1.4)
/// to the name a save panel picks, and the opened file stays as it was.
#[test]
fn the_question_s_buttons_say_what_they_do() {
    let d = dir("buttons");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("compatibility".into(), json!(OLDER_PDF));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    assert!(nodes.iter().all(|(_, n)| n.label() != Some("OK")), "no OK");
    let x = |label: &str| middle(button(&nodes, label).1).x;
    let (replace, save_as, cancel) = (x(REPLACE_ANYWAY), x(SAVE_AS), x("Cancel"));
    if cfg!(windows) {
        assert!(replace < save_as && save_as < cancel, "the action first, Cancel last: {replace} {save_as} {cancel}");
    } else {
        assert!(save_as < cancel && cancel < replace, "Cancel just before the action: {save_as} {cancel} {replace}");
    }
    let other = path_in(&d, "other.pdf");
    let picked = other.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    let wait = f.wait();
    f.after(&mut app, wait);
    click(&mut f, &mut app, middle(button(&nodes, SAVE_AS).1));
    assert_ne!(kind(&app), Some(LOSS_QUESTION), "Save As… answers");
    assert!(read(&other).starts_with(format!("%PDF-{OLDER_PDF}").as_bytes()), "the PDF, with the dialog's options");
    assert_eq!(read(&path), AS_OPENED, "the opened file as it was");
    std::fs::remove_dir_all(d).ok();
}

/// The buttons' order on each platform, left to right, whichever this one is.
#[test]
fn the_question_s_buttons_follow_the_platform_s_order() {
    use super::replace_opened::{Answer, order};
    assert_eq!(order(true), [Answer::Replace, Answer::SaveAs, Answer::Cancel], "Windows");
    assert_eq!(order(false), [Answer::SaveAs, Answer::Cancel, Answer::Replace], "macOS and Linux");
}

/// Tab, or Shift+Tab (`back`).
fn tab(back: bool) -> egui::Event {
    let modifiers = if back { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
    egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// The node of the widget that has the keyboard.
fn focused(f: &Frames) -> Option<NodeId> {
    f.ctx.memory(|m| m.focused()).map(|id| id.accesskit_id())
}

/// The keyboard stays in the question: Cancel has it when the question shows, Tab and Shift+Tab go
/// round its three buttons only, never to the app's controls behind it, Space on Cancel closes it
/// once armed, writing nothing, and the keyboard goes back to the control that had it before.
#[test]
fn the_keyboard_stays_in_the_question() {
    let d = dir("focus");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    // A control of the app has the keyboard: the first button in its accessibility tree.
    let nodes = f.next(&mut app, vec![]);
    let (control, _) = nodes.iter().find(|(_, n)| n.role() == Role::Button).expect("a button in the app");
    let control = *control;
    f.next(&mut app, vec![focus(control)]);
    f.next(&mut app, vec![]);
    assert_eq!(focused(&f), Some(control));
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let buttons = [REPLACE_ANYWAY, SAVE_AS, "Cancel"].map(|label| button(&nodes, label).0);
    assert_eq!(focused(&f), Some(buttons[2]), "Cancel has the keyboard");
    let mut stops = vec![];
    for back in [false, false, false, true, true, true] {
        f.next(&mut app, vec![tab(back)]);
        f.next(&mut app, vec![]);
        stops.push(focused(&f));
    }
    assert!(stops.iter().all(|s| s.is_some_and(|s| buttons.contains(&s))), "only the question's buttons: {stops:?}");
    assert!(buttons.iter().all(|b| stops.contains(&Some(*b))), "each of them: {stops:?}");
    f.next(&mut app, vec![focus(buttons[2])]);
    let wait = f.wait();
    f.after(&mut app, wait);
    f.next(&mut app, vec![key(egui::Key::Space, true)]);
    f.next(&mut app, vec![key(egui::Key::Space, false)]);
    assert_ne!(kind(&app), Some(LOSS_QUESTION), "Space on Cancel closes it");
    assert_eq!(read(&path), AS_OPENED, "writing nothing");
    f.next(&mut app, vec![]);
    assert_eq!(focused(&f), Some(control), "the keyboard back where it was");
    std::fs::remove_dir_all(d).ok();
}

/// The nodes under node `top` in `nodes`, however deep.
fn under(nodes: &[(NodeId, Node)], top: NodeId) -> Vec<NodeId> {
    let node = |id: &NodeId| nodes.iter().find(|(n, _)| n == id).map(|(_, n)| n);
    let (mut found, mut todo) = (vec![], vec![top]);
    while let Some(id) = todo.pop() {
        for child in node(&id).map(|n| n.children()).unwrap_or_default() {
            found.push(*child);
            todo.push(*child);
        }
    }
    found
}

/// A dialog the question brings back gets its first field's keyboard, once the question's modal
/// layer has gone, after Cancel and after Escape; the keyboard isn't given to what had it before the
/// question while that dialog is open.
#[test]
fn the_dialog_brought_back_gets_the_keyboard() {
    let d = dir("focus-back-dialog");
    for escape in [false, true] {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let mut f = Frames::new(&mut app);
        // A form of one text field (the shared frame's fallback), its field not focused, as a mouse
        // OK leaves it.
        app.ui.dialog = Some(Dialog::new("someForm", json!({"name": "x"})));
        f.next(&mut app, vec![]);
        f.next(&mut app, vec![]);
        f.ctx.memory_mut(|m| m.stop_text_input());
        // The route runs as the form's OK runs it, so that the question takes the form under it.
        let asked = super::replace_opened::confirming(&mut app, Some("someForm"), |app| app.run("file.export.pdf", json!({"path": path})));
        assert_eq!(asked.unwrap()["pending"], LOSS_QUESTION);
        f.next(&mut app, vec![]);
        let nodes = f.next(&mut app, vec![]);
        let wait = f.wait();
        f.after(&mut app, wait);
        if escape {
            f.next(&mut app, vec![key(egui::Key::Escape, true)]);
        } else {
            click(&mut f, &mut app, middle(button(&nodes, "Cancel").1));
        }
        let mut nodes = vec![];
        for _ in 0..3 {
            nodes = f.next(&mut app, vec![]);
        }
        assert_eq!(kind(&app), Some("someForm"), "Escape {escape}: the form back");
        // The form's window (the shared frame's fallback heading) and the text field in it.
        let form = nodes.iter().find(|(_, n)| n.role() == Role::Window && n.label() == Some("Dialog")).map(|(id, _)| *id);
        let inside = form.map(|w| under(&nodes, w)).unwrap_or_default();
        let field = nodes.iter().find(|(id, n)| n.role() == Role::TextInput && inside.contains(id)).map(|(id, _)| *id);
        assert!(field.is_some() && focused(&f) == field, "Escape {escape}: its field has the keyboard: {:?} {field:?}", focused(&f));
    }
    std::fs::remove_dir_all(d).ok();
}

/// Shown again after Save As…'s own question whether to replace another file is cancelled, the
/// question waits its arming time again: a click on Replace Anyway at once answers nothing, and one
/// after the half second writes.
#[test]
fn the_question_shown_again_waits_its_arming_time() {
    let d = dir("armed-again");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    std::fs::write(path_in(&d, "other.pdf"), AS_OPENED).unwrap();
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let mut f = Frames::new(&mut app);
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let wait = f.wait();
    f.after(&mut app, wait);
    let nodes = f.next(&mut app, vec![]);
    // Save As…, its panel given a name the app completes to another file, which is there.
    let typed = path_in(&d, "other");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    click(&mut f, &mut app, middle(button(&nodes, SAVE_AS).1));
    assert_eq!(kind(&app), Some(crate::dialogs::confirm::REPLACE), "asked whether to replace other.pdf");
    dialogs::cancel(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question again");
    let nodes = f.next(&mut app, vec![]);
    click(&mut f, &mut app, middle(button(&nodes, REPLACE_ANYWAY).1));
    let at_once = (kind(&app) == Some(LOSS_QUESTION), read(&path) == AS_OPENED);
    f.after(&mut app, wait);
    let nodes = f.next(&mut app, vec![]);
    // Clicked again after the half second, while it still shows (a first click that answered has
    // closed it).
    let again = nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some(REPLACE_ANYWAY)).map(|(_, n)| middle(n));
    if let Some(at) = again {
        click(&mut f, &mut app, at);
    }
    crate::background::wait_all(&mut app);
    let written = read(&path).starts_with(PDF_MAGIC);
    assert_eq!((at_once, written), ((true, true), true), "nothing at once, written after the wait");
    std::fs::remove_dir_all(d).ok();
}

/// The question whether to replace another file, which Save As…'s panel raised over the question,
/// cancelled: the question shows again with Cancel given the keyboard, and what had the keyboard
/// before the question is remembered meanwhile, so that after Escape the app's control has it back.
#[test]
fn the_keyboard_comes_back_after_a_question_over_the_question() {
    let d = dir("focus-over");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    std::fs::write(path_in(&d, "other.pdf"), AS_OPENED).unwrap();
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let mut f = Frames::new(&mut app);
    let nodes = f.next(&mut app, vec![]);
    let control = nodes.iter().find(|(_, n)| n.role() == Role::Button).map(|(id, _)| *id).expect("a button in the app");
    f.next(&mut app, vec![focus(control)]);
    f.next(&mut app, vec![]);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let wait = f.wait();
    f.after(&mut app, wait);
    let nodes = f.next(&mut app, vec![]);
    let typed = path_in(&d, "other");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    click(&mut f, &mut app, middle(button(&nodes, SAVE_AS).1));
    assert_eq!(kind(&app), Some(crate::dialogs::confirm::REPLACE), "asked whether to replace other.pdf");
    f.next(&mut app, vec![]);
    f.next(&mut app, vec![]);
    dialogs::cancel(&mut app);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let cancel_has_it = focused(&f) == Some(button(&nodes, "Cancel").0);
    f.next(&mut app, vec![key(egui::Key::Escape, true)]);
    f.next(&mut app, vec![]);
    f.next(&mut app, vec![]);
    assert_eq!((cancel_has_it, focused(&f)), (true, Some(control)), "Cancel has the keyboard, then the app's control again");
    std::fs::remove_dir_all(d).ok();
}

/// A failed write after Replace Anyway on the question asked over an options dialog that writes while
/// open (EPS Options) ends as that dialog's own failed OK does: the dialog closes and its alert shows
/// at once, not behind it.
#[test]
fn a_failed_replace_anyway_over_an_options_dialog_shows_its_alert() {
    let d = dir("failed-rerun");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.eps");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("ui.epsOptionsDialog", json!({})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "asked over EPS Options");
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Err("the disk is full".to_string())));
    let _ = dialogs::confirm(&mut app);
    let alert = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::confirm::MESSAGE).map(|d| d.str("message"));
    assert_eq!(alert.as_deref(), Some("Can't export “opened.eps”."), "the alert at once: {:?}", kind(&app));
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A bug that panics while a save panel picks for a route that asks next, or while a route runs with
/// the person's pick, is caught (here by the control channel's guard), and the app's recovery lets
/// go of what the question's routes set meanwhile: a name completed to the opened file gets the
/// question whether to replace it again, and a later agent's path is its own.
#[test]
fn a_caught_panic_leaves_no_pick_behind() {
    let d = dir("panic-picks");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let other = path_in(&d, "other.pdf");
    app.services.pick_save = Some(Box::new(|_| panic!("a bug in the save panel")));
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveAs", "params": {}}));
    let picking = super::replace_opened::asks_next(&app);
    // Save PDF, marked with the person's pick in Export As's own panel; its write panics.
    let answer = other.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(answer.clone())));
    request(&mut app, &tx, "engine.execute", json!({"command": "file.exportAs", "params": {"format": "pdf", "useArtboards": true}}));
    request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| panic!("a bug in the writer")));
    let r2 = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    let picked = super::replace_opened::was_picked(&app, &other);
    let caught = |r: &Value| r["error"].as_str().is_some_and(|e| e.contains("internal error"));
    assert_eq!((caught(&r), caught(&r2), picking, picked), (true, true, false, false), "caught, nothing left set: {r} {r2}");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Save As… on the question about an opened `.svgz`, which an SVG export to that name writes
/// compressed, offers a `.svgz`: its panel suggests "… copy.svgz".
#[test]
fn save_as_on_an_svgz_question_offers_an_svgz() {
    let d = dir("svgz");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.svgz");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    assert_eq!(crate::io::export(&mut app, Some("svg"), Some(path.clone()), &json!({})).unwrap()["pending"], LOSS_QUESTION);
    let suggested = panel_answering(&mut app, None);
    let _ = super::replace_opened::choose_save_as(&mut app);
    assert!(suggested.borrow().first().is_some_and(|n| n.ends_with(" copy.svgz")), "{:?}", suggested.borrow());
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Save As…'s suggestion is never the file asked about: a document opened from `design copy.pdf`
/// and saved as `design.vectorcraft` since, asked about writing over `design copy.pdf`, is offered
/// `design copy 2.pdf`.
#[test]
fn save_as_never_suggests_the_file_asked_about() {
    let d = dir("copy-name");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "design copy.pdf");
    app.session.doc_mut().unwrap().path = Some(path_in(&d, "design.vectorcraft"));
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    let suggested = panel_answering(&mut app, None);
    let _ = super::replace_opened::choose_save_as(&mut app);
    assert_eq!(suggested.borrow().first().map(String::as_str), Some("design copy 2.pdf"));
    std::fs::remove_dir_all(d).ok();
}

/// `ui.dialog.set` on the question is refused in its own words: only the person answers it, and an
/// agent can only cancel it; the refusal lists no fields to set.
#[test]
fn setting_the_questions_fields_is_refused_in_its_own_words() {
    let d = dir("set-refused");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    let r = request(&mut app, &tx, "ui.dialog.set", json!({"field": "message", "value": "yes"}));
    let e = r["error"].as_str().unwrap_or_default().to_string();
    assert_eq!((e.contains(ONLY_THE_PERSON), e.contains("its fields")), (true, false), "{r}");
    std::fs::remove_dir_all(d).ok();
}

/// The reply of a request whose question waits behind an open dialog says so (`waiting: true`): an
/// agent then knows that the open dialog isn't the question.
#[test]
fn a_waiting_questions_reply_says_it_waits() {
    let d = dir("reply-waits");
    let (mut app, tx) = controlled();
    let front = exporting_in_the_background(&mut app, &d);
    let fields = json!({"ppi": OFFICE_PPI_CHANGED, "transparent": true, "artboard": 0});
    app.ui.dialog = Some(Dialog::new(dialogs::office_export::KIND, fields));
    let params = json!({"path": path_in(&d, "poster.png"), "format": "png", "useArtboards": true, "wait": true});
    let r = request(&mut app, &tx, "app.export", params);
    let reply = (r["result"]["pending"].as_str(), r["result"]["waiting"].as_bool());
    assert_eq!(reply, (Some(LOSS_QUESTION), Some(true)), "{r}");
    assert_eq!(kind(&app), Some(dialogs::office_export::KIND), "the open dialog stays");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// The question whether to replace another file that the name Save As… picked became, over the
/// question: an agent's OK of it is refused in the question's own words and writes nothing, the
/// question whether to replace staying open over the question, which stays. Save As…'s panel
/// answers in line, then later, off the window's thread.
#[test]
fn an_agents_ok_of_the_replace_question_over_the_question_is_refused() {
    let mut got = vec![];
    for late in [false, true] {
        let d = dir(if late { "replace-agent-late" } else { "replace-agent" });
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let other = path_in(&d, "other.pdf");
        std::fs::write(&other, AS_OPENED).unwrap();
        app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
        let typed = path_in(&d, "other");
        if late {
            let answer = save_as_panel_waiting(&mut app, &path);
            answer.send(vec![typed]).unwrap();
            crate::picks::poll(&mut app, &egui::Context::default());
        } else {
            crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
            assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
            app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
            let _ = super::replace_opened::choose_save_as(&mut app);
        }
        assert_eq!(kind(&app), Some(crate::dialogs::confirm::REPLACE), "late {late}: asked whether to replace other.pdf");
        let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
        crate::background::wait_all(&mut app);
        let refused = r["error"].as_str().is_some_and(|e| e.contains(ONLY_THE_PERSON));
        let still_asked = kind(&app) == Some(crate::dialogs::confirm::REPLACE);
        let kept = super::replace_opened::pending(&app).is_some();
        got.push((late, refused, still_asked, read(&other) == AS_OPENED, read(&path) == AS_OPENED, kept));
        std::fs::remove_dir_all(d).ok();
    }
    assert_eq!(
        got,
        [(false, true, true, true, true, true), (true, true, true, true, true, true)],
        "refused, still asked, nothing written, the question kept"
    );
}

/// A confined agent's OK of the question whether to replace a file outside its folders, which the
/// person's Save As… pick raised over the person's question, writes nothing there.
#[test]
fn a_confined_agents_ok_of_the_replace_question_writes_nothing_outside() {
    let d = dir("replace-confined");
    let (mut app, tx) = confined_app(&d);
    let path = marked_as_opened(&mut app, &d.join("out"), "opened.pdf");
    let other = path_in(&d.join("outside"), "other.pdf");
    std::fs::write(&other, AS_OPENED).unwrap();
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let typed = path_in(&d.join("outside"), "other");
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    let _ = super::replace_opened::choose_save_as(&mut app);
    assert_eq!(kind(&app), Some(crate::dialogs::confirm::REPLACE), "asked whether to replace other.pdf");
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    crate::background::wait_all(&mut app);
    assert_eq!((read(&other) == AS_OPENED, read(&path) == AS_OPENED), (true, true), "nothing written: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// The question isn't armed while a file dialog covers it (Save As…'s panel shown off the window's
/// thread, as on macOS and Linux): once that panel closes, cancelled, Cancel has the keyboard and a
/// click on Replace Anyway at once answers nothing, and after the half second a click writes. So too
/// after the question whether to replace another file, which the panel's late answer raised, is
/// cancelled.
#[test]
fn the_question_waits_its_half_second_after_a_file_dialog_closes() {
    let mut got = vec![];
    for replace_asked in [false, true] {
        let d = dir(if replace_asked { "armed-after-replace" } else { "armed-after-panel" });
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let mut f = Frames::new(&mut app);
        let answer = save_as_panel_waiting(&mut app, &path);
        // Drawn past its half second while the panel shows.
        f.next(&mut app, vec![]);
        let wait = f.wait();
        f.after(&mut app, wait);
        f.next(&mut app, vec![]);
        if replace_asked {
            std::fs::write(path_in(&d, "other.pdf"), AS_OPENED).unwrap();
            app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
            answer.send(vec![path_in(&d, "other")]).unwrap();
            f.next(&mut app, vec![]);
            assert_eq!(kind(&app), Some(crate::dialogs::confirm::REPLACE), "asked whether to replace other.pdf");
            dialogs::cancel(&mut app);
        } else {
            answer.send(vec![]).unwrap();
        }
        f.next(&mut app, vec![]);
        let nodes = f.next(&mut app, vec![]);
        let cancel_has_it = focused(&f) == Some(button(&nodes, "Cancel").0);
        click(&mut f, &mut app, middle(button(&nodes, REPLACE_ANYWAY).1));
        let at_once = (kind(&app) == Some(LOSS_QUESTION), read(&path) == AS_OPENED);
        f.after(&mut app, wait);
        let nodes = f.next(&mut app, vec![]);
        // Clicked again after the half second, while it still shows.
        let again = nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some(REPLACE_ANYWAY)).map(|(_, n)| middle(n));
        if let Some(at) = again {
            click(&mut f, &mut app, at);
        }
        crate::background::wait_all(&mut app);
        got.push((replace_asked, cancel_has_it, at_once, read(&path).starts_with(PDF_MAGIC)));
        std::fs::remove_dir_all(d).ok();
    }
    assert_eq!(
        got,
        [(false, true, (true, true), true), (true, true, (true, true), true)],
        "Cancel has the keyboard, nothing at once, written after the wait"
    );
}

/// The yes that Replace Anyway carries into the format's options belongs to the question's
/// document: another document made active under the Save PDF that Replace Anyway opened (as the menu
/// bar can), or the question's document closed, closes Save PDF without writing, which the status
/// bar says, and the file stays as it was.
#[test]
fn the_carried_yes_stays_with_its_document() {
    let mut got = vec![];
    for close in [false, true] {
        let d = dir(if close { "carried-closed" } else { "carried-switched" });
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "design.pdf");
        app.session.doc_mut().unwrap().mark_saved();
        let a = app.session.active_index().unwrap();
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        let b = app.session.active_index().unwrap();
        app.run("document.activate", json!({"index": a})).unwrap();
        assert_eq!(app.run("file.saveAs", json!({})).unwrap()["pending"], LOSS_QUESTION);
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "Save PDF after Replace Anyway");
        if close {
            crate::unsaved::close(&mut app, a).unwrap();
        } else {
            app.run("document.activate", json!({"index": b})).unwrap();
        }
        frame_end(&mut app);
        let _ = dialogs::confirm(&mut app);
        crate::background::wait_all(&mut app);
        got.push((close, read(&path) == AS_OPENED, kind(&app) == Some(SAVE_PDF_DIALOG), app.ui.status == nothing_written("design.pdf")));
        std::fs::remove_dir_all(d).ok();
    }
    assert_eq!(got, [(false, true, false, true), (true, true, false, true)], "nothing written, Save PDF closed, said so");
}

/// The carried yes goes with its dialog: the Save PDF that Replace Anyway opened cancelled, or
/// another dialog in its place, a Save PDF opened later for that file asks again, writing nothing.
#[test]
fn the_carried_yes_goes_with_its_dialog() {
    let mut got = vec![];
    for replaced in [false, true] {
        let d = dir(if replaced { "carried-replaced" } else { "carried-cancelled" });
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "design.pdf");
        assert_eq!(app.run("file.saveAs", json!({})).unwrap()["pending"], LOSS_QUESTION);
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "Save PDF after Replace Anyway");
        if replaced {
            app.ui.dialog = Some(Dialog::new("someForm", json!({})));
        } else {
            dialogs::cancel(&mut app);
        }
        frame_end(&mut app);
        let gone = app.embroidery.carried_yes.is_none();
        app.ui.dialog = None;
        crate::io::ask_pdf_options(&mut app, vectorcraft_engine::cmd::fileio::SaveMode::SaveAs, &path).unwrap();
        let asked = dialogs::confirm(&mut app).ok().map(|r| r["pending"].clone());
        got.push((replaced, gone, asked, read(&path) == AS_OPENED));
        std::fs::remove_dir_all(d).ok();
    }
    let asked = Some(json!(LOSS_QUESTION));
    assert_eq!(got, [(false, true, asked.clone(), true), (true, true, asked, true)], "the yes gone, asked again, nothing written");
}

/// An agent can't nest a dialog: `ui.dialog.set` of `__parent` is refused, on any dialog, as the
/// pick's mark is, so that no agent puts a dialog of its own words under another.
#[test]
fn an_agent_cant_set_a_dialogs_parent() {
    let (mut app, tx) = controlled();
    app.ui.dialog = Some(Dialog::new("someForm", json!({"name": "x"})));
    let forged = json!({"kind": LOSS_QUESTION, "fields": {"message": "x"}});
    let r = request(&mut app, &tx, "ui.dialog.set", json!({"field": "__parent", "value": forged}));
    let nested = app.ui.dialog.as_ref().is_some_and(|d| d.fields.contains_key("__parent"));
    assert_eq!((r["ok"].as_bool(), nested), (Some(false), false), "{r}");
}

/// The question shown again from another dialog's parent is drawn in the words the app keeps for it:
/// a dialog holding a question dialog whose heading isn't the question's (as an agent's command could
/// make one) cancelled, the question shows the app's heading.
#[test]
fn the_question_shown_again_has_the_apps_heading() {
    let d = dir("forged-heading");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let mut forged = app.ui.dialog.clone().unwrap();
    forged.fields.insert("message".into(), json!("Nothing is lost"));
    let over = json!({"name": "x", "__parent": serde_json::to_value(&forged).unwrap()});
    app.ui.dialog = Some(Dialog::new("someForm", over));
    f.next(&mut app, vec![]);
    dialogs::cancel(&mut app);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let label = nodes.iter().find(|(_, n)| n.role() == Role::AlertDialog).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(label, Some(heading("opened.pdf")), "the app's heading");
    std::fs::remove_dir_all(d).ok();
}

/// The question waits half a second before its buttons answer (the project owner's choice): a
/// click on Replace Anyway 0.4 s after it shows answers nothing; one after the half second writes.
#[test]
fn the_question_waits_half_a_second() {
    let d = dir("half-second");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let shown = f.time;
    let at = middle(button(&f.next(&mut app, vec![]), REPLACE_ANYWAY).1);
    f.after(&mut app, BEFORE_HALF_SECOND - (f.time - shown));
    click(&mut f, &mut app, at);
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "0.4 s: nothing");
    f.after(&mut app, f.wait());
    click(&mut f, &mut app, at);
    crate::background::wait_all(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC), "after the half second, a click writes");
    std::fs::remove_dir_all(d).ok();
}

/// Screen readers hear the question as an alert dialog: its window's node has that role, is modal,
/// is labelled by its heading and described by what writing over the file loses; the button that
/// has the keyboard is inside it, and its buttons are named by what they do.
#[test]
fn screen_readers_hear_the_loss() {
    let d = dir("alert");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let found = nodes.iter().find(|(_, n)| n.role() == Role::AlertDialog);
    let (dialog, node) = found.unwrap_or_else(|| panic!("an alert dialog"));
    assert!(node.is_modal(), "modal");
    assert_eq!(node.label(), Some(heading("opened.pdf").as_str()), "labelled by its heading");
    assert!(node.description().is_some_and(|t| t.contains(HIDDEN_TYPE)), "described by the loss: {:?}", node.description());
    let inside = under(&nodes, *dialog);
    for label in [REPLACE_ANYWAY, SAVE_AS, "Cancel"] {
        assert!(inside.contains(&button(&nodes, label).0), "{label} inside it");
    }
    assert!(focused(&f).is_some_and(|id| inside.contains(&id)), "the keyboard inside it");
    std::fs::remove_dir_all(d).ok();
}

/// The question shows every loss: five here, where it quoted three and how many more, each a line of
/// a short list that scrolls when long; its fields list them too.
#[test]
fn the_question_shows_every_loss() {
    let d = dir("every-loss");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    app.session.doc_mut().unwrap().import_losses = FIVE_NOTES.iter().map(|n| n.to_string()).collect();
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    // A label's words are its node's value.
    let shown: Vec<&str> = nodes.iter().filter(|(_, n)| n.role() == Role::Label).filter_map(|(_, n)| n.value()).collect();
    for note in FIVE_NOTES {
        assert!(shown.iter().any(|t| t.contains(note)), "{note} shown: {shown:?}");
    }
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields.get("losses"), Some(&json!(FIVE_NOTES)));
    std::fs::remove_dir_all(d).ok();
}

/// Save for Web given the opened file's path asks first, as does its dialog's Save… (which keeps the
/// question open when it closes), and Replace Anyway writes the image; another file is written at once.
#[test]
fn save_for_web_over_the_opened_file_asks_first() {
    let d = dir("web");
    for (name, bytes, note) in cases() {
        let mut app = app();
        let path = opened(&mut app, &d, name, &bytes);
        let other = path_in(&d, "other.png");
        let r = app.run("file.saveForWeb", json!({"path": other, "format": "png24"})).unwrap();
        assert!(r.get("pending").is_none() && read(&other).starts_with(PNG_SIGNATURE), "{name}: another file is written at once: {r}");
        assert_eq!(app.run("file.saveForWeb", json!({"path": path, "format": "png24"})).unwrap()["pending"], LOSS_QUESTION, "{name}");
        assert_eq!(runs_on_ok(&app), "file.saveForWeb", "{name}");
        dialogs::cancel(&mut app);
        crate::dialogs::save_for_web::open(&mut app).unwrap();
        let fields = &mut app.ui.dialog.as_mut().unwrap().fields;
        fields.insert("path".into(), json!(path));
        fields.insert("format".into(), json!("png24"));
        assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "{name}");
        assert!(question(&app).contains(note), "{name}: {}", question(&app));
        assert_eq!(runs_on_ok(&app), "file.saveForWeb", "{name}: the dialog's Save… runs again");
        assert_eq!(read(&path), bytes, "{name}: nothing is written before OK");
        ok(&mut app);
        assert!(read(&path).starts_with(PNG_SIGNATURE), "{name}");
        std::fs::remove_file(&other).unwrap();
    }
    std::fs::remove_dir_all(d).ok();
}

/// Save for Web given the opened HUS's path with HTML output asks nothing and leaves the HUS as it
/// was: the export writes its page and image beside it (`design.html`, `images/design.png`), not
/// the file it was given, and an agent's request is answered the same.
#[test]
fn save_for_web_asks_only_about_the_file_it_writes() {
    let d = dir("web-page");
    let (mut app, tx) = controlled();
    let bytes = hus_file();
    let path = opened(&mut app, &d, "design.hus", &bytes);
    let params = json!({"path": path, "format": "png24", "output": "html"});
    let r = app.run("file.saveForWeb", params.clone()).unwrap();
    assert!(r.get("pending").is_none() && app.ui.dialog.is_none(), "nothing asked: {r}");
    assert_eq!(read(&path), bytes, "the HUS untouched");
    assert!(read(&path_in(&d, "design.html")).starts_with(b"<!DOCTYPE"), "the page beside it");
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveForWeb", "params": params}));
    assert!(r["ok"] == true && read(&path) == bytes, "an agent's too: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// Save as PDF's options with no path: its save panel picks one (with no options at all, the
/// command opens the Save PDF dialog instead).
fn no_path() -> Value {
    json!({"viewAfterSaving": false})
}

/// A PDF of three pages opened at its first: Save as PDF, Print to a PDF file and Export Selection
/// over it ask first, saying what opening it left out under words that don't blame VectorCraft's
/// reading, and write nothing before Replace Anyway, which writes.
#[test]
fn a_pdf_opened_in_part_asks_before_it_is_written_over() {
    let d = dir("in-part");
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 3})).unwrap();
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let pdf = path_in(&d, "three.pdf");
    app.run("document.export", json!({"path": pdf, "format": "pdf"})).unwrap();
    let bytes = read(&pdf);
    app.run("document.open", json!({"path": pdf, "pages": "1"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    let routes = [
        ("file.export.pdf", json!({"path": pdf})),
        ("file.print", json!({"path": pdf})),
        ("document.exportSelection", json!({"path": pdf, "format": "pdf"})),
    ];
    for (route, params) in routes {
        assert_eq!(app.run(route, params).unwrap()["pending"], LOSS_QUESTION, "{route}");
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.str("intro"), crate::et!("Opening it left out:"), "{route}");
        // The pages left out, and the VectorCraft document three.pdf carries, which a range leaves out.
        let notes = [vectorcraft_engine::cmd::fileio::PAGES_NOT_OPENED_NOTE, vectorcraft_engine::cmd::fileio::NATIVE_LEFT_OUT_NOTE];
        assert_eq!(d.fields["losses"], json!(notes), "{route}");
        assert_eq!(read(&pdf), bytes, "{route}: nothing written");
        dialogs::cancel(&mut app);
    }
    app.run("file.export.pdf", json!({"path": pdf})).unwrap();
    ok(&mut app);
    assert_ne!(read(&pdf), bytes, "Replace Anyway writes");
    std::fs::remove_dir_all(d).ok();
}

/// Export As with Use Artboards checks every file it writes, not only the name picked: an EPS of two
/// artboards writes `poster_Front.eps` beside `poster.eps`, and when that is the file the document
/// was opened from (opening it left something out), the question asks about it once the export is
/// encoded, naming it, and nothing is written until Replace Anyway, which writes them all.
#[test]
fn export_as_with_artboards_asks_about_each_file_it_writes() {
    let d = dir("export-artboards");
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 2})).unwrap();
    for (index, name) in [(0, "Front"), (1, "Back")] {
        app.run("artboard.rename", json!({"index": index, "name": name})).unwrap();
    }
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let front = path_in(&d, "poster_Front.eps");
    std::fs::write(&front, AS_OPENED).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(front.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    let main = path_in(&d, "poster.eps");
    crate::io::export(&mut app, Some("eps"), Some(main.clone()), &json!({"useArtboards": true})).unwrap();
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "asked");
    let q = app.ui.dialog.as_ref().unwrap();
    assert_eq!((q.str("path"), q.str("message")), (front.clone(), heading("poster_Front.eps")), "about the artboard's file");
    assert!(std::fs::metadata(&main).is_err() && read(&front) == AS_OPENED, "nothing written");
    ok(&mut app);
    crate::background::wait_all(&mut app);
    assert!(std::fs::metadata(&main).is_ok() && read(&front) != AS_OPENED, "Replace Anyway writes them all");
    // Another document active by the time the export, in the background, is encoded: the question
    // still asks, for the exporting document; that document closed meanwhile, nothing is written.
    std::fs::write(&front, AS_OPENED).unwrap();
    std::fs::remove_file(&main).unwrap();
    app.services.write_shared = Some(std::sync::Arc::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string())));
    let exporting = app.session.active().unwrap().uid;
    crate::io::export(&mut app, Some("eps"), Some(main.clone()), &json!({"useArtboards": true})).unwrap();
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    crate::background::wait_all(&mut app);
    assert_eq!(super::replace_opened::pending(&app).map(|q| q.doc), Some(exporting), "asked for the exporting document");
    // Closed as the app closes it once its own question is answered (Don't Save).
    let index = app.session.documents().iter().position(|d| d.uid == exporting).unwrap();
    app.session.execute("file.close", &json!({"index": index})).unwrap();
    dialogs::confirm(&mut app).unwrap();
    assert!(std::fs::metadata(&main).is_err() && read(&front) == AS_OPENED, "closed: nothing written");
    let said = crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", "poster_Front.eps")]);
    assert_eq!(app.ui.status, said);
    std::fs::remove_dir_all(d).ok();
}

/// The colour of the rectangles the background export tests draw, and its channels.
const MARKED_FILL: &str = "#123456";
const MARKED_RGB: [u8; 3] = [0x12, 0x34, 0x56];
/// Where the rectangle drawn while the export runs lies on the Front artboard, points (pixels at
/// the PNG export's 72 ppi), and a pixel inside it.
const LATE_RECT: (u32, u32, u32) = (60, 60, 20);
const INSIDE_LATE_RECT: (u32, u32) = (70, 70);
/// A pixel inside the rectangle drawn before the export, on the Front artboard.
const INSIDE_FIRST_RECT: (u32, u32) = (20, 20);

/// A document of two artboards, Front and Back, one rectangle of [`MARKED_FILL`], marked as opened
/// from `poster-Front.png` in `d` (opening it left text out), written by the app's shared writer,
/// so that Export As runs in the background → that file's path.
fn exporting_in_the_background(app: &mut VectorcraftApp, d: &Path) -> String {
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 2})).unwrap();
    for (index, name) in [(0, "Front"), (1, "Back")] {
        app.run("artboard.rename", json!({"index": index, "name": name})).unwrap();
    }
    app.run("paint.setStroke", json!({"none": true})).unwrap();
    app.run("paint.setFill", json!({"color": MARKED_FILL})).unwrap();
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let front = path_in(d, "poster-Front.png");
    std::fs::write(&front, AS_OPENED).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(front.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    app.services.write_shared = Some(std::sync::Arc::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string())));
    front
}

/// A background Export As asks with its own document's record, whichever is active when it is
/// done (here a copy made by New Document from State, which carries the same record), and its
/// Replace Anyway writes the files as they were encoded when Export As was clicked: the rectangle
/// drawn while it ran is not in them.
#[test]
fn a_background_export_asks_about_and_writes_what_it_encoded() {
    let d = dir("background-encoded");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    let exporting = app.session.active().unwrap().uid;
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let (x, y, side) = LATE_RECT;
    app.run("shape.rectangle", json!({"x": x, "y": y, "width": side, "height": side})).unwrap();
    app.run("edit.newDocumentFromState", json!({})).unwrap();
    assert_ne!(app.session.active().unwrap().uid, exporting, "another document active");
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "asked");
    assert_eq!(super::replace_opened::pending(&app).map(|q| q.doc), Some(exporting), "for the exporting document");
    assert_eq!(read(&front), AS_OPENED, "nothing written yet");
    ok(&mut app);
    let written = image::load_from_memory(&read(&front)).unwrap().to_rgba8();
    let (px, py) = INSIDE_LATE_RECT;
    let late = written.get_pixel(px, py).0;
    assert_ne!(late[..3], MARKED_RGB, "the rectangle drawn while it ran is not in it");
    let (fx, fy) = INSIDE_FIRST_RECT;
    assert_eq!(written.get_pixel(fx, fy).0[..3], MARKED_RGB, "the rectangle drawn before the click is in it");
    assert!(std::fs::metadata(path_in(&d, "poster-Back.png")).is_ok(), "the Back artboard's file written too");
    std::fs::remove_dir_all(d).ok();
}

/// Save As… on a background export's question writes the files it encoded under the name picked
/// (the project owner's choice), as Replace Anyway writes them under the export's: the rectangle
/// drawn while it ran is not in them, each artboard has its file, and the opened file is as it was.
#[test]
fn a_background_exports_save_as_writes_what_it_encoded() {
    let d = dir("background-save-as");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let (x, y, side) = LATE_RECT;
    app.run("shape.rectangle", json!({"x": x, "y": y, "width": side, "height": side})).unwrap();
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION));
    panel_answering(&mut app, Some(path_in(&d, "copy.png")));
    super::replace_opened::choose_save_as(&mut app).unwrap();
    crate::background::wait_all(&mut app);
    let copy = image::load_from_memory(&std::fs::read(path_in(&d, "copy-Front.png")).unwrap_or_default()).map(|i| i.to_rgba8());
    let copy = copy.expect("the Front artboard's copy written");
    let (px, py) = INSIDE_LATE_RECT;
    assert_ne!(copy.get_pixel(px, py).0[..3], MARKED_RGB, "the rectangle drawn while it ran is not in it");
    assert!(std::fs::metadata(path_in(&d, "copy-Back.png")).is_ok(), "the Back artboard's copy too");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Quit while a background export's question is due, the document saved: the question shows first
/// and nothing quits; once the person answers (`replace`: Replace Anyway, else Cancel), the quit goes
/// on (the project owner's choice), and only Replace Anyway writes the opened file.
fn quit_with_a_question(tag: &str, replace: bool) {
    let d = dir(tag);
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    app.session.doc_mut().unwrap().mark_saved();
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let _ = crate::unsaved::close_all(&mut app, "quit");
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question first");
    assert_ne!(app.ui.status, "quit", "not quitting while it shows");
    if replace {
        ok(&mut app);
    } else {
        dialogs::cancel(&mut app);
    }
    frame_end(&mut app);
    assert_eq!(app.ui.status, "quit", "quitting once it is answered");
    assert_eq!(read(&front) == AS_OPENED, !replace, "written by Replace Anyway only");
    std::fs::remove_dir_all(d).ok();
}

/// Quitting shows the question first, and quits after its Cancel.
#[test]
fn quitting_shows_the_question_first_and_quits_after_its_cancel() {
    quit_with_a_question("quit-cancel", false);
}

/// Quitting shows the question first, and quits after its Replace Anyway, which writes.
#[test]
fn quitting_shows_the_question_first_and_quits_after_replace_anyway() {
    quit_with_a_question("quit-replace", true);
}

/// With no question showing or waiting, Quit quits at once, as before.
#[test]
fn quitting_with_no_question_quits_at_once() {
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.session.doc_mut().unwrap().mark_saved();
    let _ = crate::unsaved::close_all(&mut app, "quit");
    assert_eq!(app.ui.status, "quit");
}

/// A frame of the app with the window's close button pressed → the commands the app sent its window.
fn close_window(f: &mut Frames, app: &mut VectorcraftApp) -> Vec<egui::ViewportCommand> {
    f.time += FRAME;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let mut raw = egui::RawInput { time: Some(f.time), screen_rect: Some(screen), ..Default::default() };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let mut out = f.ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default()
}

/// The window's close button while a background export's question is due: the window stays (its
/// close is cancelled, as for unsaved changes), the question shows, and the quit goes on once it is
/// answered.
#[test]
fn the_window_stays_open_while_a_question_shows() {
    let d = dir("window-stays");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    app.session.doc_mut().unwrap().mark_saved();
    let mut f = Frames::new(&mut app);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let commands = close_window(&mut f, &mut app);
    assert!(commands.contains(&egui::ViewportCommand::CancelClose), "the window stays: {commands:?}");
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question shows");
    dialogs::cancel(&mut app);
    f.next(&mut app, vec![]);
    assert_eq!(app.ui.status, "quit", "quitting once it is answered");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// The app confining agents to reading `in` and writing `out` in `d` (as `tests/automation.rs` builds
/// one), its writers checked against those folders, from the background thread too; `outside` is
/// neither.
fn confined_app(d: &Path) -> (VectorcraftApp, Sender<ControlRequest>) {
    for folder in ["in", "out", "outside"] {
        std::fs::create_dir_all(d.join(folder)).unwrap();
    }
    let write_shared: crate::background::SharedWriteFn = std::sync::Arc::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string()));
    let services = Services { write_shared: Some(write_shared), ..files() };
    let roots = vectorcraft_engine::file_access::AutomationRoots::new(&[&d.join("in")], &[&d.join("out")]).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    (VectorcraftApp::new(Session::new(), services).with_control(rx).with_automation_roots(roots), tx)
}

/// The alert's detail, if an alert is the open dialog.
fn alert_detail(app: &VectorcraftApp) -> Option<String> {
    app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::confirm::MESSAGE).map(|d| d.str("detail"))
}

/// The person's answer to a question an agent's request raised writes only inside that request's
/// folders, as everything an agent starts does (upstream's promise): an agent's Export As with a file
/// per artboard outside them, its Front file the opened one, writes nothing there on the person's
/// Replace Anyway, and the alert says why.
#[test]
fn the_persons_answer_writes_inside_the_agents_folders() {
    let d = dir("answer-confined-export");
    let (mut app, tx) = confined_app(&d);
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 2})).unwrap();
    for (index, name) in [(0, "Front"), (1, "Back")] {
        app.run("artboard.rename", json!({"index": index, "name": name})).unwrap();
    }
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let outside = d.join("outside");
    let front = path_in(&outside, "poster-Front.png");
    std::fs::write(&front, AS_OPENED).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(front.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    let params = json!({"path": path_in(&outside, "poster.png"), "format": "png", "useArtboards": true});
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.exportAs", "params": params}));
    assert_eq!(r["ok"], true, "{r}");
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the person asked");
    let _ = dialogs::confirm(&mut app);
    crate::background::wait_all(&mut app);
    assert_eq!(read(&front), AS_OPENED, "nothing written over the opened file");
    assert!(std::fs::metadata(path_in(&outside, "poster-Back.png")).is_err(), "nor beside it");
    let why = alert_detail(&app);
    assert!(why.as_deref().is_some_and(|w| w.contains("outside the write root")), "the alert says why: {why:?}");
    std::fs::remove_dir_all(d).ok();
}

/// So does the person's Replace Anyway on the question an agent's Save As raised, given a path
/// outside its folders that is the opened file: nothing is written there, and the alert says why.
#[test]
fn the_persons_answer_to_an_agents_save_writes_inside_its_folders() {
    let d = dir("answer-confined-save");
    let (mut app, tx) = confined_app(&d);
    let path = marked_as_opened(&mut app, &d.join("outside"), "opened.vectorcraft");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveAs", "params": {"path": path}}));
    assert_eq!(r["result"]["pending"], LOSS_QUESTION, "the person asked: {r}");
    let _ = dialogs::confirm(&mut app);
    crate::background::wait_all(&mut app);
    assert_eq!(read(&path), AS_OPENED, "nothing written over the opened file");
    let why = alert_detail(&app);
    assert!(why.as_deref().is_some_and(|w| w.contains("outside the write root")), "the alert says why: {why:?}");
    std::fs::remove_dir_all(d).ok();
}

/// What a raster export notes about an image it couldn't decode (`vectorcraft_render`'s words).
const UNDECODED: &str = "an image couldn't be decoded and is missing from the picture";
/// The side of the picture placed in the notes' test, pixels.
const PICTURE_SIDE: u32 = 10;

/// A PNG of `side` × `side` red pixels.
fn red_png(side: u32) -> Vec<u8> {
    let mut out = vec![];
    let picture = image::RgbaImage::from_pixel(side, side, image::Rgba([255, 0, 0, 255]));
    picture.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// Replace Anyway on a background export's question reports the export's notes, as the export's own
/// completion does ("with 1 note: …"), counting the export's own files.
#[test]
fn a_background_exports_replace_anyway_reports_its_notes() {
    let d = dir("background-notes");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    vectorcraft_testkit::fixtures::place_cut_png(&mut app.session, &red_png(PICTURE_SIDE), json!({}));
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION));
    ok(&mut app);
    assert!(read(&front).starts_with(PNG_SIGNATURE), "written");
    assert_eq!(app.ui.status, format!("Exported 2 files with 1 note: {UNDECODED}"));
    std::fs::remove_dir_all(d).ok();
}

/// And a write that fails says so in an alert, as the export's own failure does.
#[test]
fn a_background_exports_failed_replace_anyway_says_so_in_an_alert() {
    let d = dir("background-fails");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION));
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Err("the disk is full".to_string())));
    let _ = dialogs::confirm(&mut app);
    let alert = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::confirm::MESSAGE).map(|d| d.str("message"));
    assert_eq!(alert.as_deref(), Some("Can't export “poster.png”."), "{:?}", app.ui.dialog.as_ref().map(|d| &d.fields));
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A question a background export raises while another dialog is open waits: that dialog stays,
/// with its fields, and the question shows once it has closed.
#[test]
fn a_background_exports_question_waits_for_the_open_dialog() {
    let d = dir("background-waits");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    let mut f = Frames::new(&mut app);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let fields = json!({"ppi": OFFICE_PPI_CHANGED, "transparent": true, "artboard": 0});
    app.ui.dialog = Some(Dialog::new(dialogs::office_export::KIND, fields));
    let before = options(app.ui.dialog.as_ref().unwrap());
    crate::background::wait_all(&mut app);
    f.next(&mut app, vec![]);
    let open = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::office_export::KIND).map(options);
    assert_eq!(open, Some(before), "the open dialog stays, with its fields");
    dialogs::cancel(&mut app);
    f.next(&mut app, vec![]);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question once it has closed");
    assert!(app.ui.dialog.as_ref().is_some_and(|q| q.fields.get(crate::dialogs::PARENT).is_none_or(Value::is_null)), "over no dialog");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A save panel that answers `answer` (none: cancelled) and keeps the name it suggested.
fn panel_answering(app: &mut VectorcraftApp, answer: Option<String>) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    let suggested = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let kept = suggested.clone();
    app.services.pick_save = Some(Box::new(move |pick: &crate::FilePick| {
        kept.borrow_mut().push(pick.name.clone());
        answer.clone()
    }));
    suggested
}

/// Save As… shows the dialog the question was asked over again before it runs the route: picking
/// the opened file asks again, over the Save PDF dialog with its options, which Cancel brings back;
/// a write that fails leaves that dialog open. Its panel suggests `{stem} copy.pdf`, never the file
/// asked about, of the route's type (a PDF over an opened HUS).
#[test]
fn save_as_from_the_question_keeps_its_dialog() {
    let d = dir("save-as-parent");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("compatibility".into(), json!(OLDER_PDF));
    let before = options(app.ui.dialog.as_ref().unwrap());
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    let suggested = panel_answering(&mut app, Some(path.clone()));
    super::replace_opened::choose_save_as(&mut app).unwrap();
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "picking the opened file asks again");
    assert!(suggested.borrow().iter().all(|n| n.ends_with(" copy.pdf") && !path.ends_with(n.as_str())), "{:?}", suggested.borrow());
    dialogs::cancel(&mut app);
    let back = app.ui.dialog.as_ref().filter(|d| d.kind == SAVE_PDF_DIALOG).map(options);
    assert_eq!(back, Some(before.clone()), "Cancel brings back Save PDF with its options");
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    panel_answering(&mut app, Some(path_in(&d, "no-such-folder/other.pdf")));
    assert!(super::replace_opened::choose_save_as(&mut app).is_err(), "the write fails");
    let open = app.ui.dialog.as_ref().filter(|d| d.kind == SAVE_PDF_DIALOG).map(options);
    assert_eq!(open, Some(before), "and leaves Save PDF open");
    assert_eq!(read(&path), AS_OPENED);
    // A PDF over an opened HUS: the panel offers a PDF.
    let mut app = self::app();
    let hus = opened(&mut app, &d, "design.hus", &hus_file());
    assert_eq!(app.run("file.export.pdf", json!({"path": hus})).unwrap()["pending"], LOSS_QUESTION);
    let suggested = panel_answering(&mut app, None);
    let _ = super::replace_opened::choose_save_as(&mut app);
    assert!(suggested.borrow().first().is_some_and(|n| n.ends_with(" copy.pdf")), "{:?}", suggested.borrow());
    std::fs::remove_dir_all(d).ok();
}

/// Save As… cancelled in its panel keeps the question, waiting its arming time again; answered later
/// (a panel shown off the window's thread) it keeps the question until the answer, then writes the
/// route's output, with its options, under the name picked.
#[test]
fn save_as_from_the_question_waits_for_its_panel() {
    let d = dir("save-as-panel");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("compatibility".into(), json!(OLDER_PDF));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    panel_answering(&mut app, None);
    assert!(super::replace_opened::choose_save_as(&mut app).is_err(), "cancelled");
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question stays");
    let (shown, panels) = std::sync::mpsc::channel::<Sender<Vec<String>>>();
    app.services.start_pick = Some(Box::new(move |_| {
        let (answer, picked) = std::sync::mpsc::channel();
        shown.send(answer).ok()?;
        Some(picked)
    }));
    let _ = super::replace_opened::choose_save_as(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question stays while the panel shows");
    let other = path_in(&d, "other.pdf");
    panels.try_recv().expect("the panel shown").send(vec![other.clone()]).unwrap();
    crate::picks::poll(&mut app, &egui::Context::default());
    assert!(read(&other).starts_with(format!("%PDF-{OLDER_PDF}").as_bytes()), "written with the route's options");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Save PDF (PDF 1.4) over the document marked as opened from `path` asks, and its question's
/// Save As… shows its save panel off the window's thread, as on macOS and Linux → where the
/// person's answer to that panel goes.
fn save_as_panel_waiting(app: &mut VectorcraftApp, path: &str) -> Sender<Vec<String>> {
    crate::dialogs::open_save_pdf(app, &json!({"path": path})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("compatibility".into(), json!(OLDER_PDF));
    assert_eq!(dialogs::confirm(app).unwrap()["pending"], LOSS_QUESTION);
    let (shown, panels) = std::sync::mpsc::channel::<Sender<Vec<String>>>();
    app.services.start_pick = Some(Box::new(move |_| {
        let (answer, picked) = std::sync::mpsc::channel();
        shown.send(answer).ok()?;
        Some(picked)
    }));
    let _ = super::replace_opened::choose_save_as(app);
    assert!(app.file_dialog_open(), "the panel shows");
    panels.try_recv().expect("the panel shown")
}

/// The person's answer to Save As…'s panel, coming after an agent cancelled its question and, when
/// `agent_asks`, asked one of its own: nothing is written, over the opened file or as the copy, the
/// dialog open then stays (Save PDF, which the Cancel brought back, or what the agent's question
/// made of it), and the status bar says that the dialog closed before its panel answered.
fn late_answer_after_cancel(tag: &str, agent_asks: bool) {
    let d = dir(tag);
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let answer = save_as_panel_waiting(&mut app, &path);
    assert_eq!(request(&mut app, &tx, "ui.dialog.cancel", json!({}))["ok"], true);
    assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "Cancel brings back Save PDF");
    if agent_asks {
        let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveAs", "params": {"path": path}}));
        assert_eq!(r["result"]["pending"], LOSS_QUESTION, "the agent's route asks: {r}");
    }
    let open = app.ui.dialog.as_ref().map(|d| (d.kind.clone(), options(d)));
    let other = path_in(&d, "other.pdf");
    answer.send(vec![other.clone()]).unwrap();
    crate::picks::poll(&mut app, &egui::Context::default());
    crate::background::wait_all(&mut app);
    assert_eq!(read(&path), AS_OPENED, "nothing written over the opened file");
    assert!(std::fs::metadata(&other).is_err(), "nor the copy");
    assert_eq!(app.ui.dialog.as_ref().map(|d| (d.kind.clone(), options(d))), open, "the dialog open stays");
    assert_eq!(app.ui.status, crate::picks::dialog_gone());
    std::fs::remove_dir_all(d).ok();
}

/// The person's answer to Save As…'s panel goes to its own question only: when an agent has
/// cancelled that question by then, nothing is written and Save PDF stays open.
#[test]
fn a_late_answer_whose_question_was_cancelled_writes_nothing() {
    late_answer_after_cancel("late-cancelled", false);
}

/// Nor does it answer the question an agent asked since: nothing is written.
#[test]
fn a_late_answer_never_answers_a_question_asked_since() {
    late_answer_after_cancel("late-asked-since", true);
}

/// The person's answer to Save As…'s panel is the person's, even when it comes in a frame that
/// carries an agent's input: the copy is written, with the route's options.
#[test]
fn the_persons_late_answer_is_theirs_in_an_agents_frame() {
    let d = dir("late-agents-frame");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let answer = save_as_panel_waiting(&mut app, &path);
    app.synthetic_frame = true;
    let other = path_in(&d, "other.pdf");
    answer.send(vec![other.clone()]).unwrap();
    crate::picks::poll(&mut app, &egui::Context::default());
    app.synthetic_frame = false;
    crate::background::wait_all(&mut app);
    let written = std::fs::read(&other).unwrap_or_default();
    assert!(written.starts_with(format!("%PDF-{OLDER_PDF}").as_bytes()), "the copy written: {}", app.ui.status);
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// The question's dialog answers only the question it was shown for: one shown again from before
/// (as a late answer would bring it back) writes nothing, and the question asked since stays.
#[test]
fn a_question_dialog_from_before_answers_nothing() {
    let d = dir("question-from-before");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    let before = app.ui.dialog.clone();
    dialogs::cancel(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    app.ui.dialog = before;
    let _ = dialogs::confirm(&mut app);
    crate::background::wait_all(&mut app);
    assert_eq!(read(&path), AS_OPENED, "nothing written");
    assert!(super::replace_opened::pending(&app).is_some(), "the question asked since stays");
    assert_eq!(app.ui.status, crate::picks::dialog_gone());
    std::fs::remove_dir_all(d).ok();
}

/// The end of a frame, for the questions: one that waited shows when nothing holds it back.
fn frame_end(app: &mut VectorcraftApp) {
    super::replace_opened::end_frame(app, &egui::Context::default());
}

/// While the person's Save As… panel shows, a question an agent's route asks waits: the person's
/// answer writes the copy for the person's question, never over the opened file, and the agent's
/// question shows after it, for the person to answer.
#[test]
fn an_agents_question_waits_while_the_persons_save_as_panel_shows() {
    let d = dir("waits-for-panel");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let answer = save_as_panel_waiting(&mut app, &path);
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveAs", "params": {"path": path}}));
    assert_eq!(r["result"]["pending"], LOSS_QUESTION, "{r}");
    assert_eq!(runs_on_ok(&app), "file.export.pdf", "the person's question still shows");
    let other = path_in(&d, "other.pdf");
    answer.send(vec![other.clone()]).unwrap();
    crate::picks::poll(&mut app, &egui::Context::default());
    crate::background::wait_all(&mut app);
    let written = std::fs::read(&other).unwrap_or_default();
    assert!(written.starts_with(format!("%PDF-{OLDER_PDF}").as_bytes()), "the copy written: {}", app.ui.status);
    assert_eq!(read(&path), AS_OPENED, "nothing written over the opened file");
    frame_end(&mut app);
    assert_eq!((kind(&app), runs_on_ok(&app).as_str()), (Some(LOSS_QUESTION), "file.saveAs"), "the agent's question shows next");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A question asked while another shows waits behind it: the first stays and can be answered, and
/// the second shows once the first is answered.
#[test]
fn a_second_question_waits_behind_the_first() {
    let d = dir("second-waits");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveAs", "params": {"path": path}}));
    assert_eq!(r["result"]["pending"], LOSS_QUESTION, "{r}");
    assert_eq!(runs_on_ok(&app), "file.export.pdf", "the first question still shows");
    assert_eq!(app.embroidery.replace_waiting.len(), 1, "the second waits");
    ok(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC), "the first's Replace Anyway writes");
    frame_end(&mut app);
    assert_eq!((kind(&app), runs_on_ok(&app).as_str()), (Some(LOSS_QUESTION), "file.saveAs"), "the second shows once it is answered");
    std::fs::remove_dir_all(d).ok();
}

/// A question asked while a dialog other than its route's is open waits for it: that dialog stays,
/// with its fields, and the question shows once it has closed.
#[test]
fn a_question_asked_over_another_dialog_waits_for_it() {
    let d = dir("over-another");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.vectorcraft");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let fields = json!({"ppi": OFFICE_PPI_CHANGED, "transparent": true, "artboard": 0});
    app.ui.dialog = Some(Dialog::new(dialogs::office_export::KIND, fields));
    let before = options(app.ui.dialog.as_ref().unwrap());
    assert_eq!(app.run("file.saveAs", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    let open = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::office_export::KIND).map(options);
    assert_eq!(open, Some(before), "the dialog stays, with its fields");
    dialogs::cancel(&mut app);
    frame_end(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question once it has closed");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// So does one asked while a dialog with a live preview is open: the dialog stays, its preview
/// still applied, and the question shows once the dialog's Cancel has rolled the preview back.
#[test]
fn a_question_asked_over_a_previewing_dialog_keeps_its_preview() {
    let d = dir("over-a-preview");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.vectorcraft");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    app.run("effect.dialog", json!({"effect": "adjust.hueSaturation"})).unwrap();
    // Drawn once: its preview starts.
    crate::tests_labels::painted_text(&mut app, |app, ui| dialogs::show(app, ui.ctx()));
    assert!(app.session.in_interaction(), "the preview runs");
    let previewing = app.ui.dialog.as_ref().map(|d| d.kind.clone());
    assert_eq!(app.run("file.saveAs", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.kind.clone()), previewing, "the dialog stays");
    assert!(app.session.in_interaction(), "with its preview");
    dialogs::cancel(&mut app);
    assert!(!app.session.in_interaction(), "its Cancel rolls the preview back");
    frame_end(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question once it has closed");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A question another dialog took the place of waits its turn again: closing a modified document
/// while its Export As runs in the background asks about the opened file inside the close, and then
/// whether to save the changes; once that is cancelled, the question shows again.
#[test]
fn a_question_another_dialog_replaced_shows_again() {
    let d = dir("replaced-shows-again");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let i = app.session.active_index().unwrap();
    app.run("file.close", json!({"index": i})).unwrap();
    assert_eq!(kind(&app), Some(crate::unsaved::KIND), "asked to save the changes");
    frame_end(&mut app);
    dialogs::cancel(&mut app);
    frame_end(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question shows again");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Save As… on Save's question saves as Save As does: the new file a VectorCraft document, the
/// document's path the new one, the opened file as it was. On Text Export's question it runs Text
/// Export's own route, so that picking the opened file asks again, not refused in agents' words.
#[test]
fn save_as_from_the_question_runs_the_routes_own_save() {
    let d = dir("save-as-routes");
    let mut app = app();
    let opened_file = path_in(&d, "a.vectorcraft");
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("file.saveAs", json!({"path": opened_file})).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(opened_file.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    let saved = read(&opened_file);
    app.run("shape.rectangle", json!({"x": 40, "y": 40, "width": 20, "height": 20})).unwrap();
    assert_eq!(app.run("file.save", json!({})).unwrap()["pending"], LOSS_QUESTION);
    let new = path_in(&d, "b.vectorcraft");
    panel_answering(&mut app, Some(new.clone()));
    super::replace_opened::choose_save_as(&mut app).unwrap();
    crate::background::wait_all(&mut app);
    assert!(vectorcraft_format::load(&read(&new)).is_ok(), "a VectorCraft document");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(new.as_str()));
    assert_eq!(read(&opened_file), saved, "the opened file as it was");
    // Text Export's question: picking the opened file asks again.
    let mut app = self::app();
    let txt = marked_as_opened(&mut app, &d, "opened.txt");
    app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
    let fields = json!({"format": "txt", "path": txt, "encoding": "utf8", "lineEndings": "lf", "selectionOnly": false});
    app.ui.dialog = Some(Dialog::new(TEXT_EXPORT, fields));
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    panel_answering(&mut app, Some(txt.clone()));
    super::replace_opened::choose_save_as(&mut app).unwrap();
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "asked again");
    assert_eq!(read(&txt), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Over the control channel, Export As › PDF with Use Artboards and Export As › Text pick the path
/// in Export As's own save panel, which the person answered, and hand it to Save PDF or Text Export
/// Options: those dialogs' OK, an agent's, then asks the person about the opened file, not refuses.
#[test]
fn a_pick_in_export_ass_own_panel_asks_the_person() {
    let d = dir("export-as-picked");
    for (format, name) in [("pdf", "opened.pdf"), ("txt", "opened.txt")] {
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, name);
        app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
        let params = json!({"format": format, "useArtboards": format == "pdf"});
        request(&mut app, &tx, "engine.execute", json!({"command": "file.exportAs", "params": params}));
        request(&mut app, &tx, "ui.dialog.confirm", json!({}));
        let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
        assert!(r["ok"] == true && r["result"]["pending"] == LOSS_QUESTION, "{format}: the person asked: {r}");
        assert_eq!(read(&path), AS_OPENED, "{format}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// A request's acknowledgeLoss doesn't answer for the person who picks the path: a route without a
/// path whose panel name the app completes to the opened file asks the question, once.
#[test]
fn a_requests_yes_is_dropped_when_the_person_picks() {
    let d = dir("yes-dropped");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "design.pdf");
    let typed = path_in(&d, "design");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let params = json!({"viewAfterSaving": false, "acknowledgeLoss": true});
    request(&mut app, &tx, "engine.execute", json!({"command": "file.export.pdf", "params": params}));
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "asked, nothing written");
    std::fs::remove_dir_all(d).ok();
}

/// A route that doesn't ask about the opened file (Document Info's Save…) keeps the save panel's
/// question whether to replace a file its completed name names, the opened one too.
#[test]
fn routes_that_dont_ask_keep_the_replace_question() {
    let d = dir("keep-replace");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "info.txt");
    let typed = path_in(&d, "info");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let _ = app.run("docInfo.save", json!({}));
    assert_eq!(kind(&app), Some(dialogs::confirm::REPLACE), "the replace question");
    assert_eq!(read(&path), AS_OPENED, "nothing written");
    std::fs::remove_dir_all(d).ok();
}

/// The interface's saves check every file "Save each artboard to a separate file" writes, before
/// the first: a separate artboard's file that is the opened one is asked about, nothing written
/// until Replace Anyway, which writes them all. An agent's same request is answered with the
/// question pending (Save As asks the person, as upstream has it), never written.
#[test]
fn a_save_of_separate_artboards_asks_about_each_file() {
    let d = dir("separate-artboards");
    for agent in [false, true] {
        let (mut app, tx) = controlled();
        app.run("file.new", json!({"width": 100, "height": 100, "artboards": 2})).unwrap();
        for (index, name) in [(0, "Front"), (1, "Back")] {
            app.run("artboard.rename", json!({"index": index, "name": name})).unwrap();
        }
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        let back = path_in(&d, "poster-Back.vectorcraft");
        std::fs::write(&back, AS_OPENED).unwrap();
        let st = app.session.doc_mut().unwrap();
        st.imported_from = Some(back.clone());
        st.import_losses = vec![HIDDEN_TYPE.into()];
        let main = path_in(&d, "poster.vectorcraft");
        let params = json!({"path": main, "separateArtboards": true});
        let r = if agent {
            request(&mut app, &tx, "engine.execute", json!({"command": "file.saveAs", "params": params}))["result"].clone()
        } else {
            app.run("file.saveAs", params).unwrap()
        };
        assert_eq!(r["pending"], LOSS_QUESTION, "agent {agent}: {r}");
        assert_eq!(app.ui.dialog.as_ref().unwrap().str("path"), back, "about the artboard's file");
        assert!(std::fs::metadata(&main).is_err() && read(&back) == AS_OPENED, "agent {agent}: nothing written");
        if !agent {
            ok(&mut app);
            crate::background::wait_all(&mut app);
            assert!(std::fs::metadata(&main).is_ok() && read(&back) != AS_OPENED, "Replace Anyway writes them all");
        }
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
    }
    std::fs::remove_dir_all(d).ok();
}

/// Whoever chose the path decides who is asked. Over the control channel, a route with no path
/// whose save panel the person answered with the opened file asks the person, whether the panel
/// answers at once (as on Windows) or later (macOS and Linux show it off the window's thread and run
/// the route again with the answer), and nothing is written before the person's Replace Anyway; the
/// agent that sent the route can't answer it. (Given the path by the agent, the route is refused:
/// `over_the_control_channel_writing_over_the_opened_file_is_refused`.)
#[test]
fn the_person_who_picked_the_file_is_asked() {
    let d = dir("who-picked");
    // At once.
    {
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.export.pdf", "params": no_path()}));
        assert!(r["ok"] == true && r["result"]["pending"] == LOSS_QUESTION, "the person asked: {r}");
        assert_eq!(read(&path), AS_OPENED, "nothing written yet");
        let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
        assert!(r["ok"] == false && kind(&app) == Some(LOSS_QUESTION), "the agent can't answer: {r}");
        ok(&mut app);
        assert!(read(&path).starts_with(PDF_MAGIC), "the person's answer writes");
    }
    // Later.
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "later.pdf");
    let (shown, panels) = std::sync::mpsc::channel::<Sender<Vec<String>>>();
    app.services.start_pick = Some(Box::new(move |_| {
        let (answer, picked) = std::sync::mpsc::channel();
        shown.send(answer).ok()?;
        Some(picked)
    }));
    // The agent is answered at once, as a panel shown off the window's thread can't answer yet: its
    // request ends as cancelled, and the person's pick is asked about when it comes.
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.export.pdf", "params": no_path()}));
    assert_eq!((r["ok"].clone(), r["error"].clone()), (json!(false), json!("cancelled")), "{r}");
    assert_eq!(read(&path), AS_OPENED, "nothing written while the panel shows");
    panels.try_recv().expect("the save panel shown").send(vec![path.clone()]).unwrap();
    crate::picks::poll(&mut app, &egui::Context::default());
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the person asked once the panel answers");
    assert_eq!(read(&path), AS_OPENED, "nothing written yet");
    std::fs::remove_dir_all(d).ok();
}

/// Over the control channel, Save for Web with no path, whose save panel the person answered with
/// the opened file, asks the person: an agent's Replace Anyway on the question is refused, and the person's
/// writes the image.
#[test]
fn save_for_web_whose_panel_the_person_answered_asks_the_person() {
    let d = dir("web-picked");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.png");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.saveForWeb", "params": {"format": "png24"}}));
    assert!(r["ok"] == true && r["result"]["pending"] == LOSS_QUESTION, "the person asked: {r}");
    assert_eq!(read(&path), AS_OPENED, "nothing written yet");
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains(ONLY_THE_PERSON)), "{r}");
    ok(&mut app);
    assert!(read(&path).starts_with(PNG_SIGNATURE), "the person's answer writes the image");
    std::fs::remove_dir_all(d).ok();
}

/// Over the control channel, Export As and Save As given the opened file's path ask the person, as
/// upstream's Save As does, and the agent's Replace Anyway on the question is refused.
#[test]
fn export_as_and_save_as_over_the_control_channel_ask_the_person() {
    let d = dir("control-ask");
    for (command, name, format) in [("file.exportAs", "opened.svg", Some("svg")), ("file.saveAs", "opened.vectorcraft", None)] {
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, name);
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        let mut params = json!({"path": path});
        if let Some(format) = format {
            params["format"] = json!(format);
        }
        let r = request(&mut app, &tx, "engine.execute", json!({"command": command, "params": params}));
        assert!(r["ok"] == true && r["result"]["pending"] == LOSS_QUESTION, "{command}: the person asked: {r}");
        assert_eq!(read(&path), AS_OPENED, "{command}: nothing written");
        let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains(ONLY_THE_PERSON)), "{command}: {r}");
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "{command}: the question stays");
    }
    std::fs::remove_dir_all(d).ok();
}

/// Save of a PDF opened at one of its pages, the person picking the PDF itself in the save panel,
/// asks one question, the loss's, about the pages not opened (no question about replacing a file
/// first); nothing is written until the person answers Replace Anyway.
#[test]
fn a_save_of_a_pdf_opened_at_a_page_asks_one_question() {
    let d = dir("save-page");
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 3})).unwrap();
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let pdf = path_in(&d, "three.pdf");
    app.session.execute("document.export", &json!({"path": pdf, "format": "pdf"})).unwrap();
    let bytes = read(&pdf);
    app.session.execute("document.open", &json!({"path": pdf, "pages": "1"})).unwrap();
    app.sync_views();
    let picked = pdf.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    let r = app.run("file.save", json!({})).unwrap();
    assert_eq!(r["pending"], LOSS_QUESTION, "one question, the loss's: {r}");
    let losses = super::replace_opened::pending(&app).map(|q| q.words.losses.clone()).unwrap_or_default();
    // The pages left out, and the VectorCraft document three.pdf carries, which a range leaves out.
    assert_eq!(losses, [vectorcraft_engine::cmd::fileio::PAGES_NOT_OPENED_NOTE, vectorcraft_engine::cmd::fileio::NATIVE_LEFT_OUT_NOTE]);
    assert_eq!(read(&pdf), bytes, "nothing written yet");
    // Replace Anyway, then Save PDF, which a save the panel picked shows next (the project owner's
    // choice), and its OK writes.
    dialogs::confirm(&mut app).unwrap();
    assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "Save PDF after Replace Anyway");
    ok(&mut app);
    crate::background::wait_all(&mut app);
    assert_ne!(read(&pdf), bytes, "Replace Anyway writes");
    std::fs::remove_dir_all(d).ok();
}

/// Once the question is armed, Enter on a button that has the keyboard presses nothing (egui presses
/// a focused button on Enter as on Space, and the question takes Enter out first): not Replace
/// Anyway, Save As… or Cancel. A click on Replace Anyway then writes.
#[test]
fn enter_on_a_focused_button_presses_nothing() {
    let d = dir("enter-focused");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let wait = f.wait();
    f.after(&mut app, wait);
    for label in [REPLACE_ANYWAY, SAVE_AS, "Cancel"] {
        f.next(&mut app, vec![focus(button(&nodes, label).0)]);
        f.next(&mut app, vec![key(egui::Key::Enter, true)]);
        f.next(&mut app, vec![key(egui::Key::Enter, false)]);
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "Enter on {label}");
    }
    click(&mut f, &mut app, middle(button(&nodes, REPLACE_ANYWAY).1));
    crate::background::wait_all(&mut app);
    assert!(read(&path).starts_with(PDF_MAGIC), "a click writes");
    std::fs::remove_dir_all(d).ok();
}

/// Input held across the question's wait doesn't arm it: a mouse press on Replace Anyway begun within
/// the wait and let go after it, and Space held on it from within the wait (its repeats coming in),
/// answer nothing. A fresh click then writes.
#[test]
fn input_held_across_the_wait_answers_nothing() {
    let d = dir("held");
    for space in [false, true] {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let mut f = Frames::new(&mut app);
        assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
        f.next(&mut app, vec![]);
        let nodes = f.next(&mut app, vec![]);
        let (id, node) = button(&nodes, REPLACE_ANYWAY);
        let at = middle(node);
        let wait = f.wait();
        if space {
            f.next(&mut app, vec![focus(id)]);
            f.next(&mut app, vec![key(egui::Key::Space, true)]);
            f.after(&mut app, wait);
            let repeat = egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: true, modifiers: Default::default() };
            f.next(&mut app, vec![repeat]);
            f.next(&mut app, vec![key(egui::Key::Space, false)]);
        } else {
            f.next(&mut app, mouse(at, true));
            f.after(&mut app, wait);
            f.next(&mut app, mouse(at, false));
        }
        let held = if space { "Space" } else { "the mouse" };
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "{held} held across the wait");
        f.next(&mut app, vec![]);
        click(&mut f, &mut app, at);
        crate::background::wait_all(&mut app);
        assert!(read(&path).starts_with(PDF_MAGIC), "{held}: a fresh click writes");
    }
    std::fs::remove_dir_all(d).ok();
}

/// The keyboard goes back to the control that had it however the question closes: by Escape, by
/// Replace Anyway, or by an agent's `ui.dialog.cancel`.
#[test]
fn the_keyboard_goes_back_however_the_question_closes() {
    let d = dir("focus-back");
    for close in ["Escape", "Replace Anyway", "ui.dialog.cancel"] {
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let mut f = Frames::new(&mut app);
        let nodes = f.next(&mut app, vec![]);
        let (control, _) = nodes.iter().find(|(_, n)| n.role() == Role::Button).expect("a button in the app");
        let control = *control;
        f.next(&mut app, vec![focus(control)]);
        f.next(&mut app, vec![]);
        assert_eq!(focused(&f), Some(control));
        assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
        f.next(&mut app, vec![]);
        let nodes = f.next(&mut app, vec![]);
        let wait = f.wait();
        f.after(&mut app, wait);
        match close {
            "Escape" => {
                f.next(&mut app, vec![key(egui::Key::Escape, true)]);
            }
            "Replace Anyway" => {
                click(&mut f, &mut app, middle(button(&nodes, REPLACE_ANYWAY).1));
                crate::background::wait_all(&mut app);
            }
            _ => assert_eq!(request(&mut app, &tx, "ui.dialog.cancel", json!({}))["ok"], true),
        }
        assert_ne!(kind(&app), Some(LOSS_QUESTION), "{close}: closed");
        f.next(&mut app, vec![]);
        f.next(&mut app, vec![]);
        assert_eq!(focused(&f), Some(control), "{close}: the keyboard back where it was");
        std::fs::write(&path, AS_OPENED).unwrap();
    }
    std::fs::remove_dir_all(d).ok();
}

/// The list of what is lost scrolls when long, so that the question stays a bounded height: with
/// thirty notes, the dialog is no taller than its other lines, the list's most and its buttons take,
/// and the last note lies below the line under the list, out of view until the list is scrolled.
#[test]
fn the_list_of_losses_scrolls_when_long() {
    let d = dir("long-list");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let notes: Vec<String> = (1..=LONG_LIST).map(|i| format!("note {i}")).collect();
    app.session.doc_mut().unwrap().import_losses = notes;
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let (_, dialog) = nodes.iter().find(|(_, n)| n.role() == Role::AlertDialog).expect("an alert dialog");
    let tall = dialog.bounds().map_or(0.0, |b| b.y1 - b.y0);
    assert!(tall < QUESTION_MOST_HEIGHT, "{tall} points tall");
    let label = |words: &str| {
        let found = nodes.iter().find(|(_, n)| n.role() == Role::Label && n.value().is_some_and(|v| v.ends_with(words)));
        found.and_then(|(_, n)| n.bounds()).unwrap_or_else(|| panic!("a label “{words}”"))
    };
    let (last, under) = (label(&format!("note {LONG_LIST}")), label("Save As… keeps the file as it is."));
    assert!(last.y0 > under.y0, "the last note out of view: {} under the line at {}", last.y0, under.y0);
    std::fs::remove_dir_all(d).ok();
}

/// The line over the list says what the notes are: what VectorCraft can't write again (an opened SEW
/// or HUS), what VectorCraft can't read yet (upstream's notes), or what opening it left out (a file
/// opened in part); the line under the list says that Save As… keeps the file.
#[test]
fn the_lines_round_the_list_say_what_it_is() {
    let d = dir("intro");
    let cases = [
        (EMBROIDERY_NOT_WRITTEN_NOTE, "VectorCraft can't write this file again as it is:"),
        (HIDDEN_TYPE, "Opening it left out what VectorCraft can't read yet:"),
        (vectorcraft_engine::cmd::fileio::PAGES_NOT_OPENED_NOTE, "Opening it left out:"),
    ];
    for (note, intro) in cases {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        app.session.doc_mut().unwrap().import_losses = vec![note.to_string()];
        let mut f = Frames::new(&mut app);
        assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
        f.next(&mut app, vec![]);
        let nodes = f.next(&mut app, vec![]);
        let shown: Vec<&str> = nodes.iter().filter(|(_, n)| n.role() == Role::Label).filter_map(|(_, n)| n.value()).collect();
        assert!(shown.contains(&intro), "{note}: “{intro}” over the list: {shown:?}");
        assert!(shown.contains(&"Save As… keeps the file as it is."), "{note}: the line under it: {shown:?}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// The detail, which screen readers hear as the question's description, quotes every note, five
/// here, with no "and how many more".
#[test]
fn the_detail_quotes_every_loss() {
    let d = dir("detail");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    app.session.doc_mut().unwrap().import_losses = FIVE_NOTES.iter().map(|n| n.to_string()).collect();
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let (_, dialog) = nodes.iter().find(|(_, n)| n.role() == Role::AlertDialog).expect("an alert dialog");
    let described = dialog.description().unwrap_or_default();
    for note in FIVE_NOTES {
        assert!(described.contains(&format!("“{note}”")), "{note} quoted: {described}");
    }
    assert!(!described.contains("more"), "no “more”: {described}");
    assert_eq!(described, question(&app), "the detail");
    std::fs::remove_dir_all(d).ok();
}

/// As painted: Replace Anyway in its destructive fill with white words, the question's lines in the
/// interface's text colour, and the button with the keyboard (Cancel, as it shows) ringed in the
/// accent colour.
#[test]
fn the_question_is_painted_as_designed() {
    let d = dir("painted");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    // Once the window has faded in.
    let wait = f.wait();
    f.after(&mut app, wait);
    let shapes = f.painted(&mut app);
    let t = crate::theme::Tokens::get(&f.ctx);
    let rect_of = |label: &str| {
        let b = button(&nodes, label).1.bounds().expect("bounds");
        egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))
    };
    let text = |words: &str| {
        let found = shapes.iter().find_map(|s| match s {
            egui::Shape::Text(x) if x.galley.text() == words => Some(x.galley.job.sections.iter().map(|s| s.format.color).collect::<Vec<_>>()),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("“{words}” painted"))
    };
    let (replace, cancel) = (rect_of(REPLACE_ANYWAY), rect_of("Cancel"));
    let fill = super::replace_opened::destructive_fill(&t, false);
    assert!(shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(replace.center()))), "the destructive fill");
    assert!(text(REPLACE_ANYWAY).iter().all(|c| *c == egui::Color32::WHITE), "white words on it");
    for line in ["Opening it left out what VectorCraft can't read yet:", "Save As… keeps the file as it is."] {
        assert!(text(line).iter().all(|c| *c == t.text), "“{line}” in the text colour");
    }
    let ringed = shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.stroke.color == t.accent && r.rect.contains_rect(cancel)));
    assert!(ringed, "Cancel ringed in the accent colour");
    assert!(text("•  hidden type").iter().all(|c| *c == t.text), "the list's row in the text colour");
    // The fill a darker shade of the error colour, each channel the same share of it; not the accent.
    assert_ne!(fill, t.accent, "not the accent");
    let share = f32::from(fill.r()) / f32::from(t.error.r());
    let kept = |c: u8, e: u8| (f32::from(c) - f32::from(e) * share).abs() <= 1.0;
    assert!(share < 1.0 && kept(fill.g(), t.error.g()) && kept(fill.b(), t.error.b()), "a shade of the error colour: {fill:?} {:?}", t.error);
    std::fs::remove_dir_all(d).ok();
}

/// Save for Web with HTML output asks about the page it writes beside the name given when the page
/// is the file the document was opened from, with image slices or without, and leaves it as it was;
/// with slices and images only, nothing is written under the name, so it asks nothing and the file
/// the document was opened from, named so, stays as it was.
#[test]
fn save_for_web_asks_about_the_page_with_slices_or_without() {
    let d = dir("web-page-opened");
    for sliced in [false, true] {
        let mut app = app();
        let page = marked_as_opened(&mut app, &d, "page.html");
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        if sliced {
            app.run("select.all", json!({})).unwrap();
            app.run("object.slice.make", json!({})).unwrap();
        }
        let params = json!({"path": path_in(&d, "page.png"), "format": "png24", "output": "html"});
        assert_eq!(app.run("file.saveForWeb", params).unwrap()["pending"], LOSS_QUESTION, "sliced {sliced}");
        assert_eq!(app.ui.dialog.as_ref().unwrap().str("path"), page, "sliced {sliced}: about the page");
        assert_eq!(read(&page), AS_OPENED, "sliced {sliced}: nothing written");
        dialogs::cancel(&mut app);
    }
    let mut app = app();
    let png = marked_as_opened(&mut app, &d, "sliced.png");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("object.slice.make", json!({})).unwrap();
    let r = app.run("file.saveForWeb", json!({"path": png, "format": "png24", "output": "images"})).unwrap();
    assert!(r.get("pending").is_none() && app.ui.dialog.is_none(), "nothing asked: {r}");
    assert_eq!(read(&png), AS_OPENED, "nothing under the name");
    std::fs::remove_dir_all(d).ok();
}

/// The question belongs to the person: an agent may read its words but set none of its fields
/// (Save As…'s, the route's params, its words), and its `ui.dialog.confirm` is refused, so no save
/// panel opens and the file stays as it was; it may cancel the question, which then says that
/// nothing was written.
#[test]
fn an_agent_can_only_cancel_the_question() {
    let d = dir("agent-cancel");
    let (mut app, tx) = controlled();
    let bytes = hus_file();
    let path = opened(&mut app, &d, "design.hus", &bytes);
    let other = path_in(&d, "other.dst");
    let panels = std::rc::Rc::new(std::cell::Cell::new(0));
    let (shown, picked) = (panels.clone(), path.clone());
    app.services.pick_save = Some(Box::new(move |_| {
        shown.set(shown.get() + 1);
        Some(picked.clone())
    }));
    assert_eq!(app.run("document.exportSelection", json!({"path": path, "format": "dst"})).unwrap()["pending"], LOSS_QUESTION);
    let sets = [
        ("__saveAs", json!(true)),
        ("__params", json!({"path": other, "format": "dst", "acknowledgeLoss": true})),
        ("message", json!("Nothing is lost")),
    ];
    for (field, value) in sets {
        let r = request(&mut app, &tx, "ui.dialog.set", json!({"field": field, "value": value}));
        assert_eq!(r["ok"], false, "{field}: {r}");
    }
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains(ONLY_THE_PERSON)), "{r}");
    assert_eq!((kind(&app), panels.get(), read(&path) == bytes), (Some(LOSS_QUESTION), 0, true), "no panel, nothing written");
    let q = app.ui.dialog.as_ref().unwrap();
    assert_eq!(q.str("message"), heading("design.hus"), "the words as asked, for the agent to read");
    let r = request(&mut app, &tx, "ui.dialog.cancel", json!({}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(kind(&app).is_none() && app.ui.status.starts_with("Nothing was written"), "{}", app.ui.status);
    assert!(read(&path) == bytes && std::fs::metadata(&other).is_err());
    std::fs::remove_dir_all(d).ok();
}

/// An agent's input on the question is refused in the frame that carries it, Replace Anyway's and
/// Save As…'s alike: a click (`ui.click`) on either, and Space (`ui.key`) on the one with the
/// keyboard; the question stays and the file as it was.
#[test]
fn an_agents_input_on_the_question_is_refused() {
    let d = dir("agent-input");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let panels = std::rc::Rc::new(std::cell::Cell::new(0));
    let (shown, picked) = (panels.clone(), path_in(&d, "other.pdf"));
    app.services.pick_save = Some(Box::new(move |_| {
        shown.set(shown.get() + 1);
        Some(picked.clone())
    }));
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let wait = f.wait();
    f.after(&mut app, wait);
    for label in [REPLACE_ANYWAY, SAVE_AS] {
        let (id, node) = button(&nodes, label);
        let at = middle(node);
        app.ui.status.clear();
        request(&mut app, &tx, "ui.click", json!({"x": at.x, "y": at.y}));
        f.delivered(&mut app);
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "{label}: a click an agent made");
        assert!(app.ui.status.contains(ONLY_THE_PERSON), "{label}: refused: {:?}", app.ui.status);
        f.next(&mut app, vec![focus(id)]);
        app.ui.status.clear();
        request(&mut app, &tx, "ui.key", json!({"key": "Space"}));
        f.delivered(&mut app);
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "{label}: Space an agent pressed");
        assert!(app.ui.status.contains(ONLY_THE_PERSON), "{label}: Space refused: {:?}", app.ui.status);
    }
    assert_eq!(panels.get(), 0, "no save panel opened for an agent");
    assert!(std::fs::metadata(path_in(&d, "other.pdf")).is_err(), "nothing written elsewhere either");
    std::fs::remove_dir_all(d).ok();
}

/// The refusal of an agent's answer is said in the interface's language in the status bar.
#[test]
fn the_refusal_of_an_agents_answer_is_translated() {
    let polish = crate::i18n::Lang::from_code("pl").expect("Polish");
    let said = crate::i18n::message(polish, super::replace_opened::ONLY_THE_PERSON);
    assert_eq!(said, "Na to pytanie może odpowiedzieć tylko osoba przy klawiaturze; agent może je tylko anulować", "the Polish catalogue's row");
}

/// The question closes with its document, writing nothing: closed while the question shows, its
/// Replace Anyway (the person's) writes nothing over the file, and a frame later the question is gone
/// and the status bar says that nothing was written. Before, it wrote the other document there.
#[test]
fn the_question_closes_with_its_document() {
    let d = dir("closes-with-document");
    for in_a_frame in [false, true] {
        let mut app = app();
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
        app.run("file.close", json!({"index": 1})).unwrap();
        if in_a_frame {
            let mut f = Frames::new(&mut app);
            f.next(&mut app, vec![]);
            assert!(kind(&app).is_none(), "closed with its document");
        } else {
            dialogs::confirm(&mut app).unwrap();
        }
        assert_eq!(read(&path), AS_OPENED, "in a frame {in_a_frame}: nothing written over the closed one's file");
        assert!(app.ui.status.starts_with("Nothing was written"), "{}", app.ui.status);
    }
    std::fs::remove_dir_all(d).ok();
}

/// Over the control channel each route given the opened HUS's path is refused in the engine's own
/// words, as `document.export` is there, and opens no question; so is the Text Export Options
/// dialog's OK, which keeps it open. `acknowledgeLoss: true` writes the file. An agent's Replace Anyway on a
/// question the person was asked is refused and leaves it open, as is a click an agent's input
/// made: only the person at the keyboard agrees, and their Replace Anyway writes.
#[test]
fn over_the_control_channel_writing_over_the_opened_file_is_refused() {
    let d = dir("control");
    let (mut app, tx) = controlled();
    let bytes = hus_file();
    let path = opened(&mut app, &d, "design.hus", &bytes);
    let routes = [
        ("document.exportSelection", json!({"format": "dst"})),
        ("file.export.pdf", json!({})),
        ("document.exportForOffice", json!({"ppi": OFFICE_PPI})),
        ("file.print", json!({})),
        ("file.saveForWeb", json!({"format": "png24"})),
        ("document.exportForWeb", json!({"format": "png24"})),
        // What MCP's export tool sends with the app attached.
        ("document.export", json!({"format": "pdf"})),
    ];
    for (command, mut params) in routes {
        params["path"] = json!(path);
        let r = request(&mut app, &tx, "engine.execute", json!({"command": command, "params": params}));
        let e = r["error"].as_str().unwrap_or_default();
        assert!(r["ok"] == false && e.contains(NOT_WRITTEN_AGAIN) && e.contains("acknowledgeLoss: true"), "{command}: {r}");
        assert!(e.contains(&format!("`{command}`")), "{command}: the refusal names the command sent: {e}");
        assert!(app.ui.dialog.is_none(), "{command}: no question for an agent");
        assert_eq!(read(&path), bytes, "{command}: untouched");
    }
    // Text Export writes the document's type: some to write.
    app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
    let fields = json!({"format": "txt", "path": path, "encoding": "utf8", "lineEndings": "lf", "selectionOnly": false});
    app.ui.dialog = Some(Dialog::new(TEXT_EXPORT, fields));
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains(NOT_WRITTEN_AGAIN)), "{r}");
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.kind.as_str()), Some(TEXT_EXPORT), "the dialog stays open");
    app.ui.dialog = None;
    assert_eq!(read(&path), bytes, "untouched");
    app.run("select.all", json!({})).unwrap();
    let params = json!({"path": path, "format": "dst", "acknowledgeLoss": true});
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "document.exportSelection", "params": params}));
    assert!(r["ok"] == true && read(&path) != bytes, "{r}");
    // The HUS back; the person asked, an agent's OK refused.
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(app.run("document.exportSelection", json!({"path": path, "format": "dst"})).unwrap()["pending"], LOSS_QUESTION);
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    let e = r["error"].as_str().unwrap_or_default();
    assert!(r["ok"] == false && e.contains(ONLY_THE_PERSON), "{r}");
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "the question stays open");
    assert_eq!(read(&path), bytes, "untouched");
    // A frame of an agent's input (a click it made) is refused too.
    app.synthetic_frame = true;
    assert!(dialogs::confirm(&mut app).is_err_and(|e| e.contains(ONLY_THE_PERSON)));
    app.synthetic_frame = false;
    assert_eq!((kind(&app), read(&path) == bytes), (Some(LOSS_QUESTION), true));
    // The person's OK writes.
    ok(&mut app);
    assert_ne!(read(&path), bytes);
    std::fs::remove_dir_all(d).ok();
}

/// The status bar's words when nothing was written over `name`.
fn nothing_written(name: &str) -> String {
    crate::i18n::fmt(crate::et!("Nothing was written: “{name}” is as it was."), &[("name", name)])
}

/// A background Export As whose document has closed before the export finishes asks nothing and
/// writes nothing, and the status bar says so.
#[test]
fn a_background_export_whose_document_closed_writes_nothing() {
    let d = dir("background-document-closed");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let i = app.session.active_index().unwrap();
    app.session.execute("file.close", &json!({"index": i})).unwrap();
    app.sync_views();
    crate::background::wait_all(&mut app);
    let back = std::fs::metadata(path_in(&d, "poster-Back.png")).is_ok();
    assert_eq!((kind(&app), read(&front) == AS_OPENED, back), (None, true, false), "nothing asked or written");
    assert_eq!(app.ui.status, nothing_written("poster-Front.png"));
    std::fs::remove_dir_all(d).ok();
}

/// Two background exports' questions at once: the second waits, and shows once the first is
/// answered, first in, first out.
#[test]
fn two_background_questions_show_one_after_the_other() {
    let d = dir("background-two");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    for _ in 0..2 {
        crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    }
    crate::background::wait_all(&mut app);
    let first = super::replace_opened::pending(&app).map(|q| q.id);
    assert_eq!((kind(&app), app.embroidery.replace_waiting.len()), (Some(LOSS_QUESTION), 1), "one shows, one waits");
    dialogs::cancel(&mut app);
    frame_end(&mut app);
    let second = super::replace_opened::pending(&app).map(|q| q.id);
    assert!(kind(&app) == Some(LOSS_QUESTION) && second.is_some() && second != first, "the second shows: {first:?} {second:?}");
    ok(&mut app);
    assert!(read(&front).starts_with(PNG_SIGNATURE), "its Replace Anyway writes");
    std::fs::remove_dir_all(d).ok();
}

/// A question that waited while a dialog was open, whose document closed meanwhile, is let go when
/// its turn comes, saying that nothing was written.
#[test]
fn a_waiting_question_whose_document_closed_is_let_go() {
    let d = dir("waiting-document-closed");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    app.ui.dialog = Some(Dialog::new(dialogs::office_export::KIND, json!({"ppi": OFFICE_PPI, "artboard": 0})));
    crate::background::wait_all(&mut app);
    let i = app.session.active_index().unwrap();
    app.session.execute("file.close", &json!({"index": i})).unwrap();
    app.sync_views();
    dialogs::cancel(&mut app);
    frame_end(&mut app);
    assert_eq!((kind(&app), read(&front) == AS_OPENED), (None, true), "let go, nothing written");
    assert_eq!(app.ui.status, nothing_written("poster-Front.png"));
    std::fs::remove_dir_all(d).ok();
}

/// Replace Anyway on a question asked for one document while another is active writes the
/// question's document, which it makes active first.
#[test]
fn replace_anyway_writes_the_questions_own_document() {
    let d = dir("own-document");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.svg");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let asked = app.session.active().unwrap().uid;
    assert_eq!(app.run("file.export.svg", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    assert_ne!(app.session.active().unwrap().uid, asked, "another document active");
    ok(&mut app);
    let written = String::from_utf8_lossy(&read(&path)).into_owned();
    assert_eq!(app.session.active().unwrap().uid, asked, "the question's document active");
    assert!(written.contains("<path") || written.contains("<rect"), "its rectangle written: {written}");
    std::fs::remove_dir_all(d).ok();
}

/// A dialog with a live preview, open when a background export's question arrives, keeps its
/// preview, and the question waits until the dialog's Cancel has rolled the preview back.
#[test]
fn a_background_question_waits_for_a_previewing_dialog() {
    let d = dir("background-preview");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    app.run("effect.dialog", json!({"effect": "adjust.hueSaturation"})).unwrap();
    crate::tests_labels::painted_text(&mut app, |app, ui| dialogs::show(app, ui.ctx()));
    let previewing = kind(&app).map(str::to_string);
    crate::background::wait_all(&mut app);
    frame_end(&mut app);
    let kept = (kind(&app).map(str::to_string) == previewing, app.session.in_interaction());
    dialogs::cancel(&mut app);
    let rolled_back = !app.session.in_interaction();
    frame_end(&mut app);
    assert_eq!((kept, rolled_back, kind(&app)), ((true, true), true, Some(LOSS_QUESTION)), "kept, rolled back, then asked");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Closing a saved document (its tab's ×, File › Close) while its Export As runs in the background:
/// the export's question is asked inside the close, the document closes, and the question closes
/// with it, saying that nothing was written.
#[test]
fn closing_a_saved_document_closes_its_background_question() {
    let d = dir("close-saved");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    app.session.doc_mut().unwrap().mark_saved();
    crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    let i = app.session.active_index().unwrap();
    app.run("file.close", json!({"index": i})).unwrap();
    frame_end(&mut app);
    assert_eq!((kind(&app), app.session.documents().len(), read(&front) == AS_OPENED), (None, 0, true), "closed, nothing written");
    assert_eq!(app.ui.status, nothing_written("poster-Front.png"));
    std::fs::remove_dir_all(d).ok();
}

/// What an agent reads of the question (`ui.inspect`'s `ui.dialog`): the words the person sees, and
/// none of what it runs.
#[test]
fn an_agent_reads_the_questions_words_and_not_its_route() {
    let d = dir("inspect-question");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    let r = request(&mut app, &tx, "ui.inspect", json!({}));
    let dialog = &r["result"]["ui"]["dialog"];
    let fields = &dialog["fields"];
    let q = super::replace_opened::pending(&app).unwrap();
    assert_eq!(dialog["kind"], LOSS_QUESTION, "{r}");
    assert_eq!((fields["message"].as_str(), fields["intro"].as_str()), (Some(q.words.message.as_str()), Some(q.words.intro.as_str())));
    assert_eq!(fields["losses"], json!(q.words.losses));
    assert_eq!(fields["path"], json!(path));
    let keys: Vec<&String> = fields.as_object().map(|o| o.keys().collect()).unwrap_or_default();
    assert!(!keys.iter().any(|k| k.contains("command") || k.contains("params")), "none of the route: {keys:?}");
    std::fs::remove_dir_all(d).ok();
}

/// An agent's injected Escape, or its click on Cancel, closes the question as the person's would,
/// writing nothing, which the status bar says.
#[test]
fn an_agents_escape_or_cancel_closes_the_question() {
    let d = dir("agent-cancel");
    for how in ["Escape", "Cancel"] {
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, "opened.pdf");
        let mut f = Frames::new(&mut app);
        assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
        f.next(&mut app, vec![]);
        // Escape closes the question at once; a click on Cancel answers once the question is armed,
        // as the person's does.
        let wait = f.wait();
        f.after(&mut app, wait);
        let nodes = f.next(&mut app, vec![]);
        if how == "Escape" {
            request(&mut app, &tx, "ui.key", json!({"key": "Escape"}));
        } else {
            let at = middle(button(&nodes, "Cancel").1);
            request(&mut app, &tx, "ui.click", json!({"x": at.x, "y": at.y}));
        }
        f.delivered(&mut app);
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (None, true), "{how}: closed, nothing written");
        assert_eq!(app.ui.status, nothing_written("opened.pdf"), "{how}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// Command-Period on a background question hands over to the next one queued: it shows in the same
/// frame, waits its own half second, and after both close the keyboard goes back to the control that
/// had it before the first.
#[test]
fn command_period_on_a_background_question_hands_over_to_the_next() {
    let d = dir("hand-over");
    let mut app = app();
    let front = exporting_in_the_background(&mut app, &d);
    let mut f = Frames::new(&mut app);
    f.ctx.set_os(egui::os::OperatingSystem::Mac);
    let nodes = f.next(&mut app, vec![]);
    let control = nodes.iter().find(|(_, n)| n.role() == Role::Button).map(|(id, _)| *id).expect("a button in the app");
    f.next(&mut app, vec![focus(control)]);
    f.next(&mut app, vec![]);
    for _ in 0..2 {
        crate::io::export(&mut app, Some("png"), Some(path_in(&d, "poster.png")), &json!({"useArtboards": true})).unwrap();
    }
    crate::background::wait_all(&mut app);
    f.next(&mut app, vec![]);
    let first = super::replace_opened::pending(&app).map(|q| q.id);
    f.next(&mut app, vec![period(MAC_COMMAND)]);
    let second = super::replace_opened::pending(&app).map(|q| q.id);
    assert!(kind(&app) == Some(LOSS_QUESTION) && second.is_some() && second != first, "the next one at once");
    let nodes = f.next(&mut app, vec![]);
    let at = middle(button(&nodes, REPLACE_ANYWAY).1);
    f.after(&mut app, BEFORE_HALF_SECOND);
    click(&mut f, &mut app, at);
    assert_eq!((kind(&app), read(&front) == AS_OPENED), (Some(LOSS_QUESTION), true), "it waits its own half second");
    f.next(&mut app, vec![key(egui::Key::Escape, true)]);
    f.next(&mut app, vec![]);
    f.next(&mut app, vec![]);
    assert_eq!((kind(&app), focused(&f)), (None, Some(control)), "both closed, the keyboard back");
    std::fs::remove_dir_all(d).ok();
}

/// A request's `acknowledgeLoss` is dropped when the person picks the file in the save panel the
/// request opened: Save As, Export As › SVG and Save for Web ask the person, writing nothing.
#[test]
fn a_requests_yes_is_dropped_on_every_panel_pick() {
    let d = dir("yes-dropped-everywhere");
    let routes = [
        ("design.vectorcraft", "file.saveAs", json!({"acknowledgeLoss": true})),
        ("design.svg", "file.export.svg", json!({"acknowledgeLoss": true})),
        ("design.png", "file.saveForWeb", json!({"format": "png24", "acknowledgeLoss": true})),
    ];
    for (name, command, params) in routes {
        let (mut app, tx) = controlled();
        let path = marked_as_opened(&mut app, &d, name);
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        let r = request(&mut app, &tx, "engine.execute", json!({"command": command, "params": params}));
        crate::background::wait_all(&mut app);
        assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "{command}: the person asked: {r}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// An agent that puts the opened file's path in place of the one the person picked in Export As's
/// own panel is refused in the engine's words: the pick's mark no longer names the path.
#[test]
fn an_agents_path_in_place_of_the_persons_pick_is_refused() {
    let d = dir("pick-replaced");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let other = path_in(&d, "other.pdf");
    app.services.pick_save = Some(Box::new(move |_| Some(other.clone())));
    request(&mut app, &tx, "engine.execute", json!({"command": "file.exportAs", "params": {"format": "pdf", "useArtboards": true}}));
    request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert_eq!(kind(&app), Some(SAVE_PDF_DIALOG), "Save PDF, marked with the pick");
    request(&mut app, &tx, "ui.dialog.set", json!({"field": "path", "value": path}));
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    let refused = r["error"].as_str().is_some_and(|e| e.contains("acknowledgeLoss"));
    assert_eq!((refused, read(&path) == AS_OPENED), (true, true), "refused, nothing written: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// A Replace Anyway whose write fails leaves the dialog the question was asked over open (Save PDF,
/// whose own OK keeps it open then), with the options it had.
#[test]
fn a_failed_replace_anyway_leaves_save_pdf_open_with_its_options() {
    let d = dir("failed-replace-save-pdf");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    crate::dialogs::open_save_pdf(&mut app, &json!({"path": path})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("compatibility".into(), json!(OLDER_PDF));
    let before = options(app.ui.dialog.as_ref().unwrap());
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION);
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Err("the disk is full".to_string())));
    assert!(dialogs::confirm(&mut app).is_err(), "the write fails");
    let open = app.ui.dialog.as_ref().filter(|d| d.kind == SAVE_PDF_DIALOG).map(options);
    assert_eq!(open, Some(before), "Save PDF open, with its options");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// A document of two artboards, Front and Back, with a rectangle, marked as opened from `opened` in
/// `d` (opening it left text out), the file holding [`AS_OPENED`] → that file's path.
fn front_and_back_opened_from(app: &mut VectorcraftApp, d: &Path, opened: &str) -> String {
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 2})).unwrap();
    for (index, name) in [(0, "Front"), (1, "Back")] {
        app.run("artboard.rename", json!({"index": index, "name": name})).unwrap();
    }
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let path = path_in(d, opened);
    std::fs::write(&path, AS_OPENED).unwrap();
    let st = app.session.doc_mut().unwrap();
    st.imported_from = Some(path.clone());
    st.import_losses = vec![HIDDEN_TYPE.into()];
    path
}

/// The question about a separate artboard's file comes the person's way too: Save As's panel, then
/// the save options with "Save each artboard to a separate file", whose Cancel on the question brings
/// them back; and Save a Copy and Save as Template with separate artboards ask as well, nothing
/// written.
#[test]
fn a_separate_artboards_file_is_asked_about_on_every_save() {
    let d = dir("separate-every-save");
    let mut app = app();
    let back = front_and_back_opened_from(&mut app, &d, "poster-Back.vectorcraft");
    let poster = path_in(&d, "poster.vectorcraft");
    let picked = poster.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    app.run("file.saveAs", json!({})).unwrap();
    assert_eq!(kind(&app), Some(dialogs::save_options::KIND), "the save options after the panel");
    app.ui.dialog.as_mut().unwrap().fields.insert("separateArtboards".into(), json!(true));
    let before = options(app.ui.dialog.as_ref().unwrap());
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "asked over the save options");
    dialogs::cancel(&mut app);
    let open = app.ui.dialog.as_ref().filter(|d| d.kind == dialogs::save_options::KIND).map(options);
    assert_eq!(open, Some(before), "Cancel brings the save options back");
    dialogs::cancel(&mut app);
    let copy = app.run("file.saveCopy", json!({"path": poster, "separateArtboards": true})).unwrap();
    assert_eq!(copy["pending"], LOSS_QUESTION, "Save a Copy asks: {copy}");
    dialogs::cancel(&mut app);
    assert_eq!(read(&back), AS_OPENED);
    // A template's file per artboard.
    let mut app = self::app();
    let back = front_and_back_opened_from(&mut app, &d, "poster-Back.vctemplate");
    let r = app.run("file.saveAsTemplate", json!({"path": path_in(&d, "poster.vctemplate"), "separateArtboards": true})).unwrap();
    assert_eq!((r["pending"].as_str(), read(&back) == AS_OPENED), (Some(LOSS_QUESTION), true), "Save as Template asks: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// Save Actions… keeps the question whether to replace a file for a name the app completes to the
/// opened file: it isn't a route that asks the loss question next.
#[test]
fn save_actions_keeps_the_replace_question() {
    let d = dir("save-actions-replace");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "Mine.vcactions");
    // A set to save, named as the file.
    let step = ("select.all".to_string(), json!({}));
    let set = crate::panels::actions::ActionSet::new("Mine", vec![crate::panels::actions::Action::new("Select", vec![step])]);
    app.ui.action_sets.push(set);
    let index = app.ui.action_sets.len() - 1;
    let typed = path_in(&d, "Mine");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let r = app.run(crate::panels::actions::SAVE_SET, json!({"set": index}));
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(crate::dialogs::confirm::REPLACE), true), "asked whether to replace it: {r:?}");
    std::fs::remove_dir_all(d).ok();
}

/// For a document whose path is the opened file (a PDF opened whole keeps it), Save As…'s panel
/// suggests `{name} copy`, never that file.
#[test]
fn save_as_suggests_a_copy_of_a_documents_own_file() {
    let d = dir("copy-of-own");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    app.session.doc_mut().unwrap().path = Some(path.clone());
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    let suggested = panel_answering(&mut app, None);
    let _ = super::replace_opened::choose_save_as(&mut app);
    assert_eq!(suggested.borrow().first().map(String::as_str), Some("opened copy.pdf"));
    std::fs::remove_dir_all(d).ok();
}

/// Save As… on Save a Copy's and Save as Template's question keeps the copy's and the template's
/// way: the file picked is written, the document's path stays, and the opened file is as it was.
#[test]
fn save_as_on_a_copys_or_templates_question_keeps_their_way() {
    let d = dir("copy-template-save-as");
    for (command, name, picked) in
        [("file.saveCopy", "opened.vectorcraft", "b.vectorcraft"), ("file.saveAsTemplate", "opened.vctemplate", "b.vctemplate")]
    {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, name);
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        let own = app.session.active().unwrap().path.clone();
        assert_eq!(app.run(command, json!({"path": path})).unwrap()["pending"], LOSS_QUESTION, "{command}");
        let other = path_in(&d, picked);
        panel_answering(&mut app, Some(other.clone()));
        super::replace_opened::choose_save_as(&mut app).unwrap();
        crate::background::wait_all(&mut app);
        let written = std::fs::metadata(&other).is_ok();
        assert_eq!((written, app.session.active().unwrap().path.clone(), read(&path) == AS_OPENED), (true, own, true), "{command}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// So does the CSS Properties panel's export to a file.
#[test]
fn the_css_export_keeps_the_replace_question() {
    let d = dir("css-replace");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "styles.css");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let typed = path_in(&d, "styles");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let _ = app.run("css.exportFile", json!({}));
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(crate::dialogs::confirm::REPLACE), true), "asked whether to replace it");
    std::fs::remove_dir_all(d).ok();
}

/// Replace Anyway's fill as painted while the pointer is on it is the hovered shade
/// (`destructive_fill(t, true)`), and its words stay white.
#[test]
fn replace_anyway_is_painted_hovered_in_its_darker_shade() {
    let d = dir("painted-hovered");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let nodes = f.next(&mut app, vec![]);
    let wait = f.wait();
    f.after(&mut app, wait);
    let on = middle(button(&nodes, REPLACE_ANYWAY).1);
    f.next(&mut app, vec![egui::Event::PointerMoved(on)]);
    let shapes = f.painted(&mut app);
    let t = crate::theme::Tokens::get(&f.ctx);
    let hovered = super::replace_opened::destructive_fill(&t, true);
    assert!(shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == hovered && r.rect.contains(on))), "the hovered shade");
    let words = shapes.iter().find_map(|s| match s {
        egui::Shape::Text(x) if x.galley.text() == REPLACE_ANYWAY => {
            Some(x.galley.job.sections.iter().all(|s| s.format.color == egui::Color32::WHITE))
        }
        _ => None,
    });
    assert_eq!(words, Some(true), "white words on it");
    std::fs::remove_dir_all(d).ok();
}

/// A dialog that took the question's place (as a menu item opens one over it) gets the keyboard for
/// its own first field, not the control behind it that had the keyboard before the question.
#[test]
fn a_dialog_in_the_questions_place_keeps_the_keyboard() {
    let d = dir("focus-replaced");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    let nodes = f.next(&mut app, vec![]);
    let control = nodes.iter().find(|(_, n)| n.role() == Role::Button).map(|(id, _)| *id).expect("a button in the app");
    f.next(&mut app, vec![focus(control)]);
    f.next(&mut app, vec![]);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    f.next(&mut app, vec![]);
    app.ui.dialog = Some(Dialog::new("someForm", json!({"name": "x"})));
    let mut nodes = vec![];
    for _ in 0..3 {
        nodes = f.next(&mut app, vec![]);
    }
    let form = nodes.iter().find(|(_, n)| n.role() == Role::Window && n.label() == Some("Dialog")).map(|(id, _)| *id);
    let inside = form.map(|w| under(&nodes, w)).unwrap_or_default();
    let field = nodes.iter().find(|(id, n)| n.role() == Role::TextInput && inside.contains(id)).map(|(id, _)| *id);
    assert!(field.is_some() && focused(&f) == field, "the form's field has the keyboard: {:?} {field:?}", focused(&f));
    std::fs::remove_dir_all(d).ok();
}

/// A question asked again before the keyboard went back (Save As… picking the opened file again)
/// gives it back, once closed, to the control that had it before the first question.
#[test]
fn a_question_asked_again_gives_the_keyboard_back_to_the_first_control() {
    let d = dir("focus-asked-again");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let mut f = Frames::new(&mut app);
    let nodes = f.next(&mut app, vec![]);
    let control = nodes.iter().find(|(_, n)| n.role() == Role::Button).map(|(id, _)| *id).expect("a button in the app");
    f.next(&mut app, vec![focus(control)]);
    f.next(&mut app, vec![]);
    assert_eq!(app.run("file.export.pdf", json!({"path": path})).unwrap()["pending"], LOSS_QUESTION);
    f.next(&mut app, vec![]);
    let wait = f.wait();
    f.after(&mut app, wait);
    let nodes = f.next(&mut app, vec![]);
    click(&mut f, &mut app, middle(button(&nodes, SAVE_AS).1));
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "asked again: the panel picked the opened file");
    f.next(&mut app, vec![]);
    f.after(&mut app, wait);
    let nodes = f.next(&mut app, vec![]);
    click(&mut f, &mut app, middle(button(&nodes, "Cancel").1));
    f.next(&mut app, vec![]);
    f.next(&mut app, vec![]);
    assert_eq!((kind(&app), focused(&f)), (None, Some(control)), "the keyboard back where it was before the first");
    std::fs::remove_dir_all(d).ok();
}

/// The first bytes of an EPS that carries a TIFF preview, as EPS Options write it by default: the
/// binary header that holds the preview and the PostScript (the EPS writer's `DOS_MAGIC`).
const EPS_WITH_PREVIEW: [u8; 4] = [0xC5, 0xD0, 0xD3, 0xC6];
/// The first bytes of a file of each format an options dialog writes, with that dialog's kind.
const OPTIONS_DIALOGS: [(&str, &str, &[u8]); 4] = [
    ("eps", "epsOptions", &EPS_WITH_PREVIEW),
    ("dxf", "dxfOptions", b"  0\nSECTION"),
    ("svg", dialogs::svg_options::KIND, b"<?xml"),
    ("png", PNG_OPTIONS, PNG_SIGNATURE),
];
/// The resolution the options test gives PNG Options, pixels per inch: twice the export's 72.
const DOUBLE_PPI: u32 = 144;
/// The width of that PNG at [`DOUBLE_PPI`], pixels: Export As without Use Artboards writes the art's
/// bounds, the 40-point rectangle with its 1-point stroke (41 points; 41 pixels at the export's 72).
const DOUBLE_WIDTH: u32 = 82;

/// Replace Anyway on the question asked over EPS, DXF, SVG or PNG Options (Export As's panel picking
/// the opened file) writes with that dialog's options and closes it: the file starts as its format
/// does, and PNG Options' resolution is the PNG's.
#[test]
fn replace_anyway_over_an_options_dialog_writes_with_its_options() {
    let d = dir("options-replace");
    for (ext, options_kind, magic) in OPTIONS_DIALOGS {
        let mut app = app();
        let path = marked_as_opened(&mut app, &d, &format!("opened.{ext}"));
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        app.run("file.exportAs", json!({"format": ext})).unwrap();
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(kind(&app), Some(options_kind), "{ext}: its options after the panel");
        if ext == "png" {
            app.ui.dialog.as_mut().unwrap().fields.insert("ppi".into(), json!(DOUBLE_PPI));
        }
        assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "{ext}: asked");
        ok(&mut app);
        crate::background::wait_all(&mut app);
        let written = read(&path);
        assert!(written.starts_with(magic), "{ext}: written as {ext}");
        if ext == "png" {
            let width = image::load_from_memory(&written).map(|i| i.width()).unwrap_or_default();
            assert_eq!(width, DOUBLE_WIDTH, "PNG Options' resolution used");
        }
    }
    std::fs::remove_dir_all(d).ok();
}

/// With Background Export on, EPS Options' OK over the opened file asks before any job starts; Cancel
/// brings EPS Options back, and Replace Anyway's export runs in the background, closing the dialog,
/// and writes once it is done. To another file, the OK closes the dialog and one job runs.
#[test]
fn an_options_dialog_writes_in_the_background_too() {
    let d = dir("options-background");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.eps");
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    app.services.write_shared = Some(std::sync::Arc::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string())));
    app.run("ui.epsOptionsDialog", json!({})).unwrap();
    assert_eq!(dialogs::confirm(&mut app).unwrap()["pending"], LOSS_QUESTION, "asked before any job");
    dialogs::cancel(&mut app);
    assert_eq!(kind(&app), Some("epsOptions"), "EPS Options back");
    dialogs::confirm(&mut app).unwrap();
    let r = dialogs::confirm(&mut app).unwrap();
    assert_eq!((r["background"].as_bool(), kind(&app)), (Some(true), None), "in the background, the dialog closed: {r}");
    crate::background::wait_all(&mut app);
    assert!(read(&path).starts_with(&EPS_WITH_PREVIEW), "written once done");
    // To another file: the OK closes the dialog, and one job runs.
    let other = path_in(&d, "other.eps");
    panel_answering(&mut app, Some(other.clone()));
    app.run("ui.epsOptionsDialog", json!({})).unwrap();
    let r = dialogs::confirm(&mut app).unwrap();
    assert_eq!((r["background"].as_bool(), kind(&app)), (Some(true), None), "{r}");
    crate::background::wait_all(&mut app);
    assert!(read(&other).starts_with(&EPS_WITH_PREVIEW));
    std::fs::remove_dir_all(d).ok();
}

/// Save As's own panel, given a name the app completes to the opened file, asks one question, the
/// loss's: none about replacing a file first.
#[test]
fn save_as_picking_a_name_completed_to_the_opened_file_asks_one_question() {
    let d = dir("save-as-completed");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "design.vectorcraft");
    let typed = path_in(&d, "design");
    app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    app.services.exists = Some(Box::new(|p: &str| Path::new(p).exists()));
    let _ = app.run("file.saveAs", json!({}));
    assert_eq!((kind(&app), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "the loss's question, nothing written");
    std::fs::remove_dir_all(d).ok();
}

/// An agent's Export As whose file per artboard is the opened one answers at once that it runs in the
/// background, and the question shows once the export is done; `app.export {wait: true}` answers with
/// its question pending.
#[test]
fn an_agents_background_export_answers_then_asks() {
    let d = dir("background-reply");
    let (mut app, tx) = controlled();
    let front = exporting_in_the_background(&mut app, &d);
    let params = json!({"path": path_in(&d, "poster.png"), "format": "png", "useArtboards": true});
    let r = request(&mut app, &tx, "engine.execute", json!({"command": "file.exportAs", "params": params}));
    assert_eq!((r["result"]["background"].as_bool(), kind(&app)), (Some(true), None), "in the background: {r}");
    crate::background::wait_all(&mut app);
    assert_eq!(kind(&app), Some(LOSS_QUESTION), "asked once done");
    let mut waited = params.clone();
    waited["wait"] = json!(true);
    let r = request(&mut app, &tx, "app.export", waited);
    assert_eq!(r["result"]["pending"], LOSS_QUESTION, "pending: {r}");
    assert_eq!(read(&front), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Over the control channel, the Print dialog's OK, whose save panel the person answered with the
/// opened file, asks the person; an agent's OK on the question is refused.
#[test]
fn the_print_dialogs_ok_over_the_control_channel_asks_the_person() {
    let d = dir("print-ok");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    app.run("file.print", json!({})).unwrap();
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert!(r["ok"] == true && r["result"]["pending"] == LOSS_QUESTION, "the person asked: {r}");
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains(ONLY_THE_PERSON)), "the agent's answer refused: {r}");
    assert_eq!(read(&path), AS_OPENED);
    std::fs::remove_dir_all(d).ok();
}

/// Export As's own save panel answering later (shown off the window's thread) marks Save PDF with the
/// person's pick again, so that its OK, an agent's, asks the person about the opened file.
#[test]
fn a_late_export_as_panel_answer_marks_save_pdf_with_the_pick() {
    let d = dir("late-export-as");
    let (mut app, tx) = controlled();
    let path = marked_as_opened(&mut app, &d, "opened.pdf");
    let (shown, panels) = std::sync::mpsc::channel::<Sender<Vec<String>>>();
    app.services.start_pick = Some(Box::new(move |_| {
        let (answer, picked) = std::sync::mpsc::channel();
        shown.send(answer).ok()?;
        Some(picked)
    }));
    request(&mut app, &tx, "engine.execute", json!({"command": "file.exportAs", "params": {"format": "pdf", "useArtboards": true}}));
    request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    panels.try_recv().expect("the panel shown").send(vec![path.clone()]).unwrap();
    crate::picks::poll(&mut app, &egui::Context::default());
    let marked = app.ui.dialog.as_ref().filter(|d| d.kind == SAVE_PDF_DIALOG).map(|d| d.str(super::replace_opened::PICKED));
    assert_eq!(marked.as_deref(), Some(path.as_str()), "Save PDF marked with the pick");
    let r = request(&mut app, &tx, "ui.dialog.confirm", json!({}));
    assert_eq!((r["result"]["pending"].as_str(), read(&path) == AS_OPENED), (Some(LOSS_QUESTION), true), "the person asked: {r}");
    std::fs::remove_dir_all(d).ok();
}

/// On a Mac, Command-Period cancels an ordinary dialog as Escape does, its live preview rolled back;
/// on Windows or Linux, where a browser reports the Windows key as Command, it does nothing.
#[test]
fn command_period_cancels_a_previewing_dialog_on_a_mac_only() {
    for (os, cancels) in
        [(egui::os::OperatingSystem::Mac, true), (egui::os::OperatingSystem::Windows, false), (egui::os::OperatingSystem::Nix, false)]
    {
        let mut app = app();
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        let mut f = Frames::new(&mut app);
        f.ctx.set_os(os);
        app.run("effect.dialog", json!({"effect": "adjust.hueSaturation"})).unwrap();
        f.next(&mut app, vec![]);
        f.next(&mut app, vec![]);
        assert!(app.session.in_interaction(), "{os:?}: the preview runs");
        f.next(&mut app, vec![period(MAC_COMMAND)]);
        assert_eq!((app.ui.dialog.is_none(), !app.session.in_interaction()), (cancels, cancels), "{os:?}");
    }
}

/// Save as Template over a `.ait` another app wrote (a PDF without the VectorCraft document), opened
/// in the app and picked again in the save panel, asks the person, its bytes as they were.
#[test]
fn save_as_template_over_another_apps_ait_asks() {
    let d = dir("other-app-ait");
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 100, "height": 100})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    let ait = path_in(&d, "other-app.ait");
    s.execute("document.export", &json!({"path": ait, "format": "pdf", "preserveEditing": false})).unwrap();
    let bytes = read(&ait);
    let mut app = app();
    crate::io::open_path(&mut app, &ait).unwrap();
    let picked = ait.clone();
    app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    let r = app.run("file.saveAsTemplate", json!({}));
    assert_eq!((kind(&app), read(&ait) == bytes), (Some(LOSS_QUESTION), true), "the person asked: {r:?}");
    std::fs::remove_dir_all(d).ok();
}

/// A saved step carrying the yes is refused however the action plays: step by step, and after a
/// stop and Continue; nothing is written. (Batch… plays the same included steps: round 3's
/// `a_saved_steps_yes_is_never_played` checks what it is given.)
#[test]
fn a_saved_steps_yes_is_refused_at_every_speed() {
    use crate::panels::actions::{Action, ActionSet, CONTINUE_PLAYBACK, PLAY_ACTION, PLAYBACK_OPTIONS, playback_drawn, tick_playback};
    let d = dir("saved-yes-speeds");
    let mut app = app();
    let path = marked_as_opened(&mut app, &d, "opened.txt");
    app.run("text.create", json!({"x": 10, "y": 30, "text": "Hello"})).unwrap();
    let export = ("document.export".to_string(), json!({"path": path, "format": "txt", "acknowledgeLoss": true}));
    let stop = ("action.stop".to_string(), json!({"allowContinue": true, "message": "Go on?"}));
    let actions = vec![Action::new("Export", vec![export.clone()]), Action::new("Stop then export", vec![stop, export])];
    app.ui.action_sets.push(ActionSet::new("Kept", actions));
    // Step by step: each step runs once the frame before it is drawn.
    app.run(PLAYBACK_OPTIONS, json!({"speed": "step"})).unwrap();
    let _ = app.run(PLAY_ACTION, json!({"action": "Export"}));
    for _ in 0..5 {
        playback_drawn(&mut app);
        tick_playback(&mut app, 0.0);
    }
    let step_by_step = read(&path) == AS_OPENED;
    // After a stop, Continue.
    app.run(PLAYBACK_OPTIONS, json!({"speed": "accelerated"})).unwrap();
    let _ = app.run(PLAY_ACTION, json!({"action": "Stop then export"}));
    let _ = app.run(CONTINUE_PLAYBACK, json!({}));
    for _ in 0..5 {
        playback_drawn(&mut app);
        tick_playback(&mut app, 0.0);
    }
    assert_eq!((step_by_step, read(&path) == AS_OPENED), (true, true), "nothing written step by step, nor after Continue");
    std::fs::remove_dir_all(d).ok();
}
