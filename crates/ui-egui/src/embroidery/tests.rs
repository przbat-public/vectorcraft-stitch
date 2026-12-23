//! The embroidery interface's own tests that need the app: the control channel's picture of the
//! stitches.

use serde_json::{Value, json};
use vectorcraft_engine::Session;

use crate::control::ControlRequest;
use crate::{Services, VectorcraftApp};

/// An app answering control requests, and a way to send it one.
fn controlled() -> (VectorcraftApp, std::sync::mpsc::Sender<ControlRequest>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (VectorcraftApp::new(Session::new(), Services::default()).with_control(rx), tx)
}

fn request(app: &mut VectorcraftApp, tx: &std::sync::mpsc::Sender<ControlRequest>, method: &str, params: Value) -> Value {
    let (req, reply) = ControlRequest::new(method, params);
    tx.send(req).unwrap();
    app.drain_control(&egui::Context::default());
    reply.try_recv().unwrap()
}

/// The PNG of a `ui.render` reply, decoded.
fn image(r: &Value) -> image::RgbaImage {
    let png = vectorcraft_format::base64_decode(r["result"]["pngBase64"].as_str().unwrap_or_else(|| panic!("no picture: {r}"))).unwrap();
    image::load_from_memory(&png).unwrap().to_rgba8()
}

/// `ui.render {stitchPreview: true}` draws the artboard's stitches, the art's square in its
/// thread's colour as `embroidery.render` draws it; without it, the art; with no document, an error.
#[test]
fn ui_render_draws_the_stitches_when_asked() {
    let (mut app, tx) = controlled();
    assert_eq!(request(&mut app, &tx, "ui.render", json!({"stitchPreview": true}))["ok"], false, "no document");
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 1})).unwrap();
    app.run("paint.setStroke", json!({"none": true})).unwrap();
    app.run("paint.setFill", json!({"color": "#2a6fdb"})).unwrap();
    app.run("shape.rectangle", json!({"x": 20, "y": 20, "width": 60, "height": 60})).unwrap();
    let stitches = image(&request(&mut app, &tx, "ui.render", json!({"stitchPreview": true, "scale": 2})));
    let art = image(&request(&mut app, &tx, "ui.render", json!({"scale": 2})));
    assert_eq!((stitches.width(), stitches.height()), (200, 200));
    let r = app.run("embroidery.render", json!({"artboard": 0, "scale": 2})).unwrap();
    let png = vectorcraft_format::base64_decode(r["dataBase64"].as_str().unwrap()).unwrap();
    let engine = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(stitches, engine, "the same drawing as embroidery.render");
    assert_eq!(art.get_pixel(100, 100).0, [0x2a, 0x6f, 0xdb, 255]);
    // The square's middle in its palette thread's colour, not the art's.
    let threads = app.run("embroidery.threads", json!({})).unwrap();
    let thread = threads["blocks"][0]["thread"]["color"].as_str().unwrap();
    let rgb = u32::from_str_radix(thread.trim_start_matches('#'), 16).unwrap().to_be_bytes();
    assert_ne!(thread, "#2a6fdb", "a palette thread other than the art's colour");
    assert_eq!(stitches.get_pixel(100, 100).0, [rgb[1], rgb[2], rgb[3], 255], "the thread {thread}");
    assert_eq!(stitches.get_pixel(2, 2).0, [255, 255, 255, 255], "the fabric");
    // Marked as the stitch view marks them: with Show Needle Points on, as embroidery.render with
    // needlePoints draws them; with Show Jumps and Cuts off, without jumps.
    app.run("view.stitchPreview.needlePoints", json!({"on": true})).unwrap();
    app.run("view.stitchPreview.jumps", json!({"on": false})).unwrap();
    let marked = image(&request(&mut app, &tx, "ui.render", json!({"stitchPreview": true, "scale": 2})));
    let r = app.run("embroidery.render", json!({"artboard": 0, "scale": 2, "needlePoints": true, "jumps": false})).unwrap();
    let png = vectorcraft_format::base64_decode(r["dataBase64"].as_str().unwrap()).unwrap();
    assert_eq!(marked, image::load_from_memory(&png).unwrap().to_rgba8(), "the view's own marks");
}

/// An embroidery export from the app (File › Export) writes with its options alone: the stitch
/// preview still plans with none, so it shows what an export without them writes.
#[test]
fn an_export_from_the_app_leaves_the_preview_as_it_was() {
    use vectorcraft_engine::EmbroideryOptions;
    let services = Services { write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))), ..Default::default() };
    let mut app = VectorcraftApp::new(Session::new(), services);
    app.session.execute("prefs.set", &json!({"values": {"backgroundExport": false}})).unwrap();
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 1})).unwrap();
    app.run("shape.rectangle", json!({"x": 20, "y": 20, "width": 60, "height": 60})).unwrap();
    let before = app.session.embroidery_plan_key(&EmbroideryOptions::default());
    crate::io::export(&mut app, Some("dst"), Some("/out/a.dst".into()), &json!({"spacing": 0.5})).unwrap();
    assert_eq!(app.session.embroidery_plan_key(&EmbroideryOptions::default()), before, "the same plan: the document is as it was");
}

/// View › Stitch Preview follows Pixel Preview, with its options in a submenu; their checkmarks
/// follow the active document's stitch view; ⌘E toggles it; the tab says "Stitches" while the
/// canvas shows them; `ui.set {stitchPreview}` sets it.
#[test]
fn the_view_menu_the_tab_and_the_control_channel_reach_the_stitch_view() {
    use crate::menus::{Item, checked, menu_tree};
    let tree = menu_tree();
    let view = &tree.iter().find(|(name, _)| *name == "View").unwrap().1;
    let ids: Vec<&str> = view.iter().filter_map(|i| if let Item::Cmd(_, id, _) = i { Some(*id) } else { None }).collect();
    let at = ids.iter().position(|id| *id == "view.pixelPreview").unwrap();
    assert_eq!(ids.get(at + 1), Some(&"view.stitchPreview"), "{ids:?}");
    let options = view
        .iter()
        .find_map(|i| match i {
            Item::Sub("Stitch Preview Options", items) => Some(items),
            _ => None,
        })
        .unwrap();
    let options: Vec<&str> = options.iter().filter_map(|i| if let Item::Cmd(_, id, _) = i { Some(*id) } else { None }).collect();
    assert_eq!(options, ["view.stitchPreview.jumps", "view.stitchPreview.needlePoints", "view.stitchPreview.artwork", "view.checkMarks"]);
    let sc = crate::shortcuts::all_shortcuts().into_iter().find(|(_, id, _)| *id == "view.stitchPreview").map(|(sc, ..)| sc);
    assert_eq!(sc, crate::shortcuts::parse("Cmd+E"));

    let (mut app, tx) = controlled();
    app.run("file.new", json!({"width": 100, "height": 100, "artboards": 1})).unwrap();
    app.run("shape.rectangle", json!({"x": 20, "y": 20, "width": 60, "height": 60})).unwrap();
    let none = Value::Null;
    assert_eq!(checked(&app, "view.stitchPreview", &none), Some(false));
    assert_eq!(checked(&app, "view.stitchPreview.jumps", &none), Some(true));
    let title = |app: &VectorcraftApp| {
        let d = app.session.active().unwrap();
        crate::chrome::tab_title(
            d,
            1.0,
            app.outline_view(),
            app.session.prefs.display_print_size,
            crate::embroidery::menu::shows_stitches(app, d, app.outline_view()),
        )
    };
    assert!(title(&app).ends_with("(RGB/Preview)"), "{}", title(&app));
    assert_eq!(request(&mut app, &tx, "ui.set", json!({"stitchPreview": true}))["ok"], true);
    assert_eq!(checked(&app, "view.stitchPreview", &none), Some(true));
    assert!(title(&app).ends_with("(RGB/Stitches)"), "{}", title(&app));
    app.run("view.stitchPreview.artwork", json!({})).unwrap();
    assert_eq!(checked(&app, "view.stitchPreview.artwork", &none), Some(true));
    // With Outline on too, the stitches are still what the canvas shows.
    app.run("view.outline", json!({})).unwrap();
    assert!(title(&app).ends_with("(RGB/Stitches)"), "{}", title(&app));
    assert_eq!(request(&mut app, &tx, "ui.set", json!({"stitchPreview": false}))["ok"], true);
    assert!(title(&app).ends_with("(RGB/Outline)"), "{}", title(&app));
}

/// One headless frame at `time`, as the app runs one: the logic, the canvas and what is drawn over
/// it, and the preview's scheduling at its end.
fn frame(app: &mut VectorcraftApp, ctx: &egui::Context, time: f64) {
    let raw = egui::RawInput {
        time: Some(time),
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        crate::canvas::show(app, ui);
        crate::embroidery::canvas_controls(app, ui);
        crate::embroidery::stitch_preview::schedule(app, ui.ctx());
    });
    out.textures_delta.clear();
}

/// `ui.inspect {stitchPreview}` says how the active document's stitch view stands; a window
/// capture waits while its plan is waiting or under way; the canvas's notice says it is planning
/// once the stitches shown have been out of date a while, and why a design can't be planned.
#[test]
fn inspect_screenshots_and_the_notice_follow_the_plan() {
    let (mut app, tx) = controlled();
    let ctx = egui::Context::default();
    let inspect = |app: &mut VectorcraftApp| request(app, &tx, "ui.inspect", json!({}))["result"]["stitchPreview"].clone();
    assert_eq!(inspect(&mut app), Value::Null, "no document");
    app.run("file.new", json!({"width": 200, "height": 200, "artboards": 1})).unwrap();
    app.run("shape.rectangle", json!({"x": 20, "y": 20, "width": 100, "height": 100})).unwrap();
    frame(&mut app, &ctx, 0.0);
    let v = inspect(&mut app);
    assert_eq!((&v["state"], &v["on"], &v["drawn"]), (&json!("off"), &json!(false), &json!(false)), "{v}");
    app.run("view.stitchPreview", json!({"on": true})).unwrap();
    for t in [0.1, 0.2] {
        frame(&mut app, &ctx, t);
    }
    let v = inspect(&mut app);
    assert_eq!((&v["state"], &v["drawn"], &v["notice"]), (&json!("fresh"), &json!(true), &Value::Null), "{v}");
    assert!(v["generation"].as_u64().is_some() && v["planMs"].as_f64().is_some(), "{v}");
    let uid = app.session.active().unwrap().uid;
    assert!(!crate::embroidery::holds_screenshots(&app, 0.2));
    // A heavy design after an edit: stale while it waits for the quiet time, the capture waits.
    app.embroidery.preview.set_plan_ms(uid, 1000.0);
    app.run("object.move", json!({"dx": 2, "dy": 0})).unwrap();
    frame(&mut app, &ctx, 1.0);
    assert!(crate::embroidery::holds_screenshots(&app, 1.0));
    assert_eq!(inspect(&mut app)["state"], "stale");
    assert_eq!(crate::embroidery::notice::text(&app, 1.0), None, "no notice at once");
    let notice = crate::embroidery::notice::text(&app, 1.5).map(|(t, _)| t);
    assert_eq!(notice.as_deref(), Some("Planning stitches…"));
    frame(&mut app, &ctx, 1.2);
    frame(&mut app, &ctx, 1.3);
    assert!(!crate::embroidery::holds_screenshots(&app, 1.3), "planned once quiet");
    assert_eq!(inspect(&mut app)["state"], "fresh");
    // Three metres a side: more stitches than one shape may have.
    app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 8500, "height": 8500})).unwrap();
    for t in [2.0, 2.2, 2.4] {
        frame(&mut app, &ctx, t);
    }
    let v = inspect(&mut app);
    assert_eq!(v["state"], "failed", "{v}");
    assert!(v["error"].as_str().is_some_and(|e| !e.is_empty()));
    assert!(v["notice"].as_str().is_some_and(|n| n.starts_with("Can't plan the stitches: ")), "{v}");
    assert!(!crate::embroidery::holds_screenshots(&app, 2.4), "a failure doesn't hold a capture");
}

/// The fork's UI commands and control keys answer every junk parameter, with and without a
/// document, without a panic, as upstream's own UI commands are swept; the app draws a frame after.
#[test]
fn the_embroidery_ui_commands_and_control_keys_answer_junk_without_a_panic() {
    use vectorcraft_testkit::strategies::{junk_params, junk_values};
    let ids = [
        "ui.embroideryPanel",
        "view.zoomTo",
        "view.checkMarks",
        "embroidery.nextHit",
        "embroidery.previousHit",
        "embroidery.showFinding",
        "embroidery.copySettings",
        "embroidery.pasteSettings",
        "embroidery.documentSetup",
    ];
    for with_document in [false, true] {
        let (mut app, tx) = controlled();
        if with_document {
            app.run("file.new", json!({"width": 200, "height": 200, "artboards": 1})).unwrap();
            app.run("shape.rectangle", json!({"x": 20, "y": 20, "width": 60, "height": 40})).unwrap();
            app.run("view.stitchPreview", json!({"on": true})).unwrap();
        }
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        for id in ids {
            let doc = crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).unwrap_or_else(|| panic!("{id} is a UI command")).3;
            let params = junk_params(doc, "/nonexistent");
            // A command that takes no parameters gets junk values alone.
            assert!(params.len() >= 5 || doc.starts_with("{}"), "{id}");
            for p in params.into_iter().chain(junk_values()) {
                let _ = app.run(id, p);
            }
        }
        for method in ["ui.set", "ui.render"] {
            for v in junk_values() {
                let r = request(&mut app, &tx, method, json!({ "stitchPreview": v }));
                assert!(r.get("ok").is_some(), "{method} {v}: {r}");
            }
        }
        // The app's fonts: with no document the canvas draws its empty state's heading.
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        frame(&mut app, &ctx, 1.0);
    }
}

/// Frames until no convert or Nearest Connection is under way, or a deadline generous for a busy
/// machine has passed.
fn until_done(app: &mut VectorcraftApp, ctx: &egui::Context) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while super::convert_job::running(app) || super::nearest::running(app) {
        assert!(std::time::Instant::now() < deadline, "still working");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::convert_job::poll(app, ui.ctx());
            super::nearest::poll(app, ui.ctx());
        });
        out.textures_delta.clear();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A person's Convert to Manual Stitches, Restore Object and Nearest Connection from the command
/// palette run as the Embroidery panel runs them: Convert and Nearest Connection off the interface
/// thread, the status bar saying what they did; Restore at once while the stitches are as
/// converted, saying so, and asking first once they were edited.
#[test]
fn the_palette_runs_convert_restore_and_nearest_connection_as_the_panel_does() {
    let ctx = egui::Context::default();
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 400, "artboards": 1})).unwrap();
    app.run("paint.setStroke", json!({"none": true})).unwrap();
    app.run("paint.setFill", json!({"color": "#cc2222"})).unwrap();
    let a = app.run("shape.rectangle", json!({"x": 20, "y": 20, "width": 60, "height": 40})).unwrap()["id"].as_u64().unwrap();
    app.run("shape.rectangle", json!({"x": 120, "y": 20, "width": 60, "height": 40})).unwrap();
    app.run("select.set", json!({"ids": [a]})).unwrap();
    let manual = |app: &mut VectorcraftApp| app.run("embroidery.info", json!({"ids": [a]})).unwrap()["manual"].is_object();
    crate::menus::invoke(&mut app, "embroidery.convertToManual", json!({}));
    assert!(super::convert_job::running(&app), "converting off the interface thread");
    until_done(&mut app, &ctx);
    assert_eq!(app.ui.status, "1 object converted to manual stitches: Restore Object brings it back");
    assert!(manual(&mut app));
    crate::menus::invoke(&mut app, "embroidery.restoreObject", json!({}));
    assert!(app.ui.dialog.is_none(), "as converted: restored without a question");
    assert_eq!(app.ui.status, "1 object restored");
    assert!(!manual(&mut app));
    // Edited since converting: asked first.
    app.run("embroidery.convertToManual", json!({"ids": [a]})).unwrap();
    let run = app.session.doc().unwrap().doc.node(vectorcraft_doc::NodeId(a)).unwrap().children().unwrap()[0].id.0;
    app.run("embroidery.moveNeedlePoints", json!({"needlePoints": [{"id": run, "index": 1}], "dx": 1})).unwrap();
    app.run("select.set", json!({"ids": [a]})).unwrap();
    crate::menus::invoke(&mut app, "embroidery.restoreObject", json!({}));
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.kind == super::restore_dialog::KIND), "edited: asked first");
    assert!(manual(&mut app), "nothing restored yet");
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(!manual(&mut app), "the question's Restore put it back");
    crate::menus::invoke(&mut app, "embroidery.nearestConnection", json!({}));
    assert!(super::nearest::running(&app), "searching off the interface thread");
    until_done(&mut app, &ctx);
    assert!(app.ui.status.starts_with("Nearest Connection · "), "{}", app.ui.status);
}

/// Image Trace's refusal of a live object is said in the language's own words, as itself (the
/// status bar shows a message's start, which said "invalid parameters"), its menus named as they
/// are there, in every language.
#[test]
fn image_traces_refusal_of_a_live_object_is_said_in_the_language() {
    let said = vectorcraft_engine::cmd::embroidery::LIVE_EMBROIDERY_REFUSED;
    let pl = crate::i18n::Lang::from_code("pl").expect("Polish");
    assert_eq!(crate::i18n::message(pl, said), "żywy obiekt: edytuj go w „Digitalizuj obraz…” (Obiekt › Obrys obrazu)");
    for info in crate::i18n::LANGUAGES.iter().filter(|l| !l.source.is_empty()) {
        let lang = crate::i18n::Lang::from_code(info.code).expect("a language");
        assert_ne!(crate::i18n::message(lang, said), said, "{}: translated", info.code);
    }
}

/// Convert's and Restore's refusals and what they passed over are said with their reasons worded
/// and counted, never as ids and codes; any other message is left as it is.
#[test]
fn passed_over_objects_are_said_with_their_reasons_in_words() {
    let refused = format!("{}: 7 (locked), 9 (locked), 12 (literal)", vectorcraft_engine::cmd::embroidery::CONVERT_REFUSED);
    assert_eq!(super::vocabulary::refusal(&refused), "nothing selected can be converted to manual stitches: locked (2), stitches from a file (1)");
    let refused = format!("{}: 4 (outOfRange)", vectorcraft_engine::cmd::embroidery::RESTORE_REFUSED);
    assert_eq!(super::vocabulary::refusal(&refused), "nothing selected can be restored: would lie outside the document (1)");
    assert_eq!(super::vocabulary::refusal("something else: 3 (locked)"), "something else: 3 (locked)");
    let reply = json!({"convertedCount": 1, "skippedCount": 2, "skipped": [{"id": 3, "reason": "locked"}, {"id": 4, "reason": "notSewn"}]});
    assert_eq!(
        crate::panels::embroidery::object::converted(&reply),
        "1 object converted to manual stitches: Restore Object brings it back · 2 objects passed over: locked (1), not sewn (1)"
    );
}

/// Export As writing another format over an opened HUS, a format VectorCraft reads but doesn't
/// write, asks in words of its own, never as what opening left out (it left nothing out), and
/// shows the note in the interface's language; nothing is written while the question waits.
#[test]
fn replacing_an_opened_hus_asks_in_words_of_its_own() {
    use vectorcraft_testkit::machine_files::{Lzh, hus};
    let d = std::env::temp_dir().join(format!("vc-ui-hus-over-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let records: Vec<(u8, i8, i8)> = (0..20).map(|i| (0x80, 10, if i % 2 == 0 { 20 } else { -20 })).chain([(0x90, 0, 0)]).collect();
    let bytes = hus(&records, &[3], b"askfirst", &Lzh::default());
    let path = d.join("design.hus");
    std::fs::write(&path, &bytes).unwrap();
    let path = path.to_string_lossy().to_string();
    let services = Services {
        read: Some(Box::new(|p: &str| std::fs::read(p).map_err(|e| e.to_string()))),
        write: Some(Box::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = VectorcraftApp::new(Session::new(), services);
    crate::io::open_path(&mut app, &path).unwrap();
    let note = vectorcraft_engine::EMBROIDERY_NOT_WRITTEN_NOTE;
    let polish = crate::i18n::Lang::from_code("pl").expect("Polish");
    for lang in [crate::i18n::Lang::EN, polish] {
        crate::i18n::set_current(lang);
        let r = app.run("file.exportAs", json!({"path": path, "format": "jef"})).unwrap();
        assert_eq!(r["pending"], crate::embroidery::replace_opened::KIND, "{}: {r}", lang.code());
        let detail = app.ui.dialog.as_ref().unwrap().str("detail");
        let shown = format!("“{}”", crate::i18n::message(lang, note));
        let frame = crate::et!(
            "VectorCraft can't write this file again as it is ({what}), so replacing it loses it for good. Save under another name to keep it."
        );
        assert_eq!(detail, crate::i18n::fmt(frame, &[("what", &shown)]), "{}", lang.code());
        assert!(!detail.contains("can't read yet"), "{detail}");
        assert_eq!(detail.contains(note), lang == crate::i18n::Lang::EN, "{}: the note in the language: {detail}", lang.code());
        // Cancelled, as the person does: a question whose dialog is dropped otherwise waits its turn.
        crate::dialogs::cancel(&mut app);
    }
    crate::i18n::set_current(crate::i18n::Lang::EN);
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing is written before OK");
    std::fs::remove_dir_all(d).ok();
}

/// The question's answer runs inside the folders of the request that asked it, but never in place of
/// a confined request's own: run while an agent's confined request acts, the person's question keeps
/// that request's folders.
#[test]
fn the_questions_folders_never_replace_a_confined_requests_own() {
    let d = std::env::temp_dir().join(format!("vc-ui-scope-kept-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let roots = vectorcraft_engine::file_access::AutomationRoots::new(&[&d], &[&d]).unwrap();
    let persons = vectorcraft_engine::file_access::ScopeHandle::capture();
    let kept = vectorcraft_engine::file_access::confine(roots.as_ref(), || {
        super::replace_opened::in_its_scope(&persons, vectorcraft_engine::file_access::current)
    });
    assert!(kept.is_some(), "the confined request's folders stay");
    std::fs::remove_dir_all(d).ok();
}
