//! Headless UI tests on GPUI's test platform: no display is needed.

use std::path::{Path, PathBuf};

use adoc_core::SourceRange;
use adoc_engine::{commands::ids, CommandArgs, Engine, EngineEvent, Settings, TabItem};
use gpui::{px, size, AppContext as _, Entity, TestAppContext, VisualTestContext, WindowHandle};
use gpui_component::Root;

use crate::{app::AppState, editor::SourceEditorView, workspace_view::WorkspaceView};

fn fixture(name: &str) -> PathBuf {
    adoc_index::normalize_path(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
    )
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        // Dialogs and sheets then open at rest, rather than moving on the wall clock while a
        // test clicks them.
        cx.set_reduce_motion(true);
        crate::editor::language::register();
    });
}

fn app_with(engine: Engine, cx: &mut TestAppContext) -> Entity<AppState> {
    cx.update(|cx| crate::editor::bindings::bind(&engine, cx));
    cx.new(|cx| AppState::new(engine, cx))
}

fn widget_text(editor: &Entity<SourceEditorView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| editor.read(cx).widget_text(cx))
}

fn document_text(app: &Entity<AppState>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .text
            .to_string()
    })
}

fn editor_window(
    app: &Entity<AppState>,
    document: adoc_engine::DocumentId,
    cx: &mut TestAppContext,
) -> (Entity<SourceEditorView>, WindowHandle<Root>) {
    let mut editor = None;
    let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
        let view = cx.new(|cx| SourceEditorView::new(app.clone(), document, false, window, cx));
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    (editor.unwrap(), window)
}

#[gpui::test]
fn typing_reaches_the_engine_and_undo_goes_through_it(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("page.adoc");
    std::fs::write(&path, "= Page\n").unwrap();
    let mut engine = Engine::new(Settings::default());
    let document = engine.open(&path).unwrap();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(7, 7), window, cx);
        });
    });
    // Separate keystrokes, as a user types them.
    cx.simulate_keystrokes("h e l l o");
    cx.run_until_parked();
    assert_eq!(document_text(&app, &mut cx), "= Page\nhello");
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.undo_stack(document).unwrap().len()),
        1,
        "single characters typed in a run coalesce into one undo entry"
    );
    assert!(cx.update(|_, cx| app.read(cx).engine.document(document).unwrap().dirty));

    // Undo is the engine's: the typing run coalesces into one entry.
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(document_text(&app, &mut cx), "= Page\n");
    assert_eq!(widget_text(&editor, &mut cx), "= Page\n");
}

/// A typed character reaches the engine as the widget's own edit, with no diff of the two
/// texts, and the engine's echo of it is not applied back: nothing per keystroke is the whole
/// page.
#[gpui::test]
fn typing_forwards_the_exact_edit_without_diffing(cx: &mut TestAppContext) {
    use adoc_core::probe::{self, Probe};
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("page.adoc");
    std::fs::write(&path, "= Page\n").unwrap();
    let mut engine = Engine::new(Settings::default());
    let document = engine.open(&path).unwrap();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(7, 7), window, cx)
        });
    });
    cx.run_until_parked();
    probe::reset();
    for character in "typing some prose here"
        .split("")
        .filter(|c| !c.is_empty())
        .take(20)
    {
        let key = if character == " " { "space" } else { character };
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
    }
    assert_eq!(document_text(&app, &mut cx), "= Page\ntyping some prose he");
    assert_eq!(probe::count(Probe::Diff), 0);
    assert_eq!(probe::count(Probe::Reconcile), 0);

    // An edit made elsewhere is still applied to the widget.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id: document,
                    range: SourceRange::new(0, 0),
                    text: "// note\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        widget_text(&editor, &mut cx),
        "// note\n= Page\ntyping some prose he"
    );
    assert_eq!(probe::count(Probe::Reconcile), 1);
}

/// An edit the engine already has is never applied to it twice: neither the widget's echo of
/// an engine edit applied back to it, nor a keystroke the completion provider brought the
/// engine up to date with before its edit event arrived.
#[gpui::test]
fn typing_after_an_engine_edit_and_a_completion_keeps_one_text(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("page.adoc");
    std::fs::write(&path, "= Page\n").unwrap();
    let mut engine = Engine::new(Settings::default());
    let document = engine.open(&path).unwrap();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(7, 7), window, cx)
        });
    });
    cx.run_until_parked();
    let typed = |keys: &str, cx: &mut VisualTestContext| {
        for key in keys.split(' ') {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        }
    };
    typed("a b", &mut cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id: document,
                    range: SourceRange::new(0, 0),
                    text: "// note\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    cx.run_until_parked();
    // `<<` asks the engine for anchors, bringing it up to date first.
    typed("space < < c", &mut cx);
    let expected = "// note\n= Page\nab <<c";
    assert_eq!(widget_text(&editor, &mut cx), expected);
    assert_eq!(document_text(&app, &mut cx), expected);
}

#[gpui::test]
fn engine_edits_reach_the_widget(cx: &mut TestAppContext) {
    init(cx);
    let mut engine = Engine::new(Settings::default());
    let document = engine.open_untitled();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id: document,
                    range: SourceRange::new(0, 0),
                    text: "== From the engine\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    cx.run_until_parked();
    assert_eq!(widget_text(&editor, &mut cx), "== From the engine\n");
}

#[gpui::test]
fn following_a_link_opens_a_tab_and_records_history(cx: &mut TestAppContext) {
    init(cx);
    let root = fixture("antora-multi-component");
    let page = root.join("alpha/modules/ROOT/pages/index.adoc");
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(60)));
    let app = app_with(engine, cx);

    let mut workspace = None;
    let window = cx.open_window(size(px(1200.), px(800.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::new(app.clone(), None, vec![page.clone()], window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 1);

    let (document, offset) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.active().unwrap();
        let text = &engine.document(id).unwrap().parsed().text;
        (id, text.find("xref:beta::index.adoc").unwrap() + 6)
    });
    cx.update(|window, cx| {
        crate::workspace_view::follow_link(app.clone(), document, offset, window, cx);
    });
    cx.run_until_parked();

    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 2);
    let active_path = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert!(active_path.ends_with("beta/modules/ROOT/pages/index.adoc"));
    assert!(cx.update(|_, cx| app.read(cx).engine.can_go_back()));
}

#[gpui::test]
fn a_second_window_mirrors_the_active_document(cx: &mut TestAppContext) {
    init(cx);
    let mut engine = Engine::new(Settings::default());
    let document = engine.open_untitled();
    let app = app_with(engine, cx);
    let (_editor, main_window) = editor_window(&app, document, cx);

    let mut mirror = None;
    let mirror_window = cx.open_window(size(px(600.), px(400.)), |window, cx| {
        let view = cx.new(|cx| crate::mirror_view::MirrorView::new(app.clone(), window, cx));
        mirror = Some(view.clone());
        Root::new(view, window, cx)
    });
    let mirror = mirror.unwrap();
    let mut main = VisualTestContext::from_window(main_window.into(), cx);
    main.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id: document,
                    range: SourceRange::new(0, 0),
                    text: "Shared text\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    main.run_until_parked();

    let mut second = VisualTestContext::from_window(mirror_window.into(), cx);
    let mirrored = second.update(|_, cx| {
        mirror
            .read(cx)
            .editor()
            .map(|editor| editor.read(cx).widget_text(cx))
    });
    assert_eq!(mirrored.as_deref(), Some("Shared text\n"));
}

#[gpui::test]
fn the_search_panel_shows_workspace_results(cx: &mut TestAppContext) {
    init(cx);
    let root = fixture("antora-multi-component");
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);

    let mut search = None;
    let window = cx.open_window(size(px(800.), px(400.)), |window, cx| {
        let view = cx.new(|cx| {
            crate::search_view::SearchView::new(
                app.clone(),
                gpui::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        search = Some(view.clone());
        Root::new(view, window, cx)
    });
    let search = search.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        search.update(cx, |search, cx| search.run_query("xref:", window, cx));
    });
    assert_eq!(
        search_results(&app, &search, &mut cx),
        Some(9),
        "every xref: in the fixture is found"
    );
}

/// Waits for the search panel's search to finish, pumping the engine, and gives the number of
/// results it lists.
fn search_results(
    app: &Entity<AppState>,
    search: &Entity<crate::search_view::SearchView>,
    cx: &mut VisualTestContext,
) -> Option<usize> {
    // Results arrive from a worker thread through the engine's event pump.
    let mut count = None;
    for _ in 0..400 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        cx.update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
        cx.run_until_parked();
        count = cx.update(|_, cx| search.read(cx).result_count());
        if count.is_some() {
            break;
        }
    }
    count
}

/// A search panel in a window of its own over a workspace of `files`, each a name and its
/// text.
fn search_window(
    files: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<AppState>,
    Entity<crate::search_view::SearchView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(directory.path().join(name), text).unwrap();
    }
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let mut search = None;
    let window = cx.open_window(size(px(800.), px(400.)), |window, cx| {
        let view = cx.new(|cx| {
            crate::search_view::SearchView::new(
                app.clone(),
                gpui::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        search = Some(view.clone());
        Root::new(view, window, cx)
    });
    let cx = VisualTestContext::from_window(window.into(), cx);
    (directory, app, search.unwrap(), cx)
}

/// Every result is listed, however many there are: the list draws only the rows in view, and
/// the last can be scrolled to.
#[gpui::test]
fn the_search_panel_lists_every_result(cx: &mut TestAppContext) {
    let page = format!("= Page\n\n{}", "A needle here.\n\n".repeat(700));
    let (_directory, app, search, mut cx) = search_window(&[("page.adoc", &page)], cx);
    cx.update(|window, cx| {
        search.update(cx, |search, cx| search.run_query("needle", window, cx));
    });
    assert_eq!(search_results(&app, &search, &mut cx), Some(700));
    assert!(cx.debug_bounds("search-result-0").is_some());
    assert!(
        cx.debug_bounds("search-result-699").is_none(),
        "rows out of view are not drawn"
    );
    cx.update(|_, cx| search.update(cx, |search, cx| search.reveal_result(699, cx)));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("search-result-699").is_some(),
        "the last result can be reached"
    );
}

/// Changing an option while results are shown searches again with it.
#[gpui::test]
fn changing_a_search_option_searches_again(cx: &mut TestAppContext) {
    let (_directory, app, search, mut cx) = search_window(
        &[
            ("page.adoc", "= Page\n\nalpha Alpha ALPHA\n"),
            ("notes.txt", "alpha\n"),
        ],
        cx,
    );
    cx.update(|window, cx| {
        search.update(cx, |search, cx| search.run_query("alpha", window, cx));
    });
    assert_eq!(search_results(&app, &search, &mut cx), Some(3));
    click("search-case", &mut cx);
    assert_eq!(
        search_results(&app, &search, &mut cx),
        Some(1),
        "a case-sensitive search finds only `alpha`"
    );
    click("search-case", &mut cx);
    assert_eq!(search_results(&app, &search, &mut cx), Some(3));
    click("search-all-files", &mut cx);
    assert_eq!(
        search_results(&app, &search, &mut cx),
        Some(4),
        "searching all text files reaches `notes.txt`"
    );
}

/// After a result is replaced the results are found again, so a second result of the same page
/// is replaced where it now is.
#[gpui::test]
fn two_single_replaces_in_one_page_both_change_it(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    std::fs::write(&path, "= Page\n\nalpha alpha alpha\n").unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();
    let search = cx.update(|_, cx| workspace.read(cx).search_view_for_test().clone());
    cx.update(|window, cx| {
        search.update(cx, |search, cx| {
            search.set_replacement_for_test("omega-long", window, cx);
            search.run_query("alpha", window, cx);
        });
    });
    assert_eq!(search_results(&app, &search, &mut cx), Some(3));

    let replace = |index: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            search.update(cx, |search, cx| search.replace_result(index, window, cx));
        });
        cx.run_until_parked();
        assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    replace(0, &mut cx);
    assert_eq!(
        search_results(&app, &search, &mut cx),
        Some(2),
        "the replaced result is no longer listed"
    );
    replace(1, &mut cx);
    let text = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.document_for_path(&path).unwrap();
        engine.document(id).unwrap().text.to_string()
    });
    assert_eq!(text, "= Page\n\nomega-long alpha omega-long\n");
}

/// A result's Replace acts on the search that found it, not on whatever the query box holds
/// since.
#[gpui::test]
fn a_result_is_replaced_as_the_search_that_found_it(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    std::fs::write(&path, "= Page\n\nalpha beta\n").unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();
    let search = cx.update(|_, cx| workspace.read(cx).search_view_for_test().clone());
    cx.update(|window, cx| {
        search.update(cx, |search, cx| {
            search.set_replacement_for_test("omega", window, cx);
            search.run_query("alpha", window, cx);
        });
    });
    assert_eq!(search_results(&app, &search, &mut cx), Some(1));
    // The query is edited, but not searched for.
    cx.update(|window, cx| {
        search.update(cx, |search, cx| {
            search.type_query("beta", window, cx);
            search.replace_result(0, window, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        cx.update(gpui_component::WindowExt::has_active_dialog),
        "the replace is previewed"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let text = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.document_for_path(&path).unwrap();
        engine.document(id).unwrap().text.to_string()
    });
    assert_eq!(text, "= Page\n\nomega beta\n");
}

/// Opening and closing pages, in source and visual mode and with unsaved edits, and detaching
/// and docking the preview, leaves the window holding nothing for views that are gone.
#[gpui::test]
fn closed_views_leave_nothing_behind_in_the_window(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();
    let before = cx.update(|_, cx| workspace.read(cx).kept_for_test());
    let invoke = |command, args: CommandArgs, cx: &mut VisualTestContext| {
        let outcome =
            cx.update(|_, cx| app.update(cx, |app, cx| app.invoke(command, args, cx).unwrap()));
        cx.run_until_parked();
        outcome
    };
    for n in 0..3 {
        let page = directory.path().join(format!("page-{n}.adoc"));
        std::fs::write(&page, "= Page\n\nText.\n").unwrap();
        let adoc_engine::CommandOutcome::Opened(id) =
            invoke(ids::DOCUMENT_OPEN, CommandArgs::Path(page), &mut cx)
        else {
            panic!("the page opens");
        };
        invoke(ids::VIEW_SHOW_VISUAL, CommandArgs::Document(id), &mut cx);
        assert!(cx.update(|_, cx| workspace.read(cx).visual_for_test(id).is_some()));
        let edit = CommandArgs::Text {
            id,
            range: SourceRange::new(0, 0),
            text: "x".to_owned(),
        };
        invoke(ids::EDIT_REPLACE_RANGE, edit, &mut cx);
        invoke(ids::VIEW_DETACH_PREVIEW, CommandArgs::None, &mut cx);
        assert!(cx.update(|_, cx| workspace.read(cx).detached_preview().is_some()));
        invoke(ids::VIEW_DETACH_PREVIEW, CommandArgs::None, &mut cx);
        invoke(ids::DOCUMENT_CLOSE, CommandArgs::Document(id), &mut cx);
    }
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).kept_for_test()),
        before
    );
}

/// IME composition reaches the editor through GPUI's input handler: marked (provisional) text is
/// replaced as the user composes, then committed. The engine must end up with exactly the
/// committed text, with nothing of the provisional stages left behind.
#[gpui::test]
fn ime_composition_commits_the_composed_text(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    init(cx);
    let mut engine = Engine::new(Settings::default());
    let document = engine.open_untitled();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let state = cx.update(|_, cx| editor.read(cx).state_for_test().clone());

    cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            state.replace_text_in_range(None, "= Title\n", window, cx);
            for stage in ["に", "にほ", "にほん", "日本"] {
                let marked = state.marked_text_range(window, cx);
                state.replace_and_mark_text_in_range(marked, stage, None, window, cx);
            }
        });
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|window, cx| state.update(cx, |state, cx| state.marked_text_range(window, cx))),
        Some(8..10),
        "the composition is still provisional"
    );

    cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            let marked = state.marked_text_range(window, cx);
            state.replace_text_in_range(marked, "日本", window, cx);
        });
    });
    cx.run_until_parked();

    assert_eq!(document_text(&app, &mut cx), "= Title\n日本");
    assert_eq!(widget_text(&editor, &mut cx), "= Title\n日本");
    assert!(cx
        .update(|window, cx| state.update(cx, |state, cx| state.marked_text_range(window, cx)))
        .is_none());
    assert!(cx.update(|_, cx| app.read(cx).engine.document(document).unwrap().dirty));
}

/// Drains the engine until `done` holds: preview rendering runs on worker threads. The
/// deadline is generous because a book's PDF export, alone under a second, can take several
/// times as long while the other tests run alongside it.
fn drain_until(
    app: &Entity<AppState>,
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        cx.update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
        cx.run_until_parked();
        if done(cx) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

fn workspace_window(
    app: &Entity<AppState>,
    files: Vec<PathBuf>,
    cx: &mut TestAppContext,
) -> (Entity<WorkspaceView>, VisualTestContext) {
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| WorkspaceView::new(app.clone(), None, files.clone(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let cx = VisualTestContext::from_window(window.into(), cx);
    (workspace.unwrap(), cx)
}

fn shown_paragraphs(workspace: &Entity<WorkspaceView>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let preview = workspace.read(cx).preview().read(cx);
        let Some(shown) = preview.shown() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut stack: Vec<&adoc_render::ViewBlock> = shown.view.blocks.iter().rev().collect();
        while let Some(block) = stack.pop() {
            if let adoc_render::ViewKind::Paragraph(content) = &block.kind {
                out.push(adoc_render::ViewInline::plain_text(content));
            }
            stack.extend(block.child_refs().into_iter().rev());
        }
        out
    })
}

#[gpui::test]
fn preview_renders_the_active_document(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.adoc");
    let second = directory.path().join("second.adoc");
    std::fs::write(
        &first,
        "= First\n\nThe first page.\n\n[source,rust]\n----\nfn main() {}\n----\n",
    )
    .unwrap();
    std::fs::write(&second, "= Second\n\nThe second page.\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![first.clone()], cx);

    cx.simulate_keystrokes("secondary-k v");
    assert!(cx.update(|_, cx| app.read(cx).engine.preview_layout().visible));
    assert!(drain_until(&app, &mut cx, |cx| {
        !shown_paragraphs(&workspace, cx).is_empty()
    }));
    assert_eq!(shown_paragraphs(&workspace, &mut cx), ["The first page."]);

    // The preview follows the active document.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(
                &second,
                SourceRange::default(),
                adoc_engine::OpenDisposition::Preview,
                window,
                cx,
            );
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        shown_paragraphs(&workspace, cx) == ["The second page."]
    }));

    // Typing re-renders it once the edits settle.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(14, 20),
                    text: "edited".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        shown_paragraphs(&workspace, cx) == ["The edited page."]
    }));

    // Hidden again, it renders nothing.
    cx.simulate_keystrokes("secondary-k v");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| workspace.read(cx).preview().read(cx).shown().is_none()));
}

#[gpui::test]
fn preview_draws_block_stem_as_an_image(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Maths\n\n[stem]\n++++\nsqrt(4) = 2\n++++\n").unwrap();
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);

    cx.simulate_keystrokes("secondary-k v");
    let rendered = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let preview = workspace.read(cx).preview().read(cx);
            preview.shown().is_some_and(|shown| {
                shown.view.blocks.iter().any(|block| {
                    matches!(
                        &block.kind,
                        adoc_render::ViewKind::Stem {
                            rendered: adoc_render::DiagramView::Svg(_),
                            ..
                        }
                    )
                })
            })
        })
    };
    assert!(drain_until(&app, &mut cx, rendered), "the formula renders");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("stem-image").is_some());
}

#[gpui::test]
fn preview_draws_inline_stem_in_the_line(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(
        &page,
        "= Maths\n:stem:\n\nThe root stem:[sqrt(4) = 2] here.\n\nThe root sqrt4=2 here.\n",
    )
    .unwrap();
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);

    cx.simulate_keystrokes("secondary-k v");
    let rendered = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let preview = workspace.read(cx).preview().read(cx);
            preview.shown().is_some_and(|shown| {
                shown.view.blocks.iter().any(|block| match &block.kind {
                    adoc_render::ViewKind::Paragraph(content) => content.iter().any(|inline| {
                        matches!(
                            inline,
                            adoc_render::ViewInline::Stem {
                                rendered: Some(_),
                                ..
                            }
                        )
                    }),
                    _ => false,
                })
            })
        })
    };
    assert!(drain_until(&app, &mut cx, rendered), "the formula renders");
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let image = cx
        .debug_bounds("stem-inline")
        .expect("the formula is drawn in the line");
    let (with_formula, with_text) = cx.update(|_, cx| {
        let preview = workspace.read(cx).preview().read(cx);
        (preview.extent(&[0]).unwrap(), preview.extent(&[1]).unwrap())
    });
    let height = |extent: crate::preview::sync::Extent| extent.bottom - extent.top;
    assert!(
        (height(with_formula) - height(with_text)).abs() <= px(2.),
        "{with_formula:?} against {with_text:?}"
    );
    assert!(image.size.width > px(0.) && image.size.height > px(0.));
    // The image lies across the paragraph's line, not beside or below it.
    let paragraph_top = cx.update(|_, cx| {
        workspace
            .read(cx)
            .preview()
            .read(cx)
            .block_position(&[0])
            .unwrap()
    });
    let top = image.origin.y - paragraph_top.y;
    assert!(
        top > px(-8.) && top < height(with_formula),
        "image at {top:?} in a paragraph {:?} tall",
        height(with_formula)
    );

    // Its gap is measured once, not again each frame.
    use adoc_core::probe::{self, Probe};
    probe::reset();
    for _ in 0..10 {
        cx.update(|window, cx| {
            let preview = workspace.read(cx).preview().clone();
            preview.update(cx, |_, cx| cx.notify());
            window.draw(cx).clear(cx);
        });
    }
    assert_eq!(probe::count(Probe::MeasureFormula), 0);
}

/// An app whose settings live in `directory` and whose releases feed names `tag`, counting
/// the times it is read.
fn app_with_feed(
    directory: &std::path::Path,
    tag: &'static str,
    reads: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
    cx: &mut TestAppContext,
) -> Entity<AppState> {
    let file = directory.join("settings.toml");
    if !file.exists() {
        std::fs::write(&file, "").unwrap();
    }
    let settings = Settings::load(Some(&file), None).unwrap();
    let app = app_with(Engine::new(settings), cx);
    let reads = reads.clone();
    cx.update(|cx| {
        app.update(cx, |app, _| {
            app.fetch = std::sync::Arc::new(move |url| {
                assert_eq!(url, adoc_engine::updates::FEED);
                reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(format!(
                    r#"{{"tag_name": "{tag}", "html_url": "https://example.org/{tag}"}}"#
                ))
            });
        });
    });
    app
}

#[gpui::test]
fn update_notice_is_shown_once(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let notices = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };

    let app = app_with_feed(directory.path(), "v99.0.0", &reads, cx);
    let (_, mut cx_first) = workspace_window(&app, Vec::new(), cx);
    cx_first.run_until_parked();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(notices(&mut cx_first), 1, "the newer release is announced");

    // Started again: no check is due for a day, so nothing is read or shown.
    let again = app_with_feed(directory.path(), "v99.0.0", &reads, cx);
    // A page is open, so the window has focus for the action.
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let (_, mut cx_second) = workspace_window(&again, vec![page], cx);
    cx_second.run_until_parked();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(notices(&mut cx_second), 0);

    // Asked for, the check runs and shows the release again.
    cx_second.dispatch_action(crate::editor::bindings::CheckForUpdates);
    cx_second.run_until_parked();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(notices(&mut cx_second), 1);
}

#[gpui::test]
fn asking_when_up_to_date_says_so(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("settings.toml"),
        "[updates]\ncheck = false\n",
    )
    .unwrap();
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let app = app_with_feed(directory.path(), "v0.0.1", &reads, cx);
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let (_, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    assert_eq!(
        reads.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "switched off"
    );
    cx.dispatch_action(crate::editor::bindings::CheckForUpdates);
    cx.run_until_parked();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len()),
        1
    );
}

fn detached_paragraphs(
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| {
        let Some(preview) = workspace.read(cx).detached_preview() else {
            return Vec::new();
        };
        let Some(shown) = preview.read(cx).shown() else {
            return Vec::new();
        };
        shown
            .view
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                adoc_render::ViewKind::Paragraph(content) => {
                    Some(adoc_render::ViewInline::plain_text(content))
                }
                _ => None,
            })
            .collect()
    })
}

#[gpui::test]
fn detached_preview_follows_edits(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n\nBefore.\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);

    let invoke = |command, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.invoke(command, CommandArgs::None, cx).unwrap()
            });
        });
        cx.run_until_parked();
    };
    invoke(ids::VIEW_DETACH_PREVIEW, &mut cx);
    let layout = cx.update(|_, cx| app.read(cx).engine.preview_layout());
    assert!(layout.visible && layout.detached);
    assert!(cx.update(|_, cx| workspace.read(cx).detached_preview().is_some()));
    assert!(drain_until(&app, &mut cx, |cx| {
        detached_paragraphs(&workspace, cx) == ["Before."]
    }));

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(8, 14),
                    text: "After".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        detached_paragraphs(&workspace, cx) == ["After."]
    }));

    // Docking again closes the window and shows the preview beside the editor.
    invoke(ids::VIEW_DETACH_PREVIEW, &mut cx);
    assert!(cx.update(|_, cx| workspace.read(cx).detached_preview().is_none()));
    assert!(!cx.update(|_, cx| app.read(cx).engine.preview_layout().detached));
    assert!(drain_until(&app, &mut cx, |cx| {
        shown_paragraphs(&workspace, cx) == ["After."]
    }));
}

/// Opens `files` in a workspace window with the docked preview showing and rendered.
fn previewing(
    files: Vec<PathBuf>,
    cx: &mut TestAppContext,
) -> (Entity<AppState>, Entity<WorkspaceView>, VisualTestContext) {
    init(cx);
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, files, cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::VIEW_TOGGLE_PREVIEW, CommandArgs::None, cx)
                .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| workspace.read(cx).preview().read(cx).extent(&[0]).is_some())
    }));
    (app, workspace, cx)
}

/// The trail and span of the innermost preview block at `needle` in `path`.
fn block_for(
    workspace: &Entity<WorkspaceView>,
    path: &std::path::Path,
    text: &str,
    needle: &str,
    cx: &mut VisualTestContext,
) -> (Vec<usize>, adoc_render::SourceSpan) {
    let offset = text.find(needle).unwrap();
    cx.update(|_, cx| {
        let preview = workspace.read(cx).preview().read(cx);
        let view = &preview.shown().unwrap().view;
        let trail = adoc_render::BlockIndex::new(view)
            .block_at(path, offset)
            .unwrap()
            .to_vec();
        let span = adoc_render::block_by_trail(view, &trail)
            .unwrap()
            .span
            .clone();
        (trail, span)
    })
}

fn caret(workspace: &Entity<WorkspaceView>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_editor_for_test()
            .unwrap()
            .read(cx)
            .cursor(cx)
    })
}

fn click_block(workspace: &Entity<WorkspaceView>, trail: &[usize], cx: &mut VisualTestContext) {
    let position = cx
        .update(|_, cx| workspace.read(cx).preview().read(cx).block_position(trail))
        .expect("the block is laid out");
    cx.simulate_click(position, gpui::Modifiers::none());
    // A second click, which would select a word, has not come.
    cx.executor()
        .advance_clock(crate::preview::select::DOUBLE_CLICK);
    cx.run_until_parked();
}

#[gpui::test]
fn clicking_a_block_moves_the_caret(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let text = "= Page\n\nFirst paragraph.\n\n* An item\n* Another item\n\nLast paragraph.\n";
    std::fs::write(&page, text).unwrap();
    let (_app, workspace, mut cx) = previewing(vec![page.clone()], cx);
    assert_eq!(caret(&workspace, &mut cx), 0);

    let (trail, span) = block_for(&workspace, &page, text, "Last paragraph", &mut cx);
    click_block(&workspace, &trail, &mut cx);
    assert_eq!(caret(&workspace, &mut cx), span.range.start);
    assert_eq!(span.range.start, text.find("Last paragraph").unwrap());

    let (trail, span) = block_for(&workspace, &page, text, "First paragraph", &mut cx);
    click_block(&workspace, &trail, &mut cx);
    assert_eq!(caret(&workspace, &mut cx), span.range.start);
}

#[gpui::test]
fn clicking_partial_content_opens_the_partial(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let partial = adoc_index::normalize_path(&directory.path().join("partials/note.adoc"));
    std::fs::create_dir_all(partial.parent().unwrap()).unwrap();
    let page_text = "= Page\n\nOn the page.\n\ninclude::partials/note.adoc[]\n";
    let partial_text = "// A partial.\n\nFrom the partial.\n";
    std::fs::write(&page, page_text).unwrap();
    std::fs::write(&partial, partial_text).unwrap();
    let (app, workspace, mut cx) = previewing(vec![page.clone()], cx);
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 1);

    let (trail, span) = block_for(
        &workspace,
        &partial,
        partial_text,
        "From the partial",
        &mut cx,
    );
    assert_eq!(span.path, partial);
    click_block(&workspace, &trail, &mut cx);

    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 2);
    let active = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert_eq!(active, partial);
    assert_eq!(
        caret(&workspace, &mut cx),
        partial_text.find("From the partial").unwrap()
    );
}

#[gpui::test]
fn clicking_a_link_in_the_preview_navigates(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let other = adoc_index::normalize_path(&directory.path().join("other.adoc"));
    let text = "= Page\n\nxref:other.adoc[Other page]\n";
    std::fs::write(&page, text).unwrap();
    std::fs::write(&other, "= Other\n\nThe other page.\n").unwrap();
    let (app, workspace, mut cx) = previewing(vec![page.clone()], cx);

    // The paragraph is only the link, so its first character is link text.
    let (trail, _) = block_for(&workspace, &page, text, "xref:other", &mut cx);
    click_block(&workspace, &trail, &mut cx);

    // The block under the link must not take the click back to the page's own source.
    let active = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert_eq!(active, other);
}

/// A page of `count` one-line paragraphs, previewed.
fn previewing_paragraphs(
    count: usize,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    String,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("long.adoc"));
    let mut text = String::from("= Long\n");
    for number in 1..=count {
        text.push_str(&format!("\nParagraph {number}.\n"));
    }
    std::fs::write(&page, &text).unwrap();
    let (app, workspace, cx) = previewing(vec![page.clone()], cx);
    (directory, page, text, app, workspace, cx)
}

/// Draws a frame of the preview, rendering it again.
fn draw_preview(workspace: &Entity<WorkspaceView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let preview = workspace.read(cx).preview().clone();
        preview.update(cx, |_, cx| cx.notify());
        window.draw(cx).clear(cx);
    });
}

/// How much taller a code block of one very wide line is drawn than one of a short line, in
/// the view `keys` opens, with its frame found by `selector`.
fn wide_code_height_ratio(
    fence: &str,
    selector: &'static str,
    keys: &str,
    cx: &mut TestAppContext,
) -> f32 {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let measure = |line: &str, cx: &mut TestAppContext| {
        let page = directory.path().join("page.adoc");
        std::fs::write(
            &page,
            format!("= Page\n\n[source,sql]\n{fence}\n{line}\n{fence}\n"),
        )
        .unwrap();
        let app = app_with(Engine::new(Settings::default()), cx);
        let (_, mut cx) = workspace_window(&app, vec![page], cx);
        cx.simulate_keystrokes(keys);
        settle_engine(&app, &mut cx);
        assert!(
            drain_until(&app, &mut cx, |cx| {
                cx.update(|window, cx| window.draw(cx).clear(cx));
                cx.debug_bounds(selector).is_some()
            }),
            "the code block is drawn"
        );
        cx.debug_bounds(selector).unwrap().size.height
    };
    let short = measure("-- short", cx);
    let wide = measure(&format!("-- {}", "=".repeat(400)), cx);
    wide / short
}

#[gpui::test]
fn a_wide_line_of_code_stays_in_the_preview_s_frame(cx: &mut TestAppContext) {
    let ratio = wide_code_height_ratio("----", "code-frame", "secondary-k v", cx);
    assert!(ratio > 1.5, "the frame grew by only {ratio}");
}

#[gpui::test]
fn a_wide_line_of_code_stays_in_the_visual_editor_s_frame(cx: &mut TestAppContext) {
    let ratio = wide_code_height_ratio("----", "visual-code-frame", "secondary-k w", cx);
    assert!(ratio > 1.5, "the frame grew by only {ratio}");
}

#[gpui::test]
fn a_wide_line_of_read_only_code_stays_in_the_visual_editor_s_frame(cx: &mut TestAppContext) {
    // A fenced block is kept as source, and the visual editor draws it as the preview does.
    let ratio = wide_code_height_ratio("```", "code-frame", "secondary-k w", cx);
    assert!(ratio > 1.5, "the frame grew by only {ratio}");
}

#[gpui::test]
fn preview_lays_out_only_visible_blocks(cx: &mut TestAppContext) {
    let (_directory, _, _, _, workspace, mut cx) = previewing_paragraphs(2_000, cx);
    draw_preview(&workspace, &mut cx);
    let laid_out = cx.update(|_, cx| workspace.read(cx).preview().read(cx).laid_out());
    assert!(laid_out > 0, "the first blocks are laid out");
    assert!(laid_out <= 90, "{laid_out} blocks laid out");
}

#[gpui::test]
fn scroll_sync_reaches_a_block_not_laid_out(cx: &mut TestAppContext) {
    let (_directory, page, text, _, workspace, mut cx) = previewing_paragraphs(2_000, cx);
    let (trail, _) = block_for(&workspace, &page, &text, "Paragraph 1500.", &mut cx);
    let offset = text.find("Paragraph 1500.").unwrap();
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(offset, offset), window, cx);
        });
    });
    for _ in 0..4 {
        cx.run_until_parked();
        draw_preview(&workspace, &mut cx);
    }
    let (extent, top) = cx.update(|_, cx| {
        let preview = workspace.read(cx).preview().read(cx);
        (preview.extent(&trail), preview.scroll_top())
    });
    let extent = extent.expect("the block is laid out");
    assert!(
        (extent.top - top - px(8.)).abs() <= px(2.),
        "{extent:?} at {top:?}"
    );
}

#[gpui::test]
fn preview_lays_out_inline_text_once_per_block(cx: &mut TestAppContext) {
    use adoc_core::probe::{self, Probe};
    let (_directory, _, _, _, workspace, mut cx) = previewing_paragraphs(300, cx);
    probe::reset();
    for _ in 0..10 {
        draw_preview(&workspace, &mut cx);
    }
    let laid_out = probe::count(Probe::InlineLayout);
    assert!(laid_out <= 300, "inline text laid out {laid_out} times");
}

#[gpui::test]
fn typing_in_one_paragraph_does_not_rerender_the_preview(cx: &mut TestAppContext) {
    use crate::renders::{self, View};
    let (_directory, _, text, _, workspace, mut cx) = previewing_paragraphs(80, cx);
    let offset = text.find("Paragraph 40.").unwrap() + "Paragraph".len();
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(offset, offset), window, cx);
        });
    });
    cx.run_until_parked();
    renders::reset();
    for _ in 0..20 {
        cx.simulate_keystrokes("x");
        cx.run_until_parked();
    }
    let rendered = renders::count(View::Preview);
    assert!(rendered <= 2, "the preview rendered {rendered} times");
}

#[gpui::test]
fn reveal_source_is_logarithmic(cx: &mut TestAppContext) {
    use adoc_core::probe::{self, Probe};
    let (_directory, page, text, _, workspace, mut cx) = previewing_paragraphs(500, cx);
    let offsets: Vec<usize> = (1..=200)
        .map(|number| text.find(&format!("Paragraph {}.", number * 2)).unwrap())
        .collect();
    probe::reset();
    cx.update(|_, cx| {
        let preview = workspace.read(cx).preview().clone();
        for offset in offsets {
            preview.update(cx, |preview, cx| preview.reveal_source(&page, offset, cx));
        }
    });
    let walked = probe::count(Probe::ChildRefs);
    // 200 × log₂ 500.
    assert!(walked <= 1_800, "{walked} lists of children");
}

#[gpui::test]
fn moving_the_caret_to_the_title_scrolls_the_preview_to_the_top(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("long.adoc"));
    let mut text = String::from("= Long\n:description: A long page.\n");
    for number in 1..=80 {
        text.push_str(&format!("\nParagraph {number}.\n"));
    }
    std::fs::write(&page, &text).unwrap();
    let (_app, workspace, mut cx) = previewing(vec![page.clone()], cx);
    let preview = cx.update(|_, cx| workspace.read(cx).preview().clone());
    let reveal = |offset: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
            editor.update(cx, |editor, cx| {
                editor.reveal(SourceRange::new(offset, offset), window, cx);
            });
        });
        cx.run_until_parked();
    };

    reveal(text.find("Paragraph 60.").unwrap(), &mut cx);
    assert!(cx.update(|_, cx| preview.read(cx).scroll_top()) > gpui::px(0.));

    // The title and header are not blocks, so no block contains the caret there.
    reveal(text.find("Long").unwrap(), &mut cx);
    assert_eq!(
        cx.update(|_, cx| preview.read(cx).scroll_top()),
        gpui::px(0.)
    );
}

/// Answers the export's save dialog with `output` and returns how the export finished.
fn finish_export(
    app: &Entity<AppState>,
    events: &std::sync::mpsc::Receiver<adoc_engine::EngineEvent>,
    output: &Path,
    cx: &mut VisualTestContext,
) -> Result<adoc_engine::ExportSummary, String> {
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    let chosen = output.to_path_buf();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    let finished_event = |events: &std::sync::mpsc::Receiver<adoc_engine::EngineEvent>| {
        events.try_iter().find_map(|event| match event {
            adoc_engine::EngineEvent::ExportFinished { result, .. } => Some(result),
            _ => None,
        })
    };
    // The export started: it is running (the status bar shows "Exporting PDF…" while it is),
    // or a small page has already finished.
    let exporting = cx.update(|_, cx| app.read(cx).engine.is_exporting());
    let mut finished = if exporting {
        None
    } else {
        finished_event(events)
    };
    assert!(exporting || finished.is_some(), "no export started");
    assert!(drain_until(app, cx, |_| {
        finished = finished.take().or_else(|| {
            events.try_iter().find_map(|event| match event {
                adoc_engine::EngineEvent::ExportFinished { result, .. } => Some(result),
                _ => None,
            })
        });
        finished.is_some()
    }));
    finished.unwrap()
}

#[gpui::test]
fn export_command_writes_a_pdf(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n\nExported from the app.\n").unwrap();
    let output = directory.path().join("exported.pdf");
    let mut engine = Engine::new(Settings::default());
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);

    // The command asks where to write the PDF; the test answers the save dialog.
    cx.dispatch_action(crate::editor::bindings::ExportPagePdf);
    let result = finish_export(&app, &events, &output, &mut cx);
    assert!(std::fs::read(&output).unwrap().starts_with(b"%PDF-"));
    assert_eq!(
        crate::workspace_view::export_message(&output, &result),
        "Exported exported.pdf (1 pages)"
    );
}

#[gpui::test]
fn export_page_to_html_writes_the_page(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n\nExported from the app.\n").unwrap();
    let output = directory.path().join("exported.html");
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);

    // The command asks where to write the page, suggesting its name; the test answers.
    cx.dispatch_action(crate::editor::bindings::ExportPageHtml);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    let chosen = output.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    let mut finished = None;
    assert!(drain_until(&app, &mut cx, |_| {
        finished = finished.take().or_else(|| {
            events.try_iter().find_map(|event| match event {
                adoc_engine::EngineEvent::ExportFinished { result, .. } => Some(result),
                _ => None,
            })
        });
        finished.is_some()
    }));
    let result = finished.unwrap();
    let html = std::fs::read_to_string(&output).unwrap();
    assert!(html.contains("Exported from the app."), "{html}");
    assert_eq!(
        crate::workspace_view::export_message(&output, &result),
        "Exported exported.html"
    );
}

#[gpui::test]
fn export_component_exports_the_active_page_s_component_with_unsaved_edits(
    cx: &mut TestAppContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("book"));
    copy_dir(&fixture("pdf/book"), &root);
    let page = root.join("guide/modules/ROOT/pages/use.adoc");
    let mut settings = Settings::default();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        // The page's component is known once the workspace is indexed.
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));

    cx.dispatch_action(crate::editor::bindings::ExportComponentPdf);
    let saved = finish_export(&app, &events, &directory.path().join("saved.pdf"), &mut cx)
        .unwrap_or_else(|error| panic!("{error}"));
    // The page belongs to `guide`, which exports as a book, not as the page alone.
    assert!(saved.pages >= 8, "{} pages", saved.pages);

    // Unsaved paragraphs lengthen the book, and the file on disk is untouched.
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let id = app.engine.active().unwrap();
            let end = app.engine.document(id).unwrap().text.to_string().len();
            let text =
                "\nAn unsaved paragraph that is long enough to fill a line or two of the page.\n"
                    .repeat(150);
            app.engine
                .invoke(
                    ids::EDIT_INSERT_TEXT,
                    CommandArgs::Text {
                        id,
                        range: SourceRange::new(end, end),
                        text,
                    },
                )
                .unwrap();
        });
    });
    cx.dispatch_action(crate::editor::bindings::ExportComponentPdf);
    let edited = finish_export(&app, &events, &directory.path().join("edited.pdf"), &mut cx)
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(edited.pages > saved.pages, "{} pages", edited.pages);
    assert!(!std::fs::read_to_string(&page).unwrap().contains("unsaved"));
}

/// The Kindle export PRD, §12 test 18: Export Component to Kindle… offers the formats, writes
/// through the save dialog the book the engine writes in the one chosen, reports it, and opens
/// no preview of it.
#[gpui::test]
fn kindle_app_exports_through_engine(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("book"));
    copy_dir(&fixture("pdf/book"), &root);
    let page = root.join("guide/modules/ROOT/pages/use.adoc");
    let mut settings = Settings::default();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    let tabs = cx.update(|_, cx| app.read(cx).engine.tab_order().len());

    // The format picker, AZW3 first by default: choose KFX.
    cx.dispatch_action(crate::editor::bindings::ExportComponentKindle);
    cx.run_until_parked();
    cx.simulate_input("KFX");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let output = directory.path().join("guide.kfx");
    let summary =
        finish_export(&app, &events, &output, &mut cx).unwrap_or_else(|error| panic!("{error}"));
    let from_app = std::fs::read(&output).unwrap();
    assert!(from_app.starts_with(b"CONT"));
    assert!(summary.sources.len() >= 8, "{:?}", summary.sources);
    let message = crate::workspace_view::export_message(&output, &Ok(summary.clone()));
    assert!(
        message.starts_with(&format!(
            "Exported guide.kfx ({} AsciiDoc pages)",
            summary.pages
        )),
        "{message}"
    );
    assert_eq!(
        crate::workspace_view::export_message(&output, &Err("no space".to_owned())),
        "Kindle export failed: no space"
    );

    // What the engine writes for the same component, and no tab or preview opened for it.
    let from_engine = directory.path().join("engine.kfx");
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let (name, version) = ("guide".to_owned(), Some("1.0".to_owned()));
            app.engine
                .export_kindle_blocking(
                    adoc_engine::KindleExportArgs::new(
                        adoc_engine::ExportTarget::Component { name, version },
                        adoc_engine::KindleFormat::Kfx,
                        from_engine.clone(),
                    ),
                    std::time::Duration::from_secs(120),
                )
                .unwrap();
        })
    });
    assert!(
        std::fs::read(&from_engine).unwrap() == from_app,
        "the app's book differs from the engine's"
    );
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.tab_order().len()),
        tabs
    );
}

/// The EPUB export PRD, §12 test 21: Export Component to EPUB… and Export Page to EPUB… write,
/// through the save dialog, the books the engine writes, Export EPUB Profile… exports the
/// profile chosen, each is reported, and no preview is opened nor any reader offered.
#[gpui::test]
fn epub_app_exports_through_engine(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("book"));
    copy_dir(&fixture("pdf/book"), &root);
    // Dated, so the app's book and the engine's are the same bytes.
    std::fs::write(
        root.join(".adocfoundry.toml"),
        r#"
[epub]
modified = "2026-11-19"

[epub.profiles.handbook]
component = "1.0@guide"
output = "build/handbook.epub"
"#,
    )
    .unwrap();
    let page = root.join("guide/modules/ROOT/pages/use.adoc");
    let mut settings = Settings::default();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    assert!(cx.update(|_, cx| app.read(cx).engine.settings().epub.modified.is_some()));
    let tabs = cx.update(|_, cx| app.read(cx).engine.tab_order().len());

    // The component, through the save dialog.
    cx.dispatch_action(crate::editor::bindings::ExportComponentEpub);
    let output = directory.path().join("guide.epub");
    let summary =
        finish_export(&app, &events, &output, &mut cx).unwrap_or_else(|error| panic!("{error}"));
    let from_app = std::fs::read(&output).unwrap();
    assert!(from_app.starts_with(b"PK"));
    assert!(summary.sources.len() >= 8, "{:?}", summary.sources);
    let message = crate::workspace_view::export_message(&output, &Ok(summary.clone()));
    assert!(
        message.starts_with(&format!(
            "Exported guide.epub ({} AsciiDoc pages)",
            summary.pages
        )),
        "{message}"
    );
    assert_eq!(
        crate::workspace_view::export_message(&output, &Err("no space".to_owned())),
        "EPUB export failed: no space"
    );
    // No reading application is offered for the book, as one is for the other formats.
    assert!(!crate::workspace_view::opens_after_export(&output));
    assert!(crate::workspace_view::opens_after_export(
        &directory.path().join("guide.pdf")
    ));

    // What the engine writes for the same component.
    let from_engine = directory.path().join("engine.epub");
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let (name, version) = ("guide".to_owned(), Some("1.0".to_owned()));
            app.engine
                .export_epub_blocking(
                    adoc_engine::EpubExportArgs::new(
                        adoc_engine::ExportTarget::Component { name, version },
                        from_engine.clone(),
                    ),
                    std::time::Duration::from_secs(120),
                )
                .unwrap();
        })
    });
    assert!(
        std::fs::read(&from_engine).unwrap() == from_app,
        "the app's book differs from the engine's"
    );

    // The active page, through the save dialog, once the engine's own export has reported.
    events.try_iter().for_each(drop);
    cx.dispatch_action(crate::editor::bindings::ExportPageEpub);
    let output = directory.path().join("use.epub");
    let summary =
        finish_export(&app, &events, &output, &mut cx).unwrap_or_else(|error| panic!("{error}"));
    assert!(std::fs::read(&output).unwrap().starts_with(b"PK"));
    assert_eq!(summary.sources, vec![page.clone()]);
    let message = crate::workspace_view::export_message(&output, &Ok(summary.clone()));
    assert!(
        message.starts_with("Exported use.epub (1 AsciiDoc page)"),
        "{message}"
    );

    // The profile, from the picker, to the output it names.
    cx.dispatch_action(crate::editor::bindings::ExportEpubProfile);
    cx.run_until_parked();
    cx.simulate_input("handbook");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let mut finished = None;
    assert!(drain_until(&app, &mut cx, |_| {
        finished = finished.take().or_else(|| {
            events.try_iter().find_map(|event| match event {
                adoc_engine::EngineEvent::ExportFinished { output, result } => {
                    Some((output, result))
                }
                _ => None,
            })
        });
        finished.is_some()
    }));
    let (output, result) = finished.unwrap();
    assert_eq!(output, root.join("build/handbook.epub"));
    let summary = result.unwrap_or_else(|error| panic!("{error}"));
    assert!(summary.sources.len() >= 8, "{:?}", summary.sources);
    assert!(std::fs::read(&output).unwrap().starts_with(b"PK"));

    // No tab or preview opened for any of them.
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.tab_order().len()),
        tabs
    );
}

/// The DOCX export PRD, §10 test 17: Export Component to Word… writes, through the save
/// dialog, the navigation-ordered book the engine writes, and opens no preview of it.
#[gpui::test]
fn docx_app_exports_through_engine(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("book"));
    copy_dir(&fixture("pdf/book"), &root);
    let page = root.join("guide/modules/ROOT/pages/use.adoc");
    let mut settings = Settings::default();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    let tabs = cx.update(|_, cx| app.read(cx).engine.tab_order().len());

    cx.dispatch_action(crate::editor::bindings::ExportComponentDocx);
    let output = directory.path().join("guide.docx");
    let summary =
        finish_export(&app, &events, &output, &mut cx).unwrap_or_else(|error| panic!("{error}"));
    let from_app = std::fs::read(&output).unwrap();
    assert!(from_app.starts_with(b"PK\x03\x04"));
    // The page belongs to `guide`, exported as a book in its navigation's order.
    assert!(summary.sources.len() >= 8, "{:?}", summary.sources);
    assert_eq!(
        summary.sources[0],
        root.join("guide/modules/ROOT/pages/index.adoc")
    );
    let message = crate::workspace_view::export_message(&output, &Ok(summary.clone()));
    assert!(
        message.starts_with(&format!(
            "Exported guide.docx ({} AsciiDoc pages)",
            summary.pages
        )),
        "{message}"
    );
    assert_eq!(
        crate::workspace_view::export_message(&output, &Err("no space".to_owned())),
        "Word export failed: no space"
    );

    // What the engine writes for the same component, and no tab or preview opened for it.
    let from_engine = directory.path().join("engine.docx");
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let (name, version) = ("guide".to_owned(), Some("1.0".to_owned()));
            app.engine
                .export_docx_blocking(
                    adoc_engine::DocxExportArgs {
                        target: adoc_engine::ExportTarget::Component { name, version },
                        output: from_engine.clone(),
                        attributes: Vec::new(),
                        paper: None,
                        landscape: None,
                        look: None,
                    },
                    std::time::Duration::from_secs(120),
                )
                .unwrap();
        })
    });
    assert!(
        std::fs::read(&from_engine).unwrap() == from_app,
        "the app's document differs from the engine's"
    );
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.tab_order().len()),
        tabs
    );
}

#[gpui::test]
fn export_docx_profile_offers_the_word_profiles(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let (root, app, events, mut cx) = profile_workspace(
        directory.path(),
        "[docx.profiles.install]\npage = \"guide/modules/ROOT/pages/install.adoc\"\noutput = \"build/install.docx\"\n\n[pdf.profiles.pdf-only]\npage = \"guide/modules/ROOT/pages/use.adoc\"\n",
        "guide/modules/ROOT/pages/use.adoc",
        cx,
    );
    cx.dispatch_action(crate::editor::bindings::ExportDocxProfile);
    cx.run_until_parked();
    cx.simulate_input("install");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let mut finished = None;
    assert!(drain_until(&app, &mut cx, |_| {
        finished = finished.take().or_else(|| {
            events.try_iter().find_map(|event| match event {
                adoc_engine::EngineEvent::ExportFinished { output, result } => {
                    Some((output, result))
                }
                _ => None,
            })
        });
        finished.is_some()
    }));
    let (written, result) = finished.unwrap();
    assert_eq!(written, root.join("build/install.docx"));
    assert!(result.is_ok(), "{result:?}");
    assert!(std::fs::read(&written).unwrap().starts_with(b"PK\x03\x04"));
}

#[gpui::test]
fn export_errors_name_the_file_and_line(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let dir = adoc_index::normalize_path(directory.path());
    std::fs::write(dir.join("broken-theme.yml"), "base: [unclosed\nfoo: bar\n").unwrap();
    let themed = dir.join("themed.adoc");
    std::fs::write(
        &themed,
        "= Themed\n:pdf-theme: broken\n:pdf-themesdir: .\n\nText.\n",
    )
    .unwrap();
    std::fs::write(dir.join("bad.png"), "not a png").unwrap();
    let imaged = dir.join("imaged.adoc");
    std::fs::write(&imaged, "= Imaged\n\nText.\n\nimage::bad.png[Bad]\n").unwrap();
    let mut engine = Engine::new(Settings::default());
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![themed.clone(), imaged.clone()], cx);

    // A broken theme fails the export.
    let open = |page: &Path, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, _| {
                let id = app.engine.open(page).unwrap();
                app.engine.set_active(id);
            });
        });
    };
    open(&themed, &mut cx);
    cx.dispatch_action(crate::editor::bindings::ExportPagePdf);
    let output = themed.with_extension("pdf");
    let result = finish_export(&app, &events, &output, &mut cx);
    let message = crate::workspace_view::export_message(&output, &result);
    assert!(message.starts_with("PDF export failed: "), "{message}");
    let expected = format!("{}: error: line 2", dir.join("broken-theme.yml").display());
    assert!(message.contains(&expected), "{message}");
    assert!(!output.exists());

    // An image that cannot be read is shown as its alt text, with a warning naming its line.
    open(&imaged, &mut cx);
    cx.dispatch_action(crate::editor::bindings::ExportPagePdf);
    let output = imaged.with_extension("pdf");
    let result = finish_export(&app, &events, &output, &mut cx);
    let message = crate::workspace_view::export_message(&output, &result);
    assert!(message.starts_with("Exported imaged.pdf"), "{message}");
    let expected = format!("{}:5: image could not be read: bad.png", imaged.display());
    assert!(message.contains(&expected), "{message}");
    assert!(output.exists());
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[gpui::test]
fn scroll_sync_works_both_ways(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("long.adoc"));
    let mut text = String::from("= Long\n");
    // Enough below the blocks it scrolls to that, in any font set, the list does not end first.
    for number in 1..=140 {
        text.push_str(&format!("\nParagraph {number}.\n"));
    }
    std::fs::write(&page, &text).unwrap();
    let (_app, workspace, mut cx) = previewing(vec![page.clone()], cx);
    let preview = cx.update(|_, cx| workspace.read(cx).preview().clone());
    assert_eq!(
        cx.update(|_, cx| preview.read(cx).scroll_top()),
        gpui::px(0.)
    );

    // Caret to preview: the preview scrolls to the caret's block.
    let (trail, _) = block_for(&workspace, &page, &text, "Paragraph 60.", &mut cx);
    let offset = text.find("Paragraph 60.").unwrap();
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(offset, offset), window, cx);
        });
    });
    cx.run_until_parked();
    let top = cx.update(|_, cx| preview.read(cx).scroll_top());
    let extent = cx.update(|_, cx| preview.read(cx).extent(&trail)).unwrap();
    assert!(top > gpui::px(0.), "the preview scrolled");
    assert!((extent.top - top) <= gpui::px(10.), "{extent:?} at {top:?}");

    // Preview to source: the editor scrolls to the block at the preview's top, caret unmoved.
    // Only blocks in view are laid out: one a little below the caret's.
    let (trail, _) = block_for(&workspace, &page, &text, "Paragraph 64.", &mut cx);
    let extent = cx.update(|_, cx| preview.read(cx).extent(&trail)).unwrap();
    cx.update(|_, cx| {
        preview.update(cx, |preview, cx| preview.scroll_for_test(extent.top, cx));
    });
    cx.run_until_parked();
    let line = text[..text.find("Paragraph 64.").unwrap()]
        .matches('\n')
        .count();
    let top_line = cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_editor_for_test()
            .unwrap()
            .read(cx)
            .top_line(cx)
    });
    assert_eq!(top_line, Some(line));
    assert_eq!(caret(&workspace, &mut cx), offset, "the caret stays put");
}

// --- git ---------------------------------------------------------------------------------------

/// A workspace window on `root` with `page` open, after the engine has indexed it and found its
/// repository.
fn git_workspace(root: &Path, page: &Path, cx: &mut TestAppContext) -> VisualTestContext {
    init(cx);
    let mut engine = Engine::new(Settings::default());
    engine.open_workspace(vec![root.to_path_buf()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (_, cx) = workspace_window(&app, vec![page.to_path_buf()], cx);
    cx.run_until_parked();
    cx
}

#[gpui::test]
fn status_bar_shows_the_branch(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write("page.adoc", "= Page\n");
    test.commit_all("first");
    let mut cx = git_workspace(dir.path(), &dir.path().join("page.adoc"), cx);
    assert!(
        cx.debug_bounds("status-branch-main").is_some(),
        "the branch is in the status bar"
    );
}

#[gpui::test]
fn status_bar_shows_the_version_and_branch(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write("docs/antora.yml", "name: product\nversion: '2.0'\n");
    test.write("docs/modules/ROOT/pages/index.adoc", "= Home\n");
    test.commit_all("first");
    let page = dir.path().join("docs/modules/ROOT/pages/index.adoc");
    let mut cx = git_workspace(dir.path(), &page, cx);
    assert!(cx.debug_bounds("status-version-product@2.0").is_some());
    assert!(cx.debug_bounds("status-branch-main").is_some());
}

#[gpui::test]
fn status_bar_shows_no_branch_outside_git(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    if dir
        .path()
        .ancestors()
        .any(|ancestor| ancestor.join(".git").exists())
    {
        return;
    }
    std::fs::write(dir.path().join("page.adoc"), "= Page\n").unwrap();
    let mut cx = git_workspace(dir.path(), &dir.path().join("page.adoc"), cx);
    assert!(cx.debug_bounds("status-branch-main").is_none());
}

#[gpui::test]
fn status_bar_shows_the_word_count_and_the_selection_s(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("page.adoc");
    std::fs::write(&page, "= Page\n\nOne two three.\n").unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    settle_engine(&app, &mut cx);
    assert!(
        cx.debug_bounds("status-words-4").is_some(),
        "the page's words are in the status bar"
    );

    let start = "= Page\n\nOne ".len();
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(
                SourceRange::new(start, start + "two three".len()),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("status-words-2-of-4").is_some(),
        "the selection's words while there is one"
    );
}

#[gpui::test]
fn the_window_losing_focus_saves_with_on_focus_change(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let mut settings = Settings::default().with_git_opt_in();
    settings.editor.auto_save = adoc_engine::AutoSave::OnFocusChange;
    let app = app_with(Engine::new(settings), cx);
    let (_, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                adoc_engine::commands::ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(7, 7),
                    text: "\nEdited.\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Page\n");

    // The test platform opens windows inactive; activate it, then blur it.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(cx.update(|window, _| window.is_window_active()));
    cx.deactivate_window();
    // The page is written off the UI thread.
    settle_engine(&app, &mut cx);
    assert_eq!(
        std::fs::read_to_string(&page).unwrap(),
        "= Page\n\nEdited.\n",
        "saved when the window lost focus"
    );
}

/// Drains the engine until its workers and timers are done, as the app's pump would.
fn settle_engine(app: &Entity<AppState>, cx: &mut VisualTestContext) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        let pending = cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.drain(cx);
                app.engine.has_pending()
            })
        });
        if !pending {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.run_until_parked();
}

/// A repository whose `page.adoc` has ten numbered lines, open in a workspace window.
fn ten_line_repository(
    dir: &Path,
    cx: &mut TestAppContext,
) -> (Entity<AppState>, Entity<WorkspaceView>, VisualTestContext) {
    init(cx);
    let test = adoc_git::testing::TestRepo::init(dir);
    let text: String = (1..=10).map(|number| format!("line {number}\n")).collect();
    test.write("page.adoc", &text);
    test.commit_all("first");
    let mut engine = Engine::new(Settings::default());
    engine.open_workspace(vec![dir.to_path_buf()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![dir.join("page.adoc")], cx);
    settle_engine(&app, &mut cx);
    (app, workspace, cx)
}

fn replace_in(app: &Entity<AppState>, find: &str, with: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            let text = app.engine.document(id).unwrap().text.to_string();
            let start = text.find(find).unwrap();
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                adoc_engine::CommandArgs::Text {
                    id,
                    range: SourceRange::new(start, start + find.len()),
                    text: with.to_owned(),
                },
                cx,
            )
            .unwrap();
        })
    });
}

#[gpui::test]
fn gutter_marks_follow_hunks(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, workspace, mut cx) = ten_line_repository(dir.path(), cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    assert!(cx
        .update(|_, cx| editor.read(cx).marks_for_test())
        .is_empty());

    replace_in(&app, "line 2\n", "line two\n", &mut cx);
    replace_in(&app, "line 5\n", "line 5\nnew line\n", &mut cx);
    replace_in(&app, "line 9\n", "", &mut cx);
    settle_engine(&app, &mut cx);

    let marks = cx.update(|_, cx| editor.read(cx).marks_for_test());
    let kinds: Vec<_> = marks.iter().map(|mark| mark.kind).collect();
    assert_eq!(
        kinds,
        [
            adoc_engine::HunkKind::Modified,
            adoc_engine::HunkKind::Added,
            adoc_engine::HunkKind::Deleted
        ]
    );
    // Each mark sits on its lines: the modified line is the second, one line high.
    let line_height = marks[0].bounds.size.height;
    assert!(line_height > gpui::px(0.));
    assert!(marks[1].bounds.top() > marks[0].bounds.bottom());
    assert_eq!(marks[1].bounds.size.height, line_height, "one added line");
    assert!(marks[2].bounds.top() > marks[1].bounds.bottom());

    // Undoing the edits clears the marks.
    for _ in 0..3 {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                let id = app.engine.active().unwrap();
                app.invoke(ids::EDIT_UNDO, adoc_engine::CommandArgs::Document(id), cx)
                    .unwrap();
            })
        });
    }
    settle_engine(&app, &mut cx);
    assert!(cx
        .update(|_, cx| editor.read(cx).marks_for_test())
        .is_empty());
}

#[gpui::test]
fn revert_change_in_visual_mode_reverts_the_change_at_the_visual_caret(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, workspace, mut cx) = ten_line_repository(dir.path(), cx);
    replace_in(&app, "line 2\n", "line two\n", &mut cx);
    replace_in(&app, "line 9\n", "line nine\n", &mut cx);
    settle_engine(&app, &mut cx);
    cx.simulate_keystrokes("secondary-k w");
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    // The hidden source caret stays at the top; the visual caret goes into the second change.
    let nine = text_of(&app, id, &mut cx).find("nine").unwrap();
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.place_caret(nine, cx)));
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::RevertChange);
    cx.run_until_parked();
    let text = text_of(&app, id, &mut cx);
    assert!(text.contains("line two\n"), "{text}");
    assert!(text.contains("line 9\n"), "{text}");
}

#[gpui::test]
fn find_references_in_visual_mode_uses_the_visual_caret(cx: &mut TestAppContext) {
    let text = "= Page\n\n== First\n\nSee <<_second>>.\n\n== Second\n\nText.\n";
    let (_app, workspace, visual, _id, mut cx) = visual_workspace(text, cx);
    let heading = text.find("== Second").unwrap() + 4;
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.place_caret(heading, cx)));
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::FindReferences);
    cx.run_until_parked();
    let rows = cx.update(|_, cx| workspace.read(cx).references_for_test(cx));
    assert!(
        rows.iter().any(|row| row.contains("<<_second>>")),
        "{rows:#?}"
    );
}

#[gpui::test]
fn clicking_a_mark_shows_head_text_and_reverts(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, workspace, mut cx) = ten_line_repository(dir.path(), cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    replace_in(&app, "line 4\n", "line four\n", &mut cx);
    settle_engine(&app, &mut cx);
    let mark = cx.update(|_, cx| editor.read(cx).marks_for_test())[0].clone();

    cx.simulate_click(mark.bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| editor.read(cx).open_change_for_test()),
        Some("line 4\n".to_owned())
    );
    let revert = cx
        .debug_bounds("change-card")
        .expect("the change card is open");
    assert!(revert.size.width > gpui::px(0.));
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| editor.revert_open_change(window, cx));
    });
    settle_engine(&app, &mut cx);
    let text = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .text
            .to_string()
    });
    assert!(text.contains("line 4\n") && !text.contains("four"));
    assert!(cx
        .update(|_, cx| editor.read(cx).marks_for_test())
        .is_empty());
}

#[gpui::test]
fn visual_blocks_marked_when_range_intersects_hunk(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write(
        "page.adoc",
        "= Page\n\nFirst paragraph.\n\nSecond paragraph.\n\nThird paragraph.\n",
    );
    test.commit_all("first");
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![dir.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (_, mut cx) = workspace_window(&app, vec![dir.path().join("page.adoc")], cx);
    cx.simulate_keystrokes("secondary-k w");
    settle_engine(&app, &mut cx);
    assert!(
        cx.debug_bounds("visual-change-2").is_none(),
        "nothing changed yet"
    );

    replace_in(
        &app,
        "Second paragraph.",
        "Second paragraph, edited.",
        &mut cx,
    );
    settle_engine(&app, &mut cx);
    // Blocks: the title (0), the first (1), second (2) and third (3) paragraphs.
    assert!(
        cx.debug_bounds("visual-change-2").is_some(),
        "the edited paragraph is marked"
    );
    assert!(cx.debug_bounds("visual-change-1").is_none());
    assert!(cx.debug_bounds("visual-change-3").is_none());
}

#[gpui::test]
fn changes_panel_lists_changed_adoc_files_only(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write("modules/ROOT/pages/page.adoc", "= Page\n\nText.\n");
    test.write("modules/ROOT/pages/same.adoc", "= Same\n");
    test.write("README.md", "readme\n");
    test.write("notes.txt", "notes\n");
    test.commit_all("first");
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![dir.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let page = dir.path().join("modules/ROOT/pages/page.adoc");
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    settle_engine(&app, &mut cx);
    assert!(
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.changes_for_test(cx)))
            .is_empty(),
        "a repository with no changes has an empty panel"
    );

    test.write("modules/ROOT/pages/new.adoc", "= New\n");
    test.write("modules/ROOT/images/diagram.svg", "<svg/>\n");
    test.write("README.md", "readme, changed\n");
    test.write("notes.txt", "notes, changed\n");
    replace_in(&app, "Text.", "Text, edited.", &mut cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            app.invoke(
                ids::DOCUMENT_SAVE,
                adoc_engine::CommandArgs::Document(id),
                cx,
            )
            .unwrap();
            app.invoke(ids::GIT_REFRESH, adoc_engine::CommandArgs::None, cx)
                .unwrap();
        })
    });
    settle_engine(&app, &mut cx);

    let labels =
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.changes_for_test(cx)));
    assert_eq!(
        labels,
        [
            "?? modules/ROOT/images/diagram.svg",
            "?? modules/ROOT/pages/new.adoc",
            " M modules/ROOT/pages/page.adoc (1)",
        ]
    );
}

/// Issue #502: a changed page clicked in the Changes panel opens, once, with the caret on its
/// first change.
#[gpui::test]
fn a_change_opens_its_page_at_the_first_change(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write("page.adoc", "= Page\n\nOne.\n\nTwo.\n");
    test.commit_all("first");
    test.write("page.adoc", "= Page\n\nOne.\n\nTwo, changed.\n");
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![dir.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    settle_engine(&app, &mut cx);
    let page = dir.path().join("page.adoc");
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_first_change(&page, window, cx)
        })
    });
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let caret = cx.update(|_, cx| editor.read(cx).cursor(cx));
    assert_eq!(caret, "= Page\n\nOne.\n\n".len());
    assert_eq!(cx.update(|_, cx| app.read(cx).engine.tab_order().len()), 1);
}

#[gpui::test]
fn blame_column_toggles_and_hover_shows_the_commit(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write("page.adoc", "= Page\n\nText.\n");
    let first = test.commit_all("Write the page");
    // Settings are read from their file again when the workspace opens.
    let config = tempfile::tempdir().unwrap();
    let user = config.path().join("adocfoundry.toml");
    std::fs::write(&user, "[git]\nblame_on_hover = true\n").unwrap();
    let mut engine = Engine::new(Settings::load(Some(&user), None).unwrap());
    engine
        .open_workspace(vec![dir.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![dir.path().join("page.adoc")], cx);
    settle_engine(&app, &mut cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());

    assert!(cx.debug_bounds("blame-column").is_none());
    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.toggle_blame(window, cx)));
    settle_engine(&app, &mut cx);
    assert!(cx.update(|_, cx| editor.read(cx).shows_blame()));
    assert!(cx.debug_bounds("blame-column").is_some());
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let blame = cx
        .update(|_, cx| app.read(cx).engine.blame_for(id))
        .unwrap();
    assert_eq!(blame[0].commit.as_deref(), Some(&first[..7]));

    // Resting on the gutter beside the third line shows its commit.
    let gutter = cx.update(|_, cx| {
        let state = editor.read(cx).state_for_test().read(cx);
        let line = state.range_to_bounds(&(8..8)).unwrap();
        gpui::point(line.left() - px(6.), line.center().y)
    });
    cx.simulate_mouse_move(gutter, None, gpui::Modifiers::none());
    settle_engine(&app, &mut cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    let tip = cx
        .update(|_, cx| editor.read(cx).hover_tip_for_test())
        .unwrap();
    assert!(
        tip.starts_with(&first[..7]) && tip.ends_with("Write the page"),
        "{tip}"
    );
    assert!(cx.debug_bounds("blame-tip").is_some());

    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.toggle_blame(window, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("blame-column").is_none());
}

/// Toggle Blame from the menu or a key goes through the `ToggleBlame` action: the second turns
/// the column off again.
#[gpui::test]
fn toggle_blame_from_the_menu_turns_the_column_on_and_off(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.write("page.adoc", "= Page\n\nText.\n");
    test.commit_all("Write the page");
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![dir.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![dir.path().join("page.adoc")], cx);
    settle_engine(&app, &mut cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());

    for shown in [true, false, true, false] {
        cx.dispatch_action(crate::editor::bindings::ToggleBlame);
        settle_engine(&app, &mut cx);
        assert_eq!(cx.update(|_, cx| editor.read(cx).shows_blame()), shown);
        assert_eq!(cx.debug_bounds("blame-column").is_some(), shown);
    }
    // From the command palette, as people run it.
    for shown in [true, false, true, false] {
        cx.simulate_keystrokes("secondary-shift-p");
        cx.run_until_parked();
        cx.simulate_input("Toggle Blame");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        settle_engine(&app, &mut cx);
        assert_eq!(
            cx.update(|_, cx| editor.read(cx).shows_blame()),
            shown,
            "from the palette"
        );
        assert_eq!(cx.debug_bounds("blame-column").is_some(), shown);
    }
    // From the ☰ menu's View menu, opened by clicks, as people use it (#388).
    for shown in [true, false, true, false] {
        // The menu is built as it opens: count the items the keys move through to reach it.
        let steps = cx.update(|_, cx| {
            let menus = crate::menus::menus(&app.read(cx).engine);
            let view = menus.iter().find(|menu| menu.name == "View").unwrap();
            let enabled: Vec<&str> = view
                .items
                .iter()
                .filter_map(|item| match item {
                    crate::menus::Item::Action {
                        label,
                        disabled: false,
                        ..
                    } => Some(label.as_ref()),
                    _ => None,
                })
                .collect();
            enabled
                .iter()
                .position(|label| *label == "Toggle Blame")
                .unwrap()
                + 1
        });
        click("app-menu", &mut cx);
        click("app-menu-View", &mut cx);
        cx.simulate_keystrokes(&vec!["down"; steps].join(" "));
        cx.simulate_keystrokes("enter");
        settle_engine(&app, &mut cx);
        assert_eq!(
            cx.update(|_, cx| editor.read(cx).shows_blame()),
            shown,
            "from the View menu"
        );
        assert_eq!(cx.debug_bounds("blame-column").is_some(), shown);
    }
}

#[gpui::test]
fn save_and_commit_commits_the_page_and_counts_it_unpushed(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let test = adoc_git::testing::TestRepo::init(dir.path());
    test.set_identity("Ada Writer", "ada@example.com");
    test.write("page.adoc", "= The Page\n\nText.\n");
    test.commit_all("first");
    test.add_remote("origin", "git@github.com:org/docs.git");
    test.track_remote("origin");
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![dir.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![dir.path().join("page.adoc")], cx);
    settle_engine(&app, &mut cx);
    assert!(cx.debug_bounds("status-branch-main").is_some());

    replace_in(&app, "Text.", "Text, edited.", &mut cx);
    let (message, paths) = cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            match app
                .invoke(
                    ids::GIT_SAVE_AND_COMMIT,
                    adoc_engine::CommandArgs::Document(id),
                    cx,
                )
                .unwrap()
            {
                adoc_engine::CommandOutcome::CommitDraft { message, paths } => (message, paths),
                other => panic!("expected a draft, got {other:?}"),
            }
        })
    });
    assert_eq!(message, "docs: update The Page");
    settle_engine(&app, &mut cx);
    let labels =
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.changes_for_test(cx)));
    assert_eq!(
        labels,
        ["M  page.adoc (1)"],
        "staged; still one change from HEAD"
    );

    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.commit(message, &paths, &[], &[], false, window, cx)
        });
    });
    settle_engine(&app, &mut cx);
    let labels =
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.changes_for_test(cx)));
    assert!(labels.is_empty(), "committed: {labels:?}");
    let ahead = cx.update(|_, cx| app.read(cx).engine.git().repositories()[0].ahead);
    assert_eq!(ahead, Some(1), "one commit not pushed");
}

/// The commit dialog offers the guests who changed the files a commit takes, each ticked; one
/// unticked is left out of the commit's message.
#[gpui::test]
fn the_commit_dialog_offers_co_authors(cx: &mut TestAppContext) {
    use adoc_collab::testing::{GuestLink, HostLink, Net};
    use adoc_engine::{
        protocol::{PeerId, Role},
        LinkEvent,
    };

    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let repo = adoc_git::testing::TestRepo::init(&root);
    repo.set_identity("Host", "host@example.org");
    repo.write("a.adoc", "= A\n");
    repo.write("b.adoc", "= B\n");
    repo.commit_all("first");
    let mut host = Engine::new(Settings::default());
    host.open_workspace(vec![root.clone()]).unwrap();
    assert!(host.wait_for_workers(std::time::Duration::from_secs(10)));
    let net = std::sync::Arc::new(std::sync::Mutex::new(Net::default()));
    host.host_session(
        Box::new(HostLink(net.clone())),
        &root,
        &["a.adoc".into(), "b.adoc".into()],
        "Host",
    )
    .unwrap();
    let peer = PeerId(1);
    let mut guest = Engine::new(Settings::default().with_git_opt_in());
    guest
        .join_session(Box::new(GuestLink {
            net: net.clone(),
            me: peer,
        }))
        .unwrap();
    net.lock().unwrap().to_host.push_back(LinkEvent::Knock {
        peer,
        name: "Ada".to_owned(),
        email: Some("ada@example.org".to_owned()),
    });
    let pump = |host: &mut Engine, guest: &mut Engine| {
        for _ in 0..10 {
            guest.pump();
            host.pump();
        }
    };
    pump(&mut host, &mut guest);
    host.admit_peer(peer).unwrap();
    host.set_peer_role(peer, Role::Editor).unwrap();
    pump(&mut host, &mut guest);
    for file in [1, 2] {
        guest.open_session_file(file).unwrap();
        pump(&mut host, &mut guest);
        let id = guest.session_document(file).unwrap();
        guest
            .invoke(
                ids::EDIT_INSERT_TEXT,
                adoc_engine::CommandArgs::Text {
                    id,
                    range: adoc_core::SourceRange::new(0, 0),
                    text: "Ada. ".to_owned(),
                },
            )
            .unwrap();
        pump(&mut host, &mut guest);
        let shared = host.session_document(file).unwrap();
        host.save(shared).unwrap();
    }
    assert!(host.wait_for_workers(std::time::Duration::from_secs(10)));
    let (a, b) = (root.join("a.adoc"), root.join("b.adoc"));
    assert_eq!(host.coauthors_of(&[a.clone(), b.clone()]).len(), 1);
    let app = app_with(host, cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    settle_engine(&app, &mut cx);

    // Unticked: committed without the trailer.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_commit_dialog("docs: a".to_owned(), vec![a.clone()], window, cx);
        });
    });
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("commit-coauthor-0").is_some());
    click("commit-coauthor-0", &mut cx);
    redraw(&app, &mut cx);
    click("commit-only", &mut cx);
    settle_engine(&app, &mut cx);
    assert_eq!(repo.head_message(), "docs: a");

    // Left ticked: credited.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_commit_dialog("docs: b".to_owned(), vec![b.clone()], window, cx);
        });
    });
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("commit-coauthor-0").is_some());
    click("commit-only", &mut cx);
    settle_engine(&app, &mut cx);
    assert_eq!(
        repo.head_message(),
        "docs: b\n\nCo-authored-by: Ada <ada@example.org>\n"
    );
    drop(guest);
}

// --- visual editor ---------------------------------------------------------------------------

/// A workspace showing `text` as its only page in the visual editor.
fn visual_workspace(
    text: &str,
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    Entity<WorkspaceView>,
    Entity<crate::visual::VisualView>,
    adoc_engine::DocumentId,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap().keep();
    let page = adoc_index::normalize_path(&directory.join("page.adoc"));
    std::fs::write(&page, text).unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.simulate_keystrokes("secondary-k w");
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    (app, workspace, visual, id, cx)
}

fn shown_blocks(
    visual: &Entity<crate::visual::VisualView>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| {
        visual
            .read(cx)
            .shown()
            .map(|shown| {
                shown
                    .model
                    .text_blocks()
                    .map(|(_, _, text)| text.display.clone())
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn text_of(
    app: &Entity<AppState>,
    id: adoc_engine::DocumentId,
    cx: &mut VisualTestContext,
) -> String {
    cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().text_string())
}

fn place_caret(
    visual: &Entity<crate::visual::VisualView>,
    offset: usize,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(visual.read(cx), cx);
        window.focus(&focus, cx);
        visual.update(cx, |visual, cx| visual.place_caret(offset, cx));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn visual_mode_renders_the_document(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) =
        visual_workspace("= Page\n\nA *bold* word.\n\n* An item\n", cx);
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.editor_mode(id)),
        adoc_engine::EditorMode::Visual
    );
    assert_eq!(
        shown_blocks(&visual, &mut cx),
        ["Page", "A bold word.", "An item"]
    );
    let drawn = cx.update(|_, cx| visual.read(cx).layouts().borrow().len());
    assert_eq!(drawn, 3, "every text block is laid out");

    cx.simulate_keystrokes("secondary-k s");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.editor_mode(id)),
        adoc_engine::EditorMode::Source
    );
}

#[gpui::test]
fn typing_in_visual_mode_edits_the_source(cx: &mut TestAppContext) {
    let text = "= Page\n\nA *bold* word.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("word").unwrap() + 4, &mut cx);
    cx.simulate_keystrokes("s space a n d space * m o r e");
    cx.run_until_parked();
    // A lone star forms no markup, so it is written as typed.
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nA *bold* words and *more.\n"
    );
    assert_eq!(
        shown_blocks(&visual, &mut cx),
        ["Page", "A bold words and *more."]
    );

    cx.simulate_keystrokes("backspace backspace");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nA *bold* words and *mo.\n"
    );

    // Undo is the engine's, shared with the source editor.
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nA *bold* words and *mor.\n"
    );
}

#[gpui::test]
fn clicking_text_places_the_caret(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst paragraph.\n\nSecond paragraph.\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    let bounds = cx.update(|_, cx| {
        let layouts = visual.read(cx).layouts().borrow();
        layouts.get(&vec![2]).map(gpui::TextLayout::bounds)
    });
    let bounds = bounds.expect("the second paragraph is laid out");
    cx.simulate_click(
        gpui::point(bounds.left() + px(1.), bounds.top() + px(2.)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(selection.head, text.find("Second").unwrap());

    // Past the end of the text, still inside the paragraph.
    cx.simulate_click(
        gpui::point(bounds.right() - px(2.), bounds.top() + px(2.)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(
        selection.head,
        text.find("Second paragraph.").unwrap() + "Second paragraph.".len()
    );
}

/// Clicks `count` times at the shown text index `index` of the text block at `path`.
fn click_text(
    visual: &Entity<crate::visual::VisualView>,
    path: &[usize],
    index: usize,
    count: usize,
    cx: &mut VisualTestContext,
) {
    let position = cx.update(|_, cx| {
        let layouts = visual.read(cx).layouts().borrow();
        let layout = layouts.get(&path.to_vec()).expect("the block is laid out");
        layout
            .position_for_index(index)
            .expect("the index is laid out")
            + gpui::point(px(1.), px(2.))
    });
    let button = gpui::MouseButton::Left;
    cx.simulate_event(gpui::MouseDownEvent {
        button,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: count,
    });
    cx.run_until_parked();
}

#[gpui::test]
fn visual_code_blocks_are_highlighted(cx: &mut TestAppContext) {
    let code = "fn main() {\n    let answer = 42;\n}";
    let text = format!("= Page\n\n[source,rust]\n----\n{code}\n----\n");
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let editable = cx.update(|_, cx| {
        let shown = visual.read(cx).shown().cloned().unwrap();
        shown.model.walk().into_iter().any(|(_, node)| {
            matches!(node.kind, adoc_engine::NodeKind::Code { .. }) && node.is_editable()
        })
    });
    assert!(
        editable,
        "the code block is edited in place, not drawn read-only"
    );
    // The editable block's text was highlighted as Rust, with styles to lay over it.
    let styles = cx.update(|_, cx| {
        visual
            .read(cx)
            .highlights
            .borrow()
            .values()
            .find(|(language, text, _)| language == "rust" && text == code)
            .map(|(_, _, styles)| styles.len())
    });
    assert!(styles.is_some_and(|count| count > 0), "{styles:?}");
}

fn select_in_visual(
    visual: &Entity<crate::visual::VisualView>,
    anchor: usize,
    head: usize,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(visual.read(cx), cx);
        window.focus(&focus, cx);
        visual.update(cx, |visual, cx| visual.select(anchor, head, cx));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn backspace_over_a_selection_across_blocks_leaves_one_paragraph(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst para\n\nSecond para\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("para").unwrap();
    let end = text.rfind("para").unwrap();
    select_in_visual(&visual, start, end, &mut cx);
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nFirst para\n");
    assert_eq!(shown_blocks(&visual, &mut cx), ["Page", "First para"]);
    // The caret is where they joined, ready for typing.
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nFirst xpara\n");
}

#[gpui::test]
fn typing_over_a_selection_across_blocks_replaces_it(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst para\n\nSecond para\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("para").unwrap();
    let end = text.rfind("para").unwrap();
    select_in_visual(&visual, start, end, &mut cx);
    cx.simulate_keystrokes("n e w");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nFirst newpara\n");
}

#[gpui::test]
fn shift_arrows_select_into_the_next_block_and_delete_it(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst\n\nSecond\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("First").unwrap() + 4, &mut cx);
    cx.simulate_keystrokes("shift-right shift-right shift-right");
    cx.run_until_parked();
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nFirsecond\n");
}

#[gpui::test]
fn dragging_into_the_next_block_selects_across_them(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst\n\nSecond\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    draw_visual(&visual, &mut cx);
    let position = |path: &[usize], index: usize, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let layouts = visual.read(cx).layouts().borrow();
            layouts
                .get(&path.to_vec())
                .expect("the block is laid out")
                .position_for_index(index)
                .expect("the index is laid out")
                + gpui::point(px(0.), px(2.))
        })
    };
    let from = position(&[1], 2, &mut cx);
    let to = position(&[2], 3, &mut cx);
    let button = gpui::MouseButton::Left;
    cx.simulate_mouse_down(from, button, gpui::Modifiers::none());
    cx.simulate_mouse_move(to, Some(button), gpui::Modifiers::none());
    cx.simulate_mouse_up(to, button, gpui::Modifiers::none());
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(selection.anchor, text.find("rst").unwrap());
    assert_eq!(selection.head, text.find("ond").unwrap());
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nFiond\n");
}

#[gpui::test]
fn enter_at_the_start_of_a_block_begins_one_before_it(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst\n\nSecond\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("Second").unwrap(), &mut cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        text,
        "nothing until it is typed"
    );
    draw_visual(&visual, &mut cx);
    let pending = cx
        .debug_bounds("visual-pending-block")
        .expect("the new block is drawn");
    let second = cx.update(|_, cx| {
        visual.read(cx).layouts().borrow()[&vec![2]]
            .position_for_index(0)
            .unwrap()
    });
    assert!(pending.origin.y < second.y, "it is above the block");

    cx.simulate_keystrokes("n e w");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nFirst\n\nnew\n\nSecond\n"
    );
    assert_eq!(
        shown_blocks(&visual, &mut cx),
        ["Page", "First", "new", "Second"]
    );
}

#[gpui::test]
fn enter_at_the_start_of_a_list_item_begins_one_before_it(cx: &mut TestAppContext) {
    let text = "= Page\n\n* one\n* two\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("two").unwrap(), &mut cx);
    cx.simulate_keystrokes("enter enter n");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\n* one\n* n\n* two\n");
}

#[gpui::test]
fn pasting_into_a_new_block_stays_in_it(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst\n\nSecond\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("Second").unwrap(), &mut cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            "pasted\n\n== Not a heading".to_owned(),
        ));
    });
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nFirst\n\npasted\n{empty}== Not a heading\n\nSecond\n"
    );
    assert_eq!(shown_blocks(&visual, &mut cx).len(), 4);
}

#[gpui::test]
fn a_caret_move_abandons_a_block_before(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst\n\nSecond\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("Second").unwrap(), &mut cx);
    cx.simulate_keystrokes("enter right x");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nFirst\n\nSxecond\n");
}

#[gpui::test]
fn enter_at_the_start_of_the_title_does_nothing(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("Page").unwrap(), &mut cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_visual(&visual, &mut cx);
    assert!(cx.debug_bounds("visual-pending-block").is_none());
    assert_eq!(text_of(&app, id, &mut cx), text);
}

/// Draws a frame of the visual editor, rendering it again.
fn draw_visual(visual: &Entity<crate::visual::VisualView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        visual.update(cx, |_, cx| cx.notify());
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn one_visual_frame_walks_the_model_at_most_twice(cx: &mut TestAppContext) {
    use adoc_core::probe::{self, Probe};
    let text = format!("= Page\n\n{}", "A *bold* paragraph.\n\n".repeat(300));
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    place_caret(&visual, text.len() / 2, &mut cx);
    draw_visual(&visual, &mut cx);
    probe::reset();
    draw_visual(&visual, &mut cx);
    let walks = probe::count(Probe::Walk);
    assert!(walks <= 2, "{walks} walks of the model in one frame");
}

/// A page of `count` one-line paragraphs, the `n`th reading `Paragraph n.`.
fn long_page(count: usize) -> String {
    let paragraphs: String = (1..=count).map(|n| format!("Paragraph {n}.\n\n")).collect();
    format!("= Page\n\n{paragraphs}")
}

#[gpui::test]
fn visual_lays_out_only_visible_blocks(cx: &mut TestAppContext) {
    let text = long_page(2_000);
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    draw_visual(&visual, &mut cx);
    let drawn = cx.update(|_, cx| visual.read(cx).layouts().borrow().len());
    // A line and the gap after it are at least 30 px, so 900 px hold no more than 30 rows.
    assert!(drawn > 0, "the first blocks are laid out");
    assert!(drawn <= 90, "{drawn} blocks laid out");
}

#[gpui::test]
fn visual_lays_out_only_visible_blocks_of_a_section(cx: &mut TestAppContext) {
    let text = long_page(2_000).replacen("= Page\n\n", "= Page\n\n== Section\n\n", 1);
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    draw_visual(&visual, &mut cx);
    let (drawn, heading) = cx.update(|_, cx| {
        let layouts = visual.read(cx).layouts().borrow();
        (layouts.len(), layouts.contains_key(&vec![1]))
    });
    assert!(heading, "the section's heading is laid out");
    assert!(drawn <= 90, "{drawn} blocks laid out");
}

#[gpui::test]
fn split_mode_reveals_a_block_not_laid_out(cx: &mut TestAppContext) {
    let text = long_page(2_000);
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    draw_visual(&visual, &mut cx);
    let offset = text.find("Paragraph 1500.").unwrap();
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.reveal_offset(offset, cx)));
    for _ in 0..2 {
        draw_visual(&visual, &mut cx);
    }
    let (revealed, selection) = cx.update(|_, cx| {
        let visual = visual.read(cx);
        (
            visual.layouts().borrow().contains_key(&vec![1500]),
            visual.selection(),
        )
    });
    assert!(revealed, "the block is scrolled to and laid out");
    assert!(selection.head < offset, "the selection stays where it was");
}

#[gpui::test]
fn the_visual_caret_is_revealed_in_a_block_not_laid_out(cx: &mut TestAppContext) {
    let text = long_page(2_000);
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    let last = text.find("Paragraph 2000.").unwrap();
    place_caret(&visual, last, &mut cx);
    for _ in 0..3 {
        draw_visual(&visual, &mut cx);
    }
    let (laid_out, first_laid_out) = cx.update(|_, cx| {
        let layouts = visual.read(cx).layouts().borrow();
        (
            layouts.contains_key(&vec![2000]),
            layouts.contains_key(&vec![1]),
        )
    });
    assert!(laid_out, "the caret's block is scrolled to and laid out");
    assert!(!first_laid_out, "the top of the page is out of view");
}

#[gpui::test]
fn moving_down_goes_on_into_blocks_out_of_view(cx: &mut TestAppContext) {
    let text = long_page(200);
    let (_, _, visual, _, mut cx) = visual_workspace(&text, cx);
    place_caret(&visual, text.find("Paragraph 1.").unwrap(), &mut cx);
    for _ in 0..60 {
        cx.simulate_keystrokes("down");
        draw_visual(&visual, &mut cx);
    }
    let head = cx.update(|_, cx| visual.read(cx).selection().head);
    assert!(
        text[head..].starts_with("Paragraph 61."),
        "at {:?}",
        &text[head..(head + 15).min(text.len())]
    );
}

#[gpui::test]
fn formulas_are_measured_once(cx: &mut TestAppContext) {
    use adoc_core::probe::{self, Probe};
    let formulas: String = (1..=20)
        .map(|power| format!("Power stem:[x^{power}] here.\n\n"))
        .collect();
    let text = format!("= Page\n:stem:\n\n{formulas}");
    let (app, _, visual, _, mut cx) = visual_workspace(&text, cx);
    let rendered = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            visual
                .read(cx)
                .shown()
                .is_some_and(|shown| shown.view.inline_formulas().len() == 20)
        })
    };
    assert!(drain_until(&app, &mut cx, rendered), "the formulas render");
    probe::reset();
    for _ in 0..10 {
        draw_visual(&visual, &mut cx);
    }
    let measured = probe::count(Probe::MeasureFormula);
    assert!(measured <= 20, "{measured} formulas measured in 10 frames");
}

#[gpui::test]
fn visual_editor_draws_inline_stem(cx: &mut TestAppContext) {
    let text = "= Page\n:stem:\n\nThe root stem:[sqrt(4) = 2] here.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let rendered = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            visual
                .read(cx)
                .shown()
                .is_some_and(|shown| !shown.view.inline_formulas().is_empty())
        })
    };
    assert!(drain_until(&app, &mut cx, rendered), "the formula renders");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("stem-inline").is_some(),
        "drawn in the line"
    );
    // The text is still the paragraph's, and the formula's macro one step of the caret: typing
    // after it writes after the macro.
    assert_eq!(
        shown_blocks(&visual, &mut cx),
        ["Page", "The root sqrt(4) = 2 here."]
    );
    let after = text.find("] here").unwrap() + 1;
    place_caret(&visual, after, &mut cx);
    cx.simulate_keystrokes("!");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n:stem:\n\nThe root stem:[sqrt(4) = 2]! here.\n"
    );
}

#[gpui::test]
fn double_click_selects_a_word(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    let plain = text.find("plain").unwrap();
    click_text(&visual, &[1], "Some pl".len(), 2, &mut cx);
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(
        (selection.start(), selection.end()),
        (plain, plain + "plain".len())
    );
    // A triple click selects the paragraph.
    click_text(&visual, &[1], "Some pl".len(), 3, &mut cx);
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    let paragraph = text.find("Some").unwrap();
    assert_eq!(
        (selection.start(), selection.end()),
        (paragraph, paragraph + "Some plain words.".len())
    );
}

#[gpui::test]
fn caret_moves_by_word(cx: &mut TestAppContext) {
    use crate::visual::input::{SelectWordLeft, WordLeft, WordRight};

    let text = "= Page\n\nSome *plain*, words.\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("Some").unwrap(), &mut cx);
    let head = |cx: &mut VisualTestContext| cx.update(|_, cx| visual.read(cx).selection().head);
    cx.dispatch_action(WordRight);
    assert_eq!(head(&mut cx), text.find(" *plain").unwrap());
    // Past the strong mark's delimiters: the word ends inside them, never in a delimiter.
    cx.dispatch_action(WordRight);
    assert_eq!(head(&mut cx), text.find("*,").unwrap());
    cx.dispatch_action(WordRight);
    assert_eq!(head(&mut cx), text.find(".\n").unwrap());
    cx.dispatch_action(WordLeft);
    assert_eq!(head(&mut cx), text.find("words").unwrap());
    cx.dispatch_action(SelectWordLeft);
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(selection.anchor, text.find("words").unwrap());
    // At the start of the marked word the caret stays outside the mark, before its `*`.
    assert_eq!(selection.head, text.find("*plain").unwrap());
}

#[gpui::test]
fn ime_composition_commits_once(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    let text = "= Page\n\nText.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find('.').unwrap(), &mut cx);
    let undo_before = cx.update(|_, cx| app.read(cx).engine.undo_stack(id).unwrap().len());
    cx.update(|window, cx| {
        visual.update(cx, |visual, cx| {
            for stage in ["に", "にほ", "にほん", "日本"] {
                let marked = visual.marked_text_range(window, cx);
                visual.replace_and_mark_text_in_range(marked, stage, None, window, cx);
            }
        });
    });
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        text,
        "nothing is written while composing"
    );
    let marked = cx
        .update(|window, cx| visual.update(cx, |visual, cx| visual.marked_text_range(window, cx)));
    assert_eq!(
        marked,
        Some(4..6),
        "the composition is provisional, after `Text`"
    );

    cx.update(|window, cx| {
        visual.update(cx, |visual, cx| {
            let marked = visual.marked_text_range(window, cx);
            visual.replace_text_in_range(marked, "日本", window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nText日本.\n");
    assert!(cx
        .update(|window, cx| visual.update(cx, |visual, cx| visual.marked_text_range(window, cx)))
        .is_none());
    let undo_after = cx.update(|_, cx| app.read(cx).engine.undo_stack(id).unwrap().len());
    assert_eq!(undo_after, undo_before + 1, "the commit is one edit");
}

#[gpui::test]
fn keyboard_formatting_marks_the_selection_or_what_is_typed(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("plain").unwrap();
    place_caret(&visual, start, &mut cx);
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.select(start, start + 5, cx)));
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words.\n"
    );

    // With nothing selected, the mark applies to what is typed next.
    let end = text_of(&app, id, &mut cx).find('.').unwrap();
    place_caret(&visual, end, &mut cx);
    cx.simulate_keystrokes("secondary-i space n e w");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words _new_.\n"
    );
}

#[gpui::test]
fn enter_splits_the_paragraph(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst half second half.\n\n* one\n* two\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("second").unwrap(), &mut cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let after = "= Page\n\nFirst half\n\nsecond half.\n\n* one\n* two\n";
    assert_eq!(text_of(&app, id, &mut cx), after);
    assert_eq!(
        shown_blocks(&visual, &mut cx),
        ["Page", "First half", "second half.", "one", "two"]
    );

    // At the end of a paragraph, Enter begins a paragraph that exists once typed into.
    place_caret(&visual, after.find("half.").unwrap() + 5, &mut cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), after, "nothing is written yet");
    cx.simulate_keystrokes("N e w");
    cx.run_until_parked();
    let after = "= Page\n\nFirst half\n\nsecond half.\n\nNew\n\n* one\n* two\n";
    assert_eq!(text_of(&app, id, &mut cx), after);

    // At the end of a list item, another item; Tab indents it.
    place_caret(&visual, after.find("two").unwrap() + 3, &mut cx);
    cx.simulate_keystrokes("enter t h r e e tab");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nFirst half\n\nsecond half.\n\nNew\n\n* one\n* two\n** three\n"
    );
}

#[gpui::test]
fn typing_in_a_table_cell_edits_only_the_cell(cx: &mut TestAppContext) {
    let text = "= Page\n\n|===\n|Name |Value\n\n|a |1\n|===\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("a |").unwrap() + 1, &mut cx);
    cx.simulate_keystrokes("space | space b");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\n|===\n|Name |Value\n\n|a \\| b |1\n|===\n"
    );
}

#[gpui::test]
fn source_edits_update_the_visual_editor(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst paragraph.\n";
    let (app, workspace, visual, id, mut cx) = visual_workspace(text, cx);
    cx.simulate_keystrokes("secondary-k d");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.editor_mode(id)),
        adoc_engine::EditorMode::Split
    );
    let editor = cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_editor_for_test()
            .cloned()
            .unwrap()
    });
    let end = text.find('.').unwrap();
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(end, end), window, cx)
        });
    });
    cx.simulate_keystrokes("space e d i t e d");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nFirst paragraph edited.\n"
    );
    // The model is rebuilt once typing in the source pauses.
    assert!(drain_until(&app, &mut cx, |cx| {
        shown_blocks(&visual, cx) == ["Page", "First paragraph edited."]
    }));
}

#[gpui::test]
fn undo_is_shared_between_editors(cx: &mut TestAppContext) {
    let text = "= Page\n\nText.\n";
    let (app, workspace, visual, id, mut cx) = visual_workspace(text, cx);
    cx.simulate_keystrokes("secondary-k d");
    cx.run_until_parked();
    place_caret(&visual, text.find('.').unwrap(), &mut cx);
    cx.simulate_keystrokes("s");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nTexts.\n");
    let editor = cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_editor_for_test()
            .cloned()
            .unwrap()
    });
    assert_eq!(
        widget_text(&editor, &mut cx),
        "= Page\n\nTexts.\n",
        "the source shows the visual edit"
    );

    // Undo from the source editor undoes the visual edit, in both views.
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(0, 0), window, cx)
        });
    });
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), text);
    assert_eq!(widget_text(&editor, &mut cx), text);
    assert_eq!(shown_blocks(&visual, &mut cx), ["Page", "Text."]);
}

#[gpui::test]
fn tables_and_titles_are_drawn_as_written(cx: &mut TestAppContext) {
    let text = "= Page\n\n.Widths\n[cols=\"1,3\"]\n|===\n|a |b\n|===\n\n\
                [cols=\"1,1a\"]\n|===\n|Plain\n|Paragraph one.\n\nParagraph two.\n|===\n\n\
                |===\n|A |B |C\n\n2+|Two columns |C\n|===\n";
    let (_, _, _, _, mut cx) = visual_workspace(text, cx);
    assert!(
        cx.debug_bounds("visual-title-1").is_some(),
        "a block's title is shown above it"
    );
    let narrow = cx
        .debug_bounds("visual-cell-1-0-0")
        .expect("the first cell");
    let wide = cx
        .debug_bounds("visual-cell-1-0-1")
        .expect("the second cell");
    let ratio = f32::from(wide.size.width) / f32::from(narrow.size.width);
    assert!((ratio - 3.).abs() < 0.1, "the columns follow cols: {ratio}");
    assert!(
        cx.debug_bounds("visual-cell-2-0-1-block-1").is_some(),
        "an AsciiDoc cell shows every block it holds"
    );
    // Without cols, every column is as wide as the others and a span takes its columns.
    let one = cx.debug_bounds("visual-cell-3-0-0").expect("a header cell");
    let two = cx
        .debug_bounds("visual-cell-3-1-0")
        .expect("the spanning cell");
    let ratio = f32::from(two.size.width) / f32::from(one.size.width);
    assert!(
        (ratio - 2.).abs() < 0.1,
        "a span takes its columns: {ratio}"
    );
}

#[gpui::test]
fn toolbar_bold_toggles_strong(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n\n* An item\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("plain").unwrap();
    place_caret(&visual, start, &mut cx);
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.select(start, start + 5, cx)));
    cx.run_until_parked();
    let bold = cx
        .debug_bounds("toolbar-bold")
        .expect("the toolbar is drawn");
    cx.simulate_click(bold.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words.\n\n* An item\n"
    );

    // The list buttons act on the caret's block.
    let item = text_of(&app, id, &mut cx).find("An item").unwrap();
    place_caret(&visual, item, &mut cx);
    let numbers = cx
        .debug_bounds("toolbar-numbers")
        .expect("the list buttons are drawn");
    cx.simulate_click(numbers.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words.\n\n. An item\n"
    );
}

#[gpui::test]
fn included_content_is_not_editable(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap().keep();
    std::fs::write(directory.join("partial.adoc"), "From the partial.\n").unwrap();
    let text = "= Page\n\nBefore.\n\ninclude::partial.adoc[]\n";
    let page = adoc_index::normalize_path(&directory.join("page.adoc"));
    std::fs::write(&page, text).unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.simulate_keystrokes("secondary-k w");
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .unwrap();
    let included = cx.update(|_, cx| {
        let shown = visual.read(cx).shown().cloned().unwrap();
        shown
            .model
            .walk()
            .into_iter()
            .any(|(_, node)| matches!(node.kind, adoc_engine::NodeKind::Include { .. }))
    });
    assert!(included, "the include is a node of its own");
    place_caret(&visual, text.find("partial.adoc").unwrap(), &mut cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        text,
        "nothing is typed into the include"
    );
}

#[gpui::test]
fn sidebar_navigation_moves_the_visual_caret(cx: &mut TestAppContext) {
    let text = "= Page\n\nIntro.\n\n== Later\n\nMore text.\n";
    let (app, workspace, visual, id, mut cx) = visual_workspace(text, cx);
    let path = cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().path.clone());
    let heading = text.find("== Later").unwrap();
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(
                &path,
                SourceRange::new(heading, heading),
                adoc_engine::OpenDisposition::Preview,
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(
        selection.head,
        text.find("Later").unwrap(),
        "the caret lands in the heading's text"
    );
}

#[gpui::test]
fn showing_read_only_source_leaves_the_visual_caret(cx: &mut TestAppContext) {
    let mut text = String::from("= Page\n\nIntro.\n");
    for number in 1..=40 {
        text.push_str(&format!("\nParagraph {number}.\n"));
    }
    text.push_str("\n++++\n<b>raw</b>\n++++\n");
    for number in 41..=80 {
        text.push_str(&format!("\nParagraph {number}.\n"));
    }
    let (app, workspace, visual, id, mut cx) = visual_workspace(&text, cx);
    let path = cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().path.clone());
    let intro = text.find("Intro").unwrap();
    place_caret(&visual, intro, &mut cx);
    // As a click on the passthrough does: its source is shown beside the visual editor.
    let block = text.find("++++").unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::VIEW_SHOW_SPLIT, CommandArgs::None, cx)?;
            app.invoke(
                ids::NAVIGATE_REVEAL,
                CommandArgs::Position(adoc_engine::NavigationPosition {
                    path: path.clone(),
                    offset: block,
                }),
                cx,
            )
        })
        .unwrap();
    });
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(
        selection.head, intro,
        "a block with no text leaves the visual caret where it was"
    );
    let line = text[..block].matches('\n').count();
    let top_line = cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_editor_for_test()
            .unwrap()
            .read(cx)
            .top_line(cx)
    });
    assert!(
        top_line.is_some_and(|top| top <= line && line <= top + 3),
        "the source shows the block's line {line} near its top: top line {top_line:?}"
    );
}

#[gpui::test]
fn down_keeps_to_the_column_in_a_table(cx: &mut TestAppContext) {
    let text = "= Page\n\n|===\n|Name |Value\n\n|a |1\n|===\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("Value").unwrap() + 2, &mut cx);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    let one = text.find("|1").unwrap() + 1;
    assert!(
        (one..=one + 1).contains(&selection.head),
        "the caret goes to the cell below, not the next cell: {} not in {one}..={}",
        selection.head,
        one + 1
    );
}

#[gpui::test]
fn home_and_end_work_on_the_line(cx: &mut TestAppContext) {
    let text = "= Page\n\n----\nfirst = 1\nsecond = 2\n----\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    place_caret(&visual, text.find("first").unwrap() + 2, &mut cx);
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    assert_eq!(
        selection.head,
        text.find("first = 1").unwrap() + "first = 1".len()
    );
    cx.simulate_keystrokes("down home x");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\n----\nfirst = 1\nxsecond = 2\n----\n"
    );
}

#[gpui::test]
fn the_image_dialog_edits_the_image(cx: &mut TestAppContext) {
    let text = "= Page\n\nimage::old.png[Old,200,100]\n\nAfter.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let at = text.find("image::").unwrap();
    cx.update(|window, cx| {
        visual.update(cx, |visual, cx| visual.image_dialog(Some(at), window, cx))
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("end");
    cx.simulate_input("-new");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nimage::old.png-new[Old,200,100]\n\nAfter.\n"
    );
}

#[gpui::test]
fn the_link_dialog_takes_the_target_as_typed(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("plain").unwrap();
    place_caret(&visual, start, &mut cx);
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.select(start, start + 5, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-shift-l");
    cx.run_until_parked();
    cx.simulate_input("https://example.com");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome https://example.com[plain] words.\n"
    );
}

#[gpui::test]
fn active_tab_stays_visible_with_the_preview_docked(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let pages: Vec<PathBuf> = (1..=8)
        .map(|number| {
            let page = adoc_index::normalize_path(
                &directory
                    .path()
                    .join(format!("a-rather-long-page-name-number-{number}.adoc")),
            );
            std::fs::write(&page, format!("= Page {number}\n\nText.\n")).unwrap();
            page
        })
        .collect();
    let (app, workspace, mut cx) = previewing(pages.clone(), cx);
    // Activate the last page from elsewhere, as following a link or the outline does.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.open(pages.last().unwrap()).unwrap();
            app.engine.set_active(id);
            app.drain(cx);
        });
    });
    // Two frames, as the platform would draw them.
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    let visible = cx.update(|_, cx| workspace.read(cx).active_tab_visible_for_test(cx));
    assert_eq!(visible, Some(true));
}

#[gpui::test]
fn status_bar_follows_the_visual_caret(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst paragraph.\n\nSecond é paragraph.\n";
    let (_app, workspace, visual, _id, mut cx) = visual_workspace(text, cx);
    // After the `é`, a two-byte character: line 5, column 9 counted in characters.
    let offset = text.find('é').unwrap() + 'é'.len_utf8();
    place_caret(&visual, offset, &mut cx);
    let position = cx.update(|window, cx| workspace.read(cx).caret_line_column(window, cx));
    assert_eq!(position, Some((4, 8)));
}

#[gpui::test]
fn the_problems_panel_shows_the_engines_problems(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    // A character of two bytes before the problem: the column counts characters.
    std::fs::write(root.join("café.adoc"), "= Café\n\nÉté: <<nowhere>>.\n").unwrap();
    std::fs::write(root.join("fine.adoc"), "= Fine\n").unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1200.), px(800.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_problems_for_test(cx)));
    let rows = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).problem_rows_for_test(cx))
    };
    assert!(drain_until(&app, &mut cx, |cx| rows(cx).len() == 2));
    assert_eq!(rows(&mut cx)[1], "3:6 Unresolved AsciiDoc anchor: nowhere");
    assert!(rows(&mut cx)[0].contains("café.adoc"));
    let count = cx.update(|_, cx| app.read(cx).engine.problem_count());
    assert_eq!(count, 1);
}

#[gpui::test]
fn long_diagnostics_show_in_full_on_hover(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let target = "a-target-page-whose-name-is-much-longer-than-the-sidebar-is-wide.adoc";
    std::fs::write(&page, format!("= Page\n\nSee xref:{target}[the target].\n")).unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_problems_for_test(cx)));
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    // The file is row 0 and its first diagnostic row 1.
    let mut row = None;
    for _ in 0..400 {
        cx.update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
        draw(&mut cx);
        row = cx.debug_bounds("problems-row-1");
        if row.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let row = row.expect("a diagnostic row");
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(&mut cx);
    let shown = crate::workspace_view::LAST_TREE_TOOLTIP.with(|last| last.borrow().clone());
    let shown = shown.expect("the row shows a tooltip");
    assert!(shown.contains(target), "{shown}");
}

#[gpui::test]
fn palette_hides_visual_commands_in_source_mode(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n";
    let (app, _, _visual, id, mut cx) = visual_workspace(text, cx);
    let offered = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            crate::workspace_view::palette_commands(&app.read(cx).engine)
                .iter()
                .map(|spec| spec.id)
                .collect::<Vec<_>>()
        })
    };
    assert!(offered(&mut cx).contains(&ids::EDIT_TOGGLE_STRONG));
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.engine
                .invoke(ids::VIEW_SHOW_SOURCE, CommandArgs::Document(id))
                .unwrap();
        });
    });
    cx.run_until_parked();
    let source = offered(&mut cx);
    // Bold works in the source editor too; lists are the visual editor's alone.
    assert!(source.contains(&ids::EDIT_TOGGLE_STRONG));
    assert!(!source.contains(&ids::EDIT_TOGGLE_BULLET_LIST));
    assert!(source.contains(&ids::VIEW_SHOW_VISUAL));
}

#[gpui::test]
fn marks_toggle_in_the_source_editor(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n\nSome plain words.\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let plain = SourceRange::new(13, 18);
    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.reveal(plain, window, cx)));
    cx.run_until_parked();

    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words.\n"
    );
    // The word stays selected, so pressing again takes the mark off.
    let selection = cx.update(|_, cx| editor.read(cx).selection(cx));
    assert_eq!(selection, 14..19);
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nSome plain words.\n");

    cx.simulate_keystrokes("secondary-i");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome _plain_ words.\n"
    );
    // One undo, through the engine, as for any edit.
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "= Page\n\nSome plain words.\n");
}

/// Cmd-/ (Ctrl-/ elsewhere) comments out the lines the selection touches and back (#722).
#[gpui::test]
fn line_comments_toggle_in_the_source_editor(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    let text = "= Page\n\nFirst line.\nSecond line.\n";
    std::fs::write(&page, text).unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    // From inside the first line to inside the second.
    let both = SourceRange::new(10, 25);
    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.reveal(both, window, cx)));
    cx.run_until_parked();

    cx.simulate_keystrokes("secondary-/");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\n// First line.\n// Second line.\n"
    );
    // The selection moves with the text, so pressing again takes the comments out.
    let selection = cx.update(|_, cx| editor.read(cx).selection(cx));
    assert_eq!(selection, 13..31);
    cx.simulate_keystrokes("secondary-/");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), text);

    // One undo, through the engine, takes back the last toggle.
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\n// First line.\n// Second line.\n"
    );
}

#[gpui::test]
fn inserts_work_in_the_source_editor(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n\nSee the guide.\n").unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());

    // Insert Link wraps the selection, leaving the caret where the target goes.
    let guide = SourceRange::new(16, 21);
    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.reveal(guide, window, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-shift-l");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSee the link:[guide].\n"
    );
    assert_eq!(cx.update(|_, cx| editor.read(cx).selection(cx)), 21..21);

    // Insert Table, from the end of the page, selects the first header cell to type over.
    let end = SourceRange::new(29, 29);
    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.reveal(end, window, cx)));
    cx.run_until_parked();
    cx.dispatch_action(crate::editor::bindings::InsertTable);
    cx.run_until_parked();
    let text = text_of(&app, id, &mut cx);
    assert!(
        text.ends_with(".\n\n|===\n|Column 1 |Column 2\n\n| |\n| |\n|===\n"),
        "{text}"
    );
    let selection = cx.update(|_, cx| editor.read(cx).selection(cx));
    assert_eq!(&text[selection], "Column 1");
}

#[gpui::test]
fn export_from_the_palette_writes_a_pdf(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n\nExported from the palette.\n").unwrap();
    let output = directory.path().join("exported.pdf");
    let mut engine = Engine::new(Settings::default());
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);

    cx.simulate_keystrokes("secondary-shift-p");
    cx.run_until_parked();
    cx.simulate_input("Export Page to PDF");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let result = finish_export(&app, &events, &output, &mut cx);
    assert!(result.is_ok(), "{result:?}");
    assert!(std::fs::read(&output).unwrap().starts_with(b"%PDF-"));
}

#[gpui::test]
fn palette_commands_reach_the_workspace(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    let visible = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| app.read(cx).engine.preview_layout().visible)
    };
    assert!(!visible(&mut cx));
    cx.simulate_keystrokes("secondary-shift-p");
    cx.run_until_parked();
    cx.simulate_input("Toggle Preview");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        visible(&mut cx),
        "the palette's command reached the workspace"
    );
}

#[gpui::test]
fn quick_open_opens_the_page_chosen(cx: &mut TestAppContext) {
    init(cx);
    let root = fixture("antora-multi-component");
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let index = root.join("alpha/modules/ROOT/pages/index.adoc");
    let (_workspace, mut cx) = workspace_window(&app, vec![index], cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-p");
    cx.run_until_parked();
    // The component, from the resource id, and the start of the file name: no row's text
    // holds this as typed, so only the engine's matching finds it.
    cx.simulate_input("beta refer");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let (active, preview) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.active().unwrap();
        (
            engine.document(id).unwrap().path.clone(),
            engine.is_preview(adoc_engine::TabItem::Document(id)),
        )
    });
    assert_eq!(active, root.join("beta/modules/api/pages/reference.adoc"));
    assert!(!preview, "a page chosen by name opens as an ordinary tab");
}

#[gpui::test]
fn the_last_session_comes_back_with_its_tabs_modes_carets_and_preview(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(pages.path());
    let page = |name: &str| root.join(format!("{name}.adoc"));
    for name in ["one", "two", "three"] {
        std::fs::write(page(name), format!("= Page {name}\n\nSome text.\n")).unwrap();
    }
    {
        let app = app_with(Engine::new(settings_in(config.path())), cx);
        let files = vec![page("three"), page("two")];
        let (workspace, mut cx) = workspace_window(&app, files, &mut *cx);
        cx.run_until_parked();
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.invoke(
                    ids::WORKSPACE_OPEN_FOLDER,
                    CommandArgs::Path(root.clone()),
                    cx,
                )
                .unwrap();
                let two = app.engine.document_for_path(&page("two")).unwrap();
                app.invoke(ids::VIEW_SHOW_VISUAL, CommandArgs::Document(two), cx)
                    .unwrap();
                app.invoke(ids::VIEW_TOGGLE_PREVIEW, CommandArgs::None, cx)
                    .unwrap();
            });
        });
        cx.run_until_parked();
        // The caret in the source page, which is then the active one.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_at(
                    &page("three"),
                    SourceRange::new(9, 9),
                    adoc_engine::OpenDisposition::Persistent,
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| workspace.read(cx).write_session(cx));
    }

    // Launched with nothing to open.
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();
    let (roots, tabs, two, active, visible) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let tabs: Vec<PathBuf> = workspace
            .read(cx)
            .tab_items(cx)
            .into_iter()
            .map(|item| {
                engine
                    .document(item.document().unwrap())
                    .unwrap()
                    .path
                    .clone()
            })
            .collect();
        let two = engine.document_for_path(&page("two")).unwrap();
        let active = engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone();
        (
            engine.roots().to_vec(),
            tabs,
            two,
            active,
            engine.preview_layout().visible,
        )
    });
    assert_eq!(roots, std::slice::from_ref(&root));
    assert_eq!(tabs, [page("three"), page("two")]);
    assert_eq!(active, page("three"));
    assert!(visible);
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.editor_mode(two)),
        adoc_engine::EditorMode::Visual
    );
    assert!(cx.update(|_, cx| workspace.read(cx).visual_for_test(two).is_some()));
    assert_eq!(caret(&workspace, &mut cx), 9);
}

#[gpui::test]
fn open_recent_opens_the_folder_chosen(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let folders = tempfile::tempdir().unwrap();
    let folder = |name: &str| adoc_index::normalize_path(&folders.path().join(name));
    for name in ["alpha", "beta"] {
        std::fs::create_dir(folder(name)).unwrap();
    }
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for name in ["alpha", "beta"] {
                app.invoke(
                    ids::WORKSPACE_OPEN_FOLDER,
                    CommandArgs::Path(folder(name)),
                    cx,
                )
                .unwrap();
            }
        });
    });
    cx.run_until_parked();
    cx.dispatch_action(crate::editor::bindings::OpenRecent);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_input("alpha");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.roots().to_vec()),
        [folder("alpha")]
    );
}

#[gpui::test]
fn new_page_makes_the_page_opens_it_and_lists_it_in_the_navigation(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let root = adoc_index::normalize_path(directory.path());
    cx.dispatch_action(crate::editor::bindings::NewPage);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_input("Release Notes");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    let page = root.join("alpha/modules/ROOT/pages/release-notes.adoc");
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Release Notes\n");
    let active = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert_eq!(active, page);
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .tree_rows_for_test(adoc_engine::SidebarPanel::Navigation, cx)
                .iter()
                .any(|row| row.contains("Release Notes") || row.contains("release-notes"))
        })
    }));
}

#[gpui::test]
fn new_module_dialog_validates_live(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let root = adoc_index::normalize_path(directory.path());
    cx.dispatch_action(crate::editor::bindings::NewModule);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));

    // A name the component version has already is refused as it is typed.
    cx.simulate_input("ROOT");
    cx.run_until_parked();
    assert!(cx.debug_bounds("new-module-problem").is_some());
    assert!(cx.debug_bounds("new-module-folder").is_none());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        cx.update(gpui_component::WindowExt::has_active_dialog),
        "refused, the dialog stays open"
    );

    // A new name shows the folder it makes, and Create makes it and opens its index page.
    for _ in 0.."ROOT".len() {
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_input("security");
    cx.run_until_parked();
    assert!(cx.debug_bounds("new-module-folder").is_some());
    assert!(cx.debug_bounds("new-module-problem").is_none());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    let index = root.join("alpha/modules/security/pages/index.adoc");
    assert!(index.is_file());
    let active = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert_eq!(active, index);
    assert!(std::fs::read_to_string(root.join("alpha/antora.yml"))
        .unwrap()
        .ends_with("- modules/ROOT/nav.adoc\n- modules/security/nav.adoc\n"));
}

#[gpui::test]
fn palette_commands_reach_the_visual_editor(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("plain").unwrap();
    place_caret(&visual, start, &mut cx);
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.select(start, start + 5, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-shift-p");
    cx.run_until_parked();
    cx.simulate_input("Bold");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words.\n"
    );
}

/// Clicks the element tagged with `selector`.
fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_menu_button_opens_into_the_menus(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("app-menu-File").is_none());

    // The button opens the first menu and shows every menu's name in its place.
    click("app-menu", &mut cx);
    assert!(cx.debug_bounds("app-menu").is_none());
    for selector in [
        "app-menu-File",
        "app-menu-Edit",
        "app-menu-Format",
        "app-menu-View",
        "app-menu-Go",
        "app-menu-Git",
        "app-menu-Export",
        "app-menu-Help",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "{selector} is not shown"
        );
    }

    // Another name opens its menu; choosing an item runs it and folds the menus away.
    click("app-menu-View", &mut cx);
    let steps = cx.update(|_, cx| {
        let menus = crate::menus::menus(&app.read(cx).engine);
        let view = menus.iter().find(|menu| menu.name == "View").unwrap();
        view.items
            .iter()
            .filter(|item| matches!(item, crate::menus::Item::Action { .. }))
            .position(|item| {
                matches!(item, crate::menus::Item::Action { label, .. } if label == "Toggle Preview")
            })
            .unwrap()
    });
    let visible = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| app.read(cx).engine.preview_layout().visible)
    };
    assert!(!visible(&mut cx));
    for _ in 0..=steps {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(visible(&mut cx), "the menu's command reached the workspace");
    assert!(cx.debug_bounds("app-menu").is_some());
    assert!(cx.debug_bounds("app-menu-View").is_none());
}

/// Chooses File › Open Folder… in the ☰ menu by keys, answers the picker with `folder` and
/// says whether the picker was shown.
fn open_folder_from_the_menu(
    app: &Entity<AppState>,
    folder: &Path,
    cx: &mut VisualTestContext,
) -> bool {
    let steps = cx.update(|_, cx| {
        let menus = crate::menus::menus(&app.read(cx).engine);
        let file = menus.iter().find(|menu| menu.name == "File").unwrap();
        file.items
            .iter()
            .filter_map(|item| match item {
                crate::menus::Item::Action {
                    label,
                    disabled: false,
                    ..
                } => Some(label.to_string()),
                _ => None,
            })
            .position(|label| label.starts_with("Open Folder"))
            .unwrap()
            + 1
    });
    click("app-menu", cx);
    cx.simulate_keystrokes(&vec!["down"; steps].join(" "));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    if !cx.did_prompt_for_paths() {
        return false;
    }
    let folder = folder.to_path_buf();
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![folder])
    });
    settle_engine(app, cx);
    true
}

/// #824: Open Folder from the ☰ menu's File menu asks the system for a folder and opens the one
/// chosen, whatever had focus: a page, nothing after every tab was closed, or nothing at all.
#[gpui::test]
fn open_folder_from_the_menu_opens_the_folder_chosen(cx: &mut TestAppContext) {
    init(cx);
    let first = tempfile::tempdir().unwrap();
    let page = first.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let folders: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let chosen: Vec<PathBuf> = folders
        .iter()
        .map(|dir| adoc_index::normalize_path(dir.path()))
        .collect::<Vec<_>>();
    let roots = |app: &Entity<AppState>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| app.read(cx).engine.roots().to_vec())
    };

    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![first.path().to_path_buf()])
        .unwrap();
    let app = app_with(engine, cx);
    let (_workspace, mut window) = workspace_window(&app, vec![page], cx);
    settle_engine(&app, &mut window);
    assert!(
        open_folder_from_the_menu(&app, &chosen[0], &mut window),
        "with a page open"
    );
    assert_eq!(roots(&app, &mut window), vec![chosen[0].clone()]);

    window.dispatch_action(crate::editor::bindings::CloseAll);
    settle_engine(&app, &mut window);
    assert!(
        open_folder_from_the_menu(&app, &chosen[1], &mut window),
        "after every tab was closed"
    );
    assert_eq!(roots(&app, &mut window), vec![chosen[1].clone()]);

    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut window) = workspace_window(&app, Vec::new(), cx);
    window.run_until_parked();
    assert!(
        open_folder_from_the_menu(&app, &chosen[2], &mut window),
        "with nothing open"
    );
    assert_eq!(roots(&app, &mut window), vec![chosen[2].clone()]);
}

/// #824: when the system's folder picker cannot open (on Linux, no xdg-desktop-portal file
/// chooser), Open Folder says why and takes the folder's path as typed.
#[gpui::test]
fn a_folder_picker_that_cannot_open_asks_for_the_path(cx: &mut TestAppContext) {
    init(cx);
    let chosen = tempfile::tempdir().unwrap();
    let chosen_path = adoc_index::normalize_path(chosen.path());
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();

    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.folder_picked(
                crate::pickers::Picked::Failed("no file chooser".into()),
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("open-folder-typed").is_some());
    // Nothing typed keeps the dialog open.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("open-folder-typed").is_some());

    cx.simulate_input(&chosen_path.display().to_string());
    cx.simulate_keystrokes("enter");
    settle_engine(&app, &mut cx);
    assert!(cx.debug_bounds("open-folder-typed").is_none());
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.roots().to_vec()),
        vec![chosen_path]
    );
}

#[gpui::test]
fn menu_commands_reach_the_visual_editor(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome plain words.\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    let start = text.find("plain").unwrap();
    place_caret(&visual, start, &mut cx);
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.select(start, start + 5, cx)));
    cx.run_until_parked();
    click("app-menu", &mut cx);
    click("app-menu-Format", &mut cx);
    // Bold is the Format menu's first item.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome *plain* words.\n"
    );
}

/// A workspace window with tabs for four pages, `a.adoc` to `d.adoc`, in that order.
fn four_tabs(
    dir: &Path,
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
    Vec<adoc_engine::DocumentId>,
) {
    init(cx);
    let files: Vec<PathBuf> = ["a", "b", "c", "d"]
        .iter()
        .map(|name| {
            let path = dir.join(format!("{name}.adoc"));
            std::fs::write(&path, format!("= {name}\n")).unwrap();
            path
        })
        .collect();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, files, cx);
    cx.run_until_parked();
    let ids = tab_documents(&app, &mut cx);
    assert_eq!(ids.len(), 4);
    (app, workspace, cx, ids)
}

fn tab_documents(
    app: &Entity<AppState>,
    cx: &mut VisualTestContext,
) -> Vec<adoc_engine::DocumentId> {
    cx.update(|_, cx| app.read(cx).engine.documents().map(|d| d.id).collect())
}

fn click_selector(selector: &'static str, button: gpui::MouseButton, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no element {selector}"));
    cx.simulate_mouse_down(bounds.center(), button, gpui::Modifiers::none());
    cx.simulate_mouse_up(bounds.center(), button, gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn tabs_close_from_their_buttons_menu_and_keys(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, workspace, mut cx, ids) = four_tabs(dir.path(), cx);
    let [a, b, c, d] = ids[..] else {
        unreachable!()
    };

    // Each tab's X closes that tab.
    click_selector("tab-close-1", gpui::MouseButton::Left, &mut cx);
    assert_eq!(tab_documents(&app, &mut cx), vec![a, c, d]);
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 3);

    // The menu acts on the tab right-clicked, not the active one: Close Right on `a`.
    // Close, Close Others, then Close Right: Close Left is disabled on the first tab, and skipped.
    click_selector("editor-tab-0", gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("down down down enter");
    cx.run_until_parked();
    assert_eq!(tab_documents(&app, &mut cx), vec![a]);

    // The keys act on the active tab: Close Others keeps it; Close All closes the rest.
    let _ = (b, c, d);
    let [e, f] = open_more(&app, dir.path(), &["e", "f"], &mut cx)[..] else {
        unreachable!()
    };
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.engine.set_active(e);
            app.drain(cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-alt-t");
    cx.run_until_parked();
    assert_eq!(tab_documents(&app, &mut cx), vec![e]);
    let _ = f;
    cx.simulate_keystrokes("secondary-k secondary-w");
    cx.run_until_parked();
    assert!(tab_documents(&app, &mut cx).is_empty());
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 0);
}

fn tab_items(app: &Entity<AppState>, cx: &mut VisualTestContext) -> Vec<TabItem> {
    cx.update(|_, cx| app.read(cx).engine.tab_order().to_vec())
}

fn activate_document(
    app: &Entity<AppState>,
    id: adoc_engine::DocumentId,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.engine.set_active(id);
            app.drain(cx);
        })
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_tab_dragged_to_the_front_stays_there(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, _workspace, mut cx, ids) = four_tabs(dir.path(), cx);
    let [a, b, c, d] = ids[..]
        .iter()
        .map(|id| TabItem::Document(*id))
        .collect::<Vec<_>>()[..]
    else {
        unreachable!()
    };
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let front = cx.debug_bounds("editor-tab-0").expect("a tab").center();
    drag_to("editor-tab-2", front, &mut cx);
    assert_eq!(tab_items(&app, &mut cx), [c, a, b, d]);
    // The strip draws the new order.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let first = cx.debug_bounds("editor-tab-0").unwrap();
    let second = cx.debug_bounds("editor-tab-1").unwrap();
    assert!(first.left() < second.left());

    // Close Left from it closes nothing.
    activate_document(&app, c.document().unwrap(), &mut cx);
    cx.simulate_keystrokes("secondary-k e");
    cx.run_until_parked();
    assert_eq!(tab_items(&app, &mut cx), [c, a, b, d]);
}

#[gpui::test]
fn a_pinned_tab_has_no_close_button_and_survives_close_all(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, _workspace, mut cx, ids) = four_tabs(dir.path(), cx);
    let c = ids[2];
    activate_document(&app, c, &mut cx);
    cx.dispatch_action(crate::editor::bindings::PinTab);
    cx.run_until_parked();
    assert_eq!(tab_items(&app, &mut cx)[0], TabItem::Document(c));
    assert!(cx.update(|_, cx| app.read(cx).engine.is_pinned(c)));

    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("tab-close-0").is_none(),
        "a pinned tab has no X"
    );
    assert!(cx.debug_bounds("tab-unpin-0").is_some());
    assert!(cx.debug_bounds("tab-close-1").is_some());

    cx.simulate_keystrokes("secondary-k secondary-w");
    cx.run_until_parked();
    assert_eq!(tab_items(&app, &mut cx), [TabItem::Document(c)]);

    // Its pin unpins it, and it closes with everything else.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click_selector("tab-unpin-0", gpui::MouseButton::Left, &mut cx);
    assert!(!cx.update(|_, cx| app.read(cx).engine.is_pinned(c)));
    cx.simulate_keystrokes("secondary-k secondary-w");
    cx.run_until_parked();
    assert!(tab_items(&app, &mut cx).is_empty());
}

#[gpui::test]
fn a_tab_copies_its_path_and_reveals_its_page_in_navigation(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = drag_workspace("index.adoc", cx);
    let root = adoc_index::normalize_path(directory.path());
    let index = root.join("alpha/modules/ROOT/pages/index.adoc");
    let item = cx.update(|_, cx| app.read(cx).engine.active_item().unwrap());
    let copied = |relative: bool, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.copy_tab_path(item, relative, cx)
            })
        });
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .unwrap()
    };
    assert_eq!(copied(false, &mut cx), index.display().to_string());
    assert_eq!(
        copied(true, &mut cx),
        Path::new("alpha/modules/ROOT/pages/index.adoc")
            .display()
            .to_string()
    );

    let revealed = cx.update(|_, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.reveal_tab_in_navigation(item, cx)
        })
    });
    assert!(revealed);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .selected_row_for_test(adoc_engine::SidebarPanel::Navigation, cx)
        })
        .as_deref(),
        Some("Home")
    );

    // A page its component's navigation does not list has nowhere to be revealed. (Beta has no
    // navigation file, so the panel lists its pages instead.)
    let extra = root.join("alpha/modules/ROOT/pages/extra.adoc");
    std::fs::write(&extra, "= Extra\n").unwrap();
    let unlisted = cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.engine
                .open_item(&extra, adoc_engine::OpenDisposition::Persistent)
                .unwrap()
        })
    });
    assert!(!cx.update(|_, cx| workspace.read(cx).can_reveal_in_navigation(unlisted, cx)));
    assert!(cx.update(|_, cx| workspace.read(cx).can_reveal_in_navigation(item, cx)));
}

#[gpui::test]
fn closing_tabs_with_unsaved_changes_asks_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (app, _workspace, mut cx, ids) = four_tabs(dir.path(), cx);
    for id in [ids[1], ids[2]] {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.invoke(
                    ids::EDIT_INSERT_TEXT,
                    CommandArgs::Text {
                        id,
                        range: SourceRange::new(0, 0),
                        text: "x".to_owned(),
                    },
                    cx,
                )
                .unwrap();
            })
        });
    }
    cx.run_until_parked();

    // Close Clean leaves the unsaved tabs without asking.
    cx.simulate_keystrokes("secondary-k u");
    cx.run_until_parked();
    assert_eq!(tab_documents(&app, &mut cx), vec![ids[1], ids[2]]);

    // Close All asks once about both; cancelling keeps them, confirming closes them.
    cx.simulate_keystrokes("secondary-k secondary-w");
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(tab_documents(&app, &mut cx), vec![ids[1], ids[2]]);
    cx.simulate_keystrokes("secondary-k secondary-w");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(tab_documents(&app, &mut cx).is_empty());
}

#[gpui::test]
fn the_tab_bar_s_arrows_go_back_and_forward(cx: &mut TestAppContext) {
    init(cx);
    let root = fixture("antora-multi-component");
    let page = root.join("alpha/modules/ROOT/pages/index.adoc");
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let (document, offset) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.active().unwrap();
        let text = &engine.document(id).unwrap().parsed().text;
        (id, text.find("xref:beta::index.adoc").unwrap() + 6)
    });
    cx.update(|window, cx| {
        crate::workspace_view::follow_link(app.clone(), document, offset, window, cx);
    });
    cx.run_until_parked();
    let followed = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    assert_ne!(followed, document);

    click_selector("tab-bar-back", gpui::MouseButton::Left, &mut cx);
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.active()),
        Some(document)
    );
    click_selector("tab-bar-forward", gpui::MouseButton::Left, &mut cx);
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.active()),
        Some(followed)
    );
}

fn open_more(
    app: &Entity<AppState>,
    dir: &Path,
    names: &[&str],
    cx: &mut VisualTestContext,
) -> Vec<adoc_engine::DocumentId> {
    let ids = names
        .iter()
        .map(|name| {
            let path = dir.join(format!("{name}.adoc"));
            std::fs::write(&path, format!("= {name}\n")).unwrap();
            cx.update(|_, cx| {
                app.update(cx, |app, cx| {
                    match app.invoke(ids::DOCUMENT_OPEN, CommandArgs::Path(path), cx) {
                        Ok(adoc_engine::CommandOutcome::Opened(id)) => id,
                        other => panic!("{other:?}"),
                    }
                })
            })
        })
        .collect();
    cx.run_until_parked();
    ids
}

#[gpui::test]
fn saving_over_a_change_on_disk_asks_to_reload_or_overwrite(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&dir.path().join("page.adoc"));
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let edit = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.invoke(
                    ids::EDIT_INSERT_TEXT,
                    CommandArgs::Text {
                        id,
                        range: SourceRange::new(0, 0),
                        text: "mine ".to_owned(),
                    },
                    cx,
                )
                .unwrap();
            })
        });
        cx.run_until_parked();
    };

    // Reload takes the version on disk.
    edit(&mut cx);
    std::fs::write(&page, "= Theirs\n").unwrap();
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    click_selector("save-conflict-reload", gpui::MouseButton::Left, &mut cx);
    assert_eq!(document_text(&app, &mut cx), "= Theirs\n");
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Theirs\n");

    // Overwrite writes the buffer over it.
    edit(&mut cx);
    std::fs::write(&page, "= Theirs again\n").unwrap();
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    click_selector("save-conflict-overwrite", gpui::MouseButton::Left, &mut cx);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "mine = Theirs\n");
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
}

/// A copy of the `preview-tabs` fixture's pages.
fn browsing_pages() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(fixture("preview-tabs")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), directory.path().join(entry.file_name())).unwrap();
    }
    directory
}

fn browsing_page(directory: &tempfile::TempDir, name: &str) -> PathBuf {
    adoc_index::normalize_path(&directory.path().join(format!("{name}.adoc")))
}

fn open_as(
    workspace: &Entity<WorkspaceView>,
    path: &Path,
    disposition: adoc_engine::OpenDisposition,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(path, SourceRange::default(), disposition, window, cx);
        });
    });
    cx.run_until_parked();
}

fn browse_to(workspace: &Entity<WorkspaceView>, path: &Path, cx: &mut VisualTestContext) {
    open_as(workspace, path, adoc_engine::OpenDisposition::Preview, cx);
}

/// The file names of the tabs, in order, with `*` after a preview tab's.
fn tab_names(
    app: &Entity<AppState>,
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        workspace
            .read(cx)
            .tab_documents(cx)
            .into_iter()
            .map(|id| {
                let name = engine.document(id).unwrap().path.file_stem().unwrap();
                let mark = if engine.is_preview(id) { "*" } else { "" };
                format!("{}{mark}", name.to_string_lossy())
            })
            .collect()
    })
}

fn double_click(selector: &'static str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let position = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_mouse_move(position, None, gpui::Modifiers::none());
    for count in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: gpui::Modifiers::none(),
            click_count: count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: gpui::Modifiers::none(),
            click_count: count,
        });
    }
    cx.run_until_parked();
}

#[gpui::test]
fn sidebar_selection_shows_one_preview_tab(cx: &mut TestAppContext) {
    init(cx);
    let root = fixture("antora-single-component");
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    // The component is row 0, and its navigation Home and Authentication rows 1 and 2.
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("nav-row-2").is_some()
    }));
    click("nav-row-1", &mut cx);
    click("nav-row-2", &mut cx);
    assert_eq!(tab_names(&app, &workspace, &mut cx), ["authentication*"]);

    // A double-click browses to the page, replacing the preview, and keeps it open.
    double_click("nav-row-1", &mut cx);
    assert_eq!(tab_names(&app, &workspace, &mut cx), ["index"]);
    click("nav-row-2", &mut cx);
    assert_eq!(
        tab_names(&app, &workspace, &mut cx),
        ["index", "authentication*"]
    );
    click("nav-row-1", &mut cx);
    assert_eq!(
        tab_names(&app, &workspace, &mut cx),
        ["index", "authentication*"],
        "browsing to an open page only activates it"
    );
}

#[gpui::test]
fn typing_keeps_a_preview_tab_open(cx: &mut TestAppContext) {
    init(cx);
    let pages = browsing_pages();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    browse_to(&workspace, &browsing_page(&pages, "installation"), &mut cx);
    assert_eq!(tab_names(&app, &workspace, &mut cx), ["installation*"]);
    cx.simulate_input("x");
    cx.run_until_parked();
    browse_to(&workspace, &browsing_page(&pages, "configuration"), &mut cx);
    browse_to(
        &workspace,
        &browsing_page(&pages, "troubleshooting"),
        &mut cx,
    );
    assert_eq!(
        tab_names(&app, &workspace, &mut cx),
        ["installation", "troubleshooting*"]
    );
}

#[gpui::test]
fn preview_tabs_are_marked_and_kept_by_a_double_click(cx: &mut TestAppContext) {
    init(cx);
    let pages = browsing_pages();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    browse_to(&workspace, &browsing_page(&pages, "installation"), &mut cx);
    double_click("editor-tab-0", &mut cx);
    assert_eq!(tab_names(&app, &workspace, &mut cx), ["installation"]);
    let kept = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    browse_to(&workspace, &browsing_page(&pages, "configuration"), &mut cx);
    assert_eq!(
        tab_names(&app, &workspace, &mut cx),
        ["installation", "configuration*"]
    );
    let id = cx.update(|_, cx| {
        app.read(cx)
            .engine
            .document_for_path(&browsing_page(&pages, "installation"))
    });
    assert_eq!(id, Some(kept), "kept without reopening");

    // The preview tab, second, says what it is.
    let tab = cx.debug_bounds("editor-tab-1").expect("a tab");
    cx.simulate_mouse_move(tab.center(), None, gpui::Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("preview-tab-tooltip").is_some(),
        "a preview tab says what it is"
    );
}

#[gpui::test]
fn keep_open_runs_from_the_palette(cx: &mut TestAppContext) {
    init(cx);
    let pages = browsing_pages();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    browse_to(&workspace, &browsing_page(&pages, "installation"), &mut cx);
    cx.simulate_keystrokes("secondary-shift-p");
    cx.run_until_parked();
    cx.simulate_input("Keep Open");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(tab_names(&app, &workspace, &mut cx), ["installation"]);
}

#[gpui::test]
fn a_replaced_preview_keeps_its_tab_position(cx: &mut TestAppContext) {
    init(cx);
    let pages = browsing_pages();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) =
        workspace_window(&app, vec![browsing_page(&pages, "introduction")], cx);
    cx.run_until_parked();
    browse_to(&workspace, &browsing_page(&pages, "installation"), &mut cx);
    open_as(
        &workspace,
        &browsing_page(&pages, "troubleshooting"),
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    browse_to(&workspace, &browsing_page(&pages, "configuration"), &mut cx);
    assert_eq!(
        tab_names(&app, &workspace, &mut cx),
        ["introduction", "configuration*", "troubleshooting"]
    );
    let active = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        workspace
            .active_editor_for_test()
            .map(|editor| editor.read(cx).document())
    });
    let configuration = cx.update(|_, cx| {
        app.read(cx)
            .engine
            .document_for_path(&browsing_page(&pages, "configuration"))
    });
    assert_eq!(active, configuration);
}

#[gpui::test]
fn without_preview_tabs_every_page_stays_open(cx: &mut TestAppContext) {
    init(cx);
    let pages = browsing_pages();
    let mut settings = Settings::default();
    settings.editor.preview_tabs = false;
    let app = app_with(Engine::new(settings), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    browse_to(&workspace, &browsing_page(&pages, "installation"), &mut cx);
    browse_to(&workspace, &browsing_page(&pages, "configuration"), &mut cx);
    assert_eq!(
        tab_names(&app, &workspace, &mut cx),
        ["installation", "configuration"]
    );
}

/// A workspace window on a copy of the `sidebar-expansion` fixture, its trees drawn.
fn expansion_workspace(
    settings: Settings,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    copy_tree(&fixture("sidebar-expansion"), directory.path());
    let root = adoc_index::normalize_path(directory.path());
    let app = app_with(Engine::new(settings), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("nav-row-1").is_some()
    }));
    (directory, app, workspace, cx)
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &to.join(entry.file_name()));
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

fn rows(
    workspace: &Entity<WorkspaceView>,
    panel: adoc_engine::SidebarPanel,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| workspace.read(cx).tree_rows_for_test(panel, cx))
}

const NAV_AT_TWO: [&str; 10] = [
    "Guide 2.0 +",
    "  Home +",
    "    Install -",
    "    Install",
    "  FAQ",
    "Guide 1.0 +",
    "  Home +",
    "    Install -",
    "    Install",
    "  FAQ",
];

#[gpui::test]
fn sidebar_trees_open_two_levels_by_default(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    let (_directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    assert_eq!(rows(&workspace, Navigation, &mut cx), NAV_AT_TWO);
    // Component, then module, open; the families show, their resources do not.
    let modules = rows(&workspace, Modules, &mut cx);
    assert!(
        modules.iter().all(|row| row.matches("  ").count() <= 2),
        "{modules:#?}"
    );
    assert!(
        modules
            .iter()
            .any(|row| row.starts_with("    page") && row.ends_with('-')),
        "{modules:#?}"
    );
}

#[gpui::test]
fn sidebar_depth_follows_the_settings(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    // Opening the folder reloads the settings, so they come from a file.
    let settings_directory = tempfile::tempdir().unwrap();
    let user = settings_directory.path().join("settings.toml");
    std::fs::write(
        &user,
        "[sidebar.navigation]\ndefault_expansion = \"all\"\n\n\
         [sidebar.modules]\ndefault_expansion = 0\n",
    )
    .unwrap();
    let settings = Settings::load(Some(&user), None).unwrap();
    let (_directory, _app, workspace, mut cx) = expansion_workspace(settings, cx);
    let navigation = rows(&workspace, Navigation, &mut cx);
    assert!(
        navigation.contains(&"      Linux".to_owned()),
        "{navigation:#?}"
    );
    assert_eq!(
        rows(&workspace, Modules, &mut cx),
        ["Guide 2.0 -", "Guide 1.0 -"]
    );
}

#[gpui::test]
fn a_collapsed_branch_survives_a_rebuild(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::Navigation;
    let (directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    // Row 6 is version 1.0's Home.
    click("nav-row-6", &mut cx);
    let mut want: Vec<String> = NAV_AT_TWO.iter().map(|row| (*row).to_owned()).collect();
    want[6] = "  Home -".to_owned();
    want.drain(7..9);
    assert_eq!(rows(&workspace, Navigation, &mut cx), want);

    // A navigation entry added before it, the catalogue rebuilt: still closed.
    let nav = directory.path().join("guide-1.0/modules/ROOT/nav.adoc");
    let text = std::fs::read_to_string(&nav).unwrap();
    std::fs::write(&nav, format!("* xref:faq.adoc[First]\n{text}")).unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let _ = app.invoke(ids::WORKSPACE_REINDEX, CommandArgs::None, cx);
        })
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        rows(&workspace, Navigation, cx).contains(&"  First".to_owned())
    }));
    let rows = rows(&workspace, Navigation, &mut cx);
    assert!(rows.contains(&"  Home -".to_owned()), "{rows:#?}");
    assert!(
        rows.contains(&"  Home +".to_owned()),
        "2.0's Home is its own: {rows:#?}"
    );
}

/// Drains until the engine has had nothing to do for 400 ms, so that what the watcher saw of the
/// test's own setup is applied, then gives what the engine announces from here on.
fn quiet_events(
    app: &Entity<AppState>,
    cx: &mut VisualTestContext,
) -> std::sync::mpsc::Receiver<EngineEvent> {
    let mut quiet = std::time::Instant::now();
    assert!(drain_until(app, cx, |cx| {
        if cx.update(|_, cx| app.read(cx).engine.has_pending()) {
            quiet = std::time::Instant::now();
        }
        quiet.elapsed() > std::time::Duration::from_millis(400)
    }));
    cx.update(|_, cx| app.update(cx, |app, _| app.engine.subscribe()))
}

/// Navigation follows a navigation file as it changes, with no whole index and no page added
/// (#795): on disk, closed and open, as a page is added to it, and as it is typed in. Branches
/// stay as they were left.
#[gpui::test]
fn navigation_follows_its_files(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::Navigation;
    let (directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let module = adoc_index::normalize_path(directory.path()).join("guide-2.0/modules/ROOT");
    let nav = module.join("nav.adoc");
    // Row 1 is version 2.0's Home, closed here.
    click("nav-row-1", &mut cx);
    let events = quiet_events(&app, &mut cx);
    let mut want = [
        "Guide 2.0 +",
        "  Home -",
        "  FAQ",
        "Guide 1.0 +",
        "  Home +",
        "    Install -",
        "    Install",
        "  FAQ",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(rows(&workspace, Navigation, &mut cx), want);

    // Closed, changed on disk.
    let text = std::fs::read_to_string(&nav).unwrap();
    let text = format!("{}\n* xref:linux.adoc[On disk]\n", text.trim_end());
    std::fs::write(&nav, &text).unwrap();
    want.insert(3, "  On disk".to_owned());
    drain_until(&app, &mut cx, |cx| rows(&workspace, Navigation, cx) == want);
    assert_eq!(rows(&workspace, Navigation, &mut cx), want, "closed");

    // Open with no unsaved edits, changed on disk.
    open_path(
        &workspace,
        &nav,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    let _ = quiet_events(&app, &mut cx);
    std::fs::write(&nav, format!("{text}* xref:linux.adoc[Open]\n")).unwrap();
    want.insert(4, "  Open".to_owned());
    drain_until(&app, &mut cx, |cx| rows(&workspace, Navigation, cx) == want);
    assert_eq!(rows(&workspace, Navigation, &mut cx), want, "open");

    // Typed in.
    let (id, end) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.document_for_path(&nav).unwrap();
        (id, engine.document(id).unwrap().text.len())
    });
    for (at, letter) in "* Typed\n".char_indices() {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.invoke(
                    ids::EDIT_INSERT_TEXT,
                    CommandArgs::Text {
                        id,
                        range: adoc_core::SourceRange::new(end + at, end + at),
                        text: letter.to_string(),
                    },
                    cx,
                )
                .unwrap()
            })
        });
    }
    want.insert(5, "  Typed".to_owned());
    drain_until(&app, &mut cx, |cx| rows(&workspace, Navigation, cx) == want);
    assert_eq!(rows(&workspace, Navigation, &mut cx), want, "typed");

    // A page that is there already, added to the navigation.
    let page = module.join("pages/unlisted.adoc");
    std::fs::write(&page, "= Unlisted\n").unwrap();
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| app.read(cx).engine.can_add_to_nav(&page))
    }));
    let _ = quiet_events(&app, &mut cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.engine.add_to_nav(&page).unwrap();
            cx.notify();
        })
    });
    want.insert(6, "  unlisted.adoc".to_owned());
    drain_until(&app, &mut cx, |cx| rows(&workspace, Navigation, cx) == want);
    assert_eq!(rows(&workspace, Navigation, &mut cx), want, "added");

    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, EngineEvent::WorkspaceIndexed { .. })),
        "the whole workspace was indexed again"
    );
}

#[gpui::test]
fn the_panel_menu_acts_on_its_panel_only(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    let (_directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let modules = rows(&workspace, Modules, &mut cx);
    let tabs = cx.update(|_, cx| workspace.read(cx).tab_count(cx));

    // Right-click a page's row: its own commands (New Page Here…, Rename Page…, Export This
    // Level as PDF…, Export as Single PDF… for an entry with entries under it, Show in Graph,
    // Inspect Impact and, with somewhere to keep deleted files, Delete File…), the branch's
    // Expand Below and Collapse Below, then All of Navigation's, Expand All first.
    let deletes = cx.update(|_, cx| app.read(cx).engine.can_delete_files());
    pick_from_menu("nav-row-1", 9 + usize::from(deletes), &mut cx);
    let navigation = rows(&workspace, Navigation, &mut cx);
    assert!(
        navigation.contains(&"      Linux".to_owned()),
        "{navigation:#?}"
    );
    assert_eq!(
        rows(&workspace, Modules, &mut cx),
        modules,
        "Modules untouched"
    );
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).tab_count(cx)),
        tabs,
        "no page opened"
    );

    // Collapse One Level, twice: Install, then Home. A version's row offers Export as Single
    // PDF…, Expand Below and Collapse Below first.
    for _ in 0..2 {
        click_selector("nav-row-0", gpui::MouseButton::Right, &mut cx);
        cx.simulate_keystrokes("down down down down down down enter");
        cx.run_until_parked();
    }
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        [
            "Guide 2.0 +",
            "  Home -",
            "  FAQ",
            "Guide 1.0 +",
            "  Home -",
            "  FAQ"
        ]
    );

    // Reset to Configured Default.
    click_selector("nav-row-0", gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    assert_eq!(rows(&workspace, Navigation, &mut cx), NAV_AT_TWO);
}

/// #825: the rows that export as one book are a component version with navigation, a titled
/// list or an entry with entries under it, and a module with navigation; a leaf entry and a
/// module without navigation are not.
#[gpui::test]
fn rows_that_export_as_one_book(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let root = adoc_index::normalize_path(directory.path());
    let nav = root.join("guide-2.0/modules/ROOT/nav.adoc");
    let (navigation, families) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        (
            crate::sidebar::navigation(engine),
            crate::sidebar::families(engine),
        )
    });
    let guide = &navigation[0];
    assert_eq!(
        guide.book,
        Some(adoc_engine::ExportTarget::Component {
            name: "guide".to_owned(),
            version: Some("2.0".to_owned()),
        })
    );
    let home = &guide.children[0];
    let install = &home.children[0];
    let linux = &install.children[0];
    let faq = &guide.children[1];
    let text = std::fs::read_to_string(&nav).unwrap();
    let entry = |line: &str| {
        let start = text.find(line).unwrap();
        Some(adoc_engine::ExportTarget::Branch {
            files: vec![nav.clone()],
            entry: Some(SourceRange::new(start, start + line.len())),
        })
    };
    assert_eq!(home.book, entry("* xref:index.adoc[Home]"));
    assert_eq!(install.book, entry("** xref:install.adoc[Install]"));
    assert_eq!((linux.book.as_ref(), faq.book.as_ref()), (None, None));

    let modules = &families[0].children;
    let module = |name: &str| modules.iter().find(|module| module.label == name).unwrap();
    assert_eq!(
        module("ROOT").book,
        Some(adoc_engine::ExportTarget::Branch {
            files: vec![nav.clone()],
            entry: None,
        })
    );
    assert_eq!(module("extra").book, None);
    assert_eq!(
        crate::sidebar::book_file_name("Getting Started: v2 & More", "pdf"),
        "getting-started-v2-more.pdf"
    );
    assert_eq!(crate::sidebar::book_file_name(" -- ", "pdf"), "book.pdf");
}

/// #825: a book's notification says how many pages were left out, and counts as warnings only
/// what is not an information note.
#[test]
fn the_export_message_names_pages_left_out() {
    use adoc_core::DiagnosticSeverity::{Information, Warning};
    let output = PathBuf::from("/out/guide.pdf");
    let note = |severity, message: &str| adoc_engine::ExportDiagnostic {
        severity,
        message: message.to_owned(),
        location: None,
    };
    let summary = |excluded: Vec<PathBuf>, diagnostics| adoc_engine::ExportSummary {
        output: output.clone(),
        pages: 12,
        sources: Vec::new(),
        diagnostics,
        look: None,
        pdf_look: None,
        protected: false,
        excluded,
    };
    let left_out = note(Information, "left out of the book");
    assert_eq!(
        crate::workspace_view::export_message(
            &output,
            &Ok(summary(
                vec![PathBuf::from("a.adoc"), PathBuf::from("b.adoc")],
                vec![
                    left_out.clone(),
                    left_out.clone(),
                    note(Warning, "no image")
                ]
            ))
        ),
        "Exported guide.pdf (12 pages); 2 pages left out (:exclude-export:); 1 warning: no image"
    );
    assert_eq!(
        crate::workspace_view::export_message(
            &output,
            &Ok(summary(vec![PathBuf::from("a.adoc")], vec![left_out]))
        ),
        "Exported guide.pdf (12 pages); 1 page left out (:exclude-export:)"
    );
}

/// #825: Export as Single PDF… on an entry's row asks where to save and writes its branch as
/// one book: the entry's page first, then the pages under it, each once.
#[gpui::test]
fn export_as_single_pdf_writes_the_branch(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let events = cx.update(|_, cx| app.update(cx, |app, _| app.engine.subscribe()));
    let output = directory.path().join("home.pdf");
    // Home's menu: New Page Here…, Rename Page…, Export This Level as PDF…, then this.
    pick_from_menu("nav-row-1", 4, &mut cx);
    let result = finish_export(&app, &events, &output, &mut cx);
    let summary = result.as_ref().expect("the book is written");
    assert!(std::fs::read(&output).unwrap().starts_with(b"%PDF-"));
    let names: Vec<String> = summary
        .sources
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["index.adoc", "install.adoc", "linux.adoc"]);
    assert!(
        crate::workspace_view::export_message(&output, &result).starts_with("Exported home.pdf ("),
        "{}",
        crate::workspace_view::export_message(&output, &result)
    );
}

#[gpui::test]
fn the_panel_space_offers_the_menu_too(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::Navigation;
    let (_directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let last = cx.debug_bounds("nav-row-9").expect("the last row");
    let below = last.bottom_left() + gpui::point(px(20.), px(40.));
    cx.simulate_mouse_down(below, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(below, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    // Collapse All.
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        ["Guide 2.0 -", "Guide 1.0 -"]
    );
}

#[gpui::test]
fn each_panel_keeps_its_branches_when_switching(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    let (_directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    click("nav-row-0", &mut cx);
    let navigation = rows(&workspace, Navigation, &mut cx);
    assert_eq!(navigation[0], "Guide 2.0 -");
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_modules_for_test(cx)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click("families-row-0", &mut cx);
    assert_eq!(rows(&workspace, Modules, &mut cx)[0], "Guide 2.0 -");
    assert_eq!(rows(&workspace, Navigation, &mut cx), navigation);
}

#[gpui::test]
fn collapsing_hands_the_selection_to_the_row_still_shown(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::Navigation;
    let (_directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    // Expand All (after the version's Export as Single PDF…, Expand Below and Collapse Below),
    // then select 2.0's Linux, row 3.
    click_selector("nav-row-0", gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("down down down down enter");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click("nav-row-3", &mut cx);
    let selected = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).selected_row_for_test(Navigation, cx))
    };
    assert_eq!(selected(&mut cx).as_deref(), Some("Linux"));
    // Collapse One Level closes Install, hiding Linux: Install is selected. All is open, so
    // Expand Below is disabled and passed over.
    click_selector("nav-row-0", gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("down down down down down enter");
    cx.run_until_parked();
    assert_eq!(selected(&mut cx).as_deref(), Some("Install"));
    // Collapse All: the version row.
    click_selector("nav-row-0", gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("down down down down down enter");
    cx.run_until_parked();
    assert_eq!(selected(&mut cx).as_deref(), Some("Guide 2.0"));
}

#[gpui::test]
fn the_palette_opens_and_closes_the_panel_shown(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    let (_directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let modules = rows(&workspace, Modules, &mut cx);
    let run = |name: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("secondary-shift-p");
        cx.run_until_parked();
        cx.simulate_input(name);
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    run("Collapse All in Sidebar", &mut cx);
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        ["Guide 2.0 -", "Guide 1.0 -"]
    );
    assert_eq!(rows(&workspace, Modules, &mut cx), modules);

    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_modules_for_test(cx)));
    cx.run_until_parked();
    run("Expand All in Sidebar", &mut cx);
    let expanded = rows(&workspace, Modules, &mut cx);
    assert!(expanded.len() > modules.len(), "{expanded:#?}");
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        ["Guide 2.0 -", "Guide 1.0 -"],
        "Navigation untouched"
    );
}

/// Shift+F10 opens the selected row's menu, as a right-click on it does (#802).
#[gpui::test]
fn shift_f10_opens_the_selected_row_s_menu(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    let (_directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let modules = rows(&workspace, Modules, &mut cx);
    // Clicking the version row, which leads nowhere, focuses the tree and closes the row.
    click("nav-row-0", &mut cx);
    assert_eq!(rows(&workspace, Navigation, &mut cx)[0], "Guide 2.0 -");
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    // Export as Single PDF…, then Expand Below: 2.0 opens to Linux, and 1.0 stays as it was.
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    let navigation = rows(&workspace, Navigation, &mut cx);
    assert_eq!(
        navigation
            .iter()
            .filter(|row| row.as_str() == "      Linux")
            .count(),
        1,
        "{navigation:#?}"
    );
    assert_eq!(navigation[0], "Guide 2.0 +");
    assert_eq!(rows(&workspace, Modules, &mut cx), modules);
}

/// #802: a branch row's Expand Below opens it and every branch under it, and Collapse Below
/// closes them, leaving the rest of the panel alone; a collapse that hides the selected row
/// selects the row above it, and a leaf row has neither item.
#[gpui::test]
fn expand_and_collapse_below_a_row(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::Navigation;
    let (_directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let deletes = usize::from(cx.update(|_, cx| app.read(cx).engine.can_delete_files()));
    // Home's menu: New Page Here…, Rename Page…, Export This Level as PDF…, Export as Single
    // PDF…, Show in Graph, Inspect Impact, Delete File…, then Expand Below and Collapse Below.
    pick_from_menu("nav-row-1", 7 + deletes, &mut cx);
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        [
            "Guide 2.0 +",
            "  Home +",
            "    Install +",
            "      Linux",
            "    Install",
            "  FAQ",
            "Guide 1.0 +",
            "  Home +",
            "    Install -",
            "    Install",
            "  FAQ"
        ]
    );

    cx.update(|window, cx| window.draw(cx).clear(cx));
    click("nav-row-3", &mut cx);
    let selected = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).selected_row_for_test(Navigation, cx))
    };
    assert_eq!(selected(&mut cx).as_deref(), Some("Linux"));
    // Everything under Home is open, so Expand Below is disabled and the keys pass over it.
    pick_from_menu("nav-row-1", 7 + deletes, &mut cx);
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        [
            "Guide 2.0 +",
            "  Home -",
            "  FAQ",
            "Guide 1.0 +",
            "  Home +",
            "    Install -",
            "    Install",
            "  FAQ"
        ]
    );
    assert_eq!(selected(&mut cx).as_deref(), Some("Home"));

    // FAQ, a leaf: New Page Here…, Rename Page…, Export This Level as PDF…, Show in Graph,
    // Inspect Impact, Delete File…, then All of Navigation's Expand All at once.
    pick_from_menu("nav-row-2", 6 + deletes, &mut cx);
    let navigation = rows(&workspace, Navigation, &mut cx);
    assert_eq!(
        navigation
            .iter()
            .filter(|row| row.as_str() == "      Linux")
            .count(),
        2,
        "{navigation:#?}"
    );
}

/// #802: in Files, Expand Below opens a folder and the folders under it as they are listed,
/// passing over excluded ones, and Collapse Below closes them, leaving the other folders open.
#[gpui::test]
fn files_expand_and_collapse_below_a_folder(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, files, mut cx) = files_workspace(cx);
    let docs = root.join("docs");
    let resources = root.join("resources");
    cx.update(|_, cx| files.update(cx, |files, cx| files.expand_below(&root, cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let rows = files_rows(&files, cx);
        rows.contains(&"          index.adoc".to_owned())
            && rows.contains(&"      company-theme.yml".to_owned())
    }));
    let node_modules_open =
        cx.update(|_, cx| files.read(cx).open_below(&root.join("node_modules")));
    assert!(
        !node_modules_open,
        "an excluded folder, not shown, is not opened"
    );

    cx.update(|_, cx| files.update(cx, |files, cx| files.collapse_below(&docs, cx)));
    cx.run_until_parked();
    let (docs_open, modules_open, resources_open) = cx.update(|_, cx| {
        let files = files.read(cx);
        (
            files.open_below(&docs),
            files.open_below(&docs.join("modules")),
            files.open_below(&resources),
        )
    });
    assert!(
        !docs_open && !modules_open,
        "docs and what is under it closed"
    );
    assert!(resources_open, "the other folders stay open");
    let rows = files_rows(&files, &mut cx);
    assert!(rows.contains(&"  docs".to_owned()), "{rows:#?}");
    assert!(rows.contains(&"      company-theme.yml".to_owned()));
}

/// Expand Below in Files stops at its limit, and says so.
#[gpui::test]
fn files_expand_below_stops_at_its_limit(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, files, mut cx) = files_workspace(cx);
    let many = root.join("many");
    for number in 0..=crate::files_view::EXPAND_BELOW_LIMIT {
        std::fs::create_dir_all(many.join(format!("f{number:03}"))).unwrap();
    }
    let notices = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };
    let before = notices(&mut cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.expand_below(&many, cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        notices(cx) > before
    }));
    let open = cx.update(|_, cx| {
        let files = files.read(cx);
        (0..=crate::files_view::EXPAND_BELOW_LIMIT)
            .filter(|number| files.open_below(&many.join(format!("f{number:03}"))))
            .count()
    });
    assert_eq!(open, crate::files_view::EXPAND_BELOW_LIMIT);
}

/// A workspace window on a mixed repository, its Files panel shown and its root listed.
fn files_workspace(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    Entity<crate::files_view::FilesView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    for (path, text) in [
        ("README.md", "# Readme\n"),
        (".adocfoundry.toml", "[editor]\n"),
        ("antora-playbook.yml", "site:\n  title: Docs\n"),
        ("docs/antora.yml", "name: docs\nversion: ~\n"),
        ("docs/modules/ROOT/pages/index.adoc", "= Index\n"),
        (
            "resources/themes/company-theme.yml",
            "base:\n  font-size: 10\n",
        ),
        ("node_modules/pad/index.js", "\n"),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    std::fs::write(root.join("blob.bin"), [0u8, 159, 146, 150]).unwrap();
    std::fs::copy(
        fixture("image-viewer/modules/ROOT/images/logo.png"),
        root.join("logo.png"),
    )
    .unwrap();
    std::fs::write(root.join("guide.pdf"), b"%PDF-1.7\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let files =
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_files_for_test(cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        files_rows(&files, cx)
            .iter()
            .any(|row| row.ends_with("README.md"))
    }));
    (directory, root, app, workspace, files, cx)
}

fn files_rows(
    files: &Entity<crate::files_view::FilesView>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| files.read(cx).rows_for_test(cx))
}

/// The index of the Files row labelled `label`.
fn files_row(
    files: &Entity<crate::files_view::FilesView>,
    label: &str,
    cx: &mut VisualTestContext,
) -> usize {
    let rows = files_rows(files, cx);
    rows.iter()
        .position(|row| row.trim_start() == label)
        .unwrap_or_else(|| panic!("no {label} in {rows:#?}"))
}

fn click_files_row(
    files: &Entity<crate::files_view::FilesView>,
    label: &str,
    count: usize,
    cx: &mut VisualTestContext,
) {
    let index = files_row(files, label, cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let selector: &'static str = Box::leak(format!("files-row-{index}").into_boxed_str());
    let position = cx
        .debug_bounds(selector)
        .expect("the row is drawn")
        .center();
    cx.simulate_mouse_move(position, None, gpui::Modifiers::none());
    for click in 1..=count {
        cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: gpui::Modifiers::none(),
            click_count: click,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: gpui::Modifiers::none(),
            click_count: click,
        });
    }
    cx.run_until_parked();
}

#[gpui::test]
fn files_shows_the_folder_as_it_is_on_disk(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, files, mut cx) = files_workspace(cx);
    let rows = files_rows(&files, &mut cx);
    let name = root.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        rows,
        [
            name.as_str(),
            "  docs",
            "  resources",
            "  .adocfoundry.toml",
            "  antora-playbook.yml",
            "  blob.bin",
            "  guide.pdf",
            "  logo.png",
            "  README.md",
        ],
        "folders first; dotfiles shown; node_modules excluded"
    );

    // Opening a folder lists it, and only it.
    click_files_row(&files, "docs", 1, &mut cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx).contains(&"    antora.yml".to_owned())
    }));
    let rows = files_rows(&files, &mut cx);
    assert!(rows.contains(&"    modules".to_owned()), "{rows:#?}");
    assert!(cx.update(|_, cx| app
        .read(cx)
        .engine
        .directory(&root.join("docs/modules"))
        .is_none()));

    // Show Excluded Files, from the panel's state.
    cx.update(|_, cx| files.update(cx, |files, cx| files.toggle_excluded(cx)));
    cx.run_until_parked();
    assert!(files_rows(&files, &mut cx).contains(&"  node_modules (excluded)".to_owned()));
}

#[gpui::test]
fn files_open_by_their_kind(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, files, mut cx) = files_workspace(cx);
    let tabs = |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).tab_count(cx));

    // A YAML file opens as text, in a preview tab, outside the index.
    click_files_row(&files, "antora-playbook.yml", 1, &mut cx);
    let playbook = root.join("antora-playbook.yml");
    let (asciidoc, preview) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.document_for_path(&playbook).expect("opened");
        (engine.document(id).unwrap().asciidoc, engine.is_preview(id))
    });
    assert!(!asciidoc && preview);
    assert_eq!(tabs(&mut cx), 1);

    // Double-clicking keeps it open.
    click_files_row(&files, "antora-playbook.yml", 2, &mut cx);
    let preview = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine.is_preview(engine.document_for_path(&playbook).unwrap())
    });
    assert!(!preview);

    // An image opens in an image tab, in the preview tab, outside Antora and the index.
    click_files_row(&files, "logo.png", 1, &mut cx);
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Ready
    );
    let logo = root.join("logo.png");
    let (image, preview) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        assert!(engine.document_for_path(&logo).is_none());
        let id = engine.image_for_path(&logo).expect("opened");
        (id, engine.is_preview(id))
    });
    assert!(preview);
    assert_eq!(tabs(&mut cx), 2);
    // Double-clicking keeps it open, as for a page.
    click_files_row(&files, "logo.png", 2, &mut cx);
    assert!(!cx.update(|_, cx| app.read(cx).engine.is_preview(image)));

    // A PDF goes to the system; a binary file is refused: neither opens a tab.
    let opened = || crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow().clone());
    assert!(opened().is_empty(), "the image went nowhere else");
    click_files_row(&files, "guide.pdf", 1, &mut cx);
    assert_eq!(opened(), [root.join("guide.pdf")]);
    click_files_row(&files, "blob.bin", 1, &mut cx);
    assert_eq!(tabs(&mut cx), 2);
    assert!(cx.update(|_, cx| app
        .read(cx)
        .engine
        .document_for_path(&root.join("blob.bin"))
        .is_none()));
}

#[gpui::test]
fn reveal_in_files_opens_the_way_to_the_active_page(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, files, mut cx) = files_workspace(cx);
    let page = root.join("docs/modules/ROOT/pages/index.adoc");
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(
                &page,
                SourceRange::default(),
                adoc_engine::OpenDisposition::Persistent,
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    let focused = cx.update(|window, cx| window.focused(cx));
    cx.dispatch_action(crate::editor::bindings::RevealInFiles);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| files.read(cx).selected_for_test(cx)) == Some(page.clone())
    }));
    let rows = files_rows(&files, &mut cx);
    assert!(
        rows.contains(&"          index.adoc".to_owned()),
        "{rows:#?}"
    );
    assert_eq!(
        cx.update(|window, cx| window.focused(cx)),
        focused,
        "the editor keeps focus"
    );
}

/// A reveal that can never finish, here of a file beneath a linked folder, is given up once
/// the folders above it are listed, so it does not take the selection back on every rebuild.
#[cfg(unix)]
#[gpui::test]
fn an_unfinishable_reveal_leaves_the_selection_alone(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, files, mut cx) = files_workspace(cx);
    std::os::unix::fs::symlink(root.join("docs"), root.join("linked")).unwrap();
    cx.update(|_, cx| files.update(cx, |files, cx| files.refresh(cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx).contains(&"  linked →".to_owned())
    }));
    let beneath = root.join("linked/modules/ROOT/pages/index.adoc");
    // Each folder listed again is a rebuild of the tree.
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..40 {
            cx.update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    cx.update(|_, cx| files.update(cx, |files, cx| files.reveal(&beneath, cx)));
    settle(&mut cx);
    let selected =
        |cx: &mut VisualTestContext| cx.update(|_, cx| files.read(cx).selected_for_test(cx));
    // The nearest row, the link, is selected once, and the reveal given up.
    assert_eq!(selected(&mut cx), Some(root.join("linked")));
    assert!(!cx.update(|_, cx| files.read(cx).reveal_pending_for_test()));

    click_files_row(&files, "blob.bin", 1, &mut cx);
    assert_eq!(selected(&mut cx), Some(root.join("blob.bin")));
    // Listing the folders again rebuilds the tree; the user's selection stays.
    cx.update(|_, cx| files.update(cx, |files, cx| files.refresh(cx)));
    settle(&mut cx);
    assert_eq!(selected(&mut cx), Some(root.join("blob.bin")));
}

#[gpui::test]
fn files_menu_copies_paths_and_collapses(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, files, mut cx) = files_workspace(cx);
    click_files_row(&files, "resources", 1, &mut cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx).contains(&"    themes".to_owned())
    }));
    click_files_row(&files, "themes", 1, &mut cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx).contains(&"      company-theme.yml".to_owned())
    }));

    // Copy Relative Path, the menu's fourth item for a file.
    let index = files_row(&files, "company-theme.yml", &mut cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let selector: &'static str = Box::leak(format!("files-row-{index}").into_boxed_str());
    click_selector(selector, gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("down down down down enter");
    cx.run_until_parked();
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some(
            std::path::Path::new("resources/themes/company-theme.yml")
                .display()
                .to_string()
                .as_str()
        )
    );
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).tab_count(cx)),
        0,
        "nothing opened"
    );

    // A page opened elsewhere is selected when it is shown, without the panel taking focus.
    let theme = root.join("resources/themes/company-theme.yml");
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(
                &theme,
                SourceRange::default(),
                adoc_engine::OpenDisposition::Persistent,
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| files.read(cx).selected_for_test(cx)),
        Some(theme)
    );

    // Collapse All leaves the root's row.
    cx.update(|_, cx| files.update(cx, |files, cx| files.collapse_all(cx)));
    cx.run_until_parked();
    assert_eq!(files_rows(&files, &mut cx).len(), 1);
}

// --- images ------------------------------------------------------------------------------------

/// A workspace window on a copy of the `image-viewer` fixture, and its images folder.
fn image_workspace(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    copy_tree(&fixture("image-viewer"), directory.path());
    let root = adoc_index::normalize_path(directory.path());
    let app = app_with(Engine::new(Settings::default()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| !app.read(cx).engine.has_pending())
    }));
    (
        directory,
        root.join("modules/ROOT/images"),
        app,
        workspace,
        cx,
    )
}

fn active_image(
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> Option<Entity<crate::image_view::ImageView>> {
    cx.update(|_, cx| workspace.read(cx).active_image_view().cloned())
}

/// Waits until the active tab's image has loaded, or failed to.
fn image_settled(
    app: &Entity<AppState>,
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> crate::image_view::LoadState {
    let mut state = None;
    assert!(drain_until(app, cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        state = active_image(workspace, cx)
            .map(|view| cx.update(|_, cx| view.read(cx).state().clone()))
            .filter(|state| *state != crate::image_view::LoadState::Loading);
        state.is_some()
    }));
    state.unwrap()
}

fn image_info(
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> Option<crate::image_decode::ImageInfo> {
    let view = active_image(workspace, cx)?;
    cx.update(|_, cx| view.read(cx).info().cloned())
}

fn open_path(
    workspace: &Entity<WorkspaceView>,
    path: &Path,
    disposition: adoc_engine::OpenDisposition,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(path, SourceRange::default(), disposition, window, cx);
        })
    });
    cx.run_until_parked();
}

/// The index of the Modules row labelled `label`, once every branch is open.
fn modules_row(
    workspace: &Entity<WorkspaceView>,
    label: &str,
    cx: &mut VisualTestContext,
) -> usize {
    let rows = rows(workspace, adoc_engine::SidebarPanel::Modules, cx);
    rows.iter()
        .position(|row| row.trim() == label)
        .unwrap_or_else(|| panic!("no {label} in {rows:#?}"))
}

fn click_modules_row(
    workspace: &Entity<WorkspaceView>,
    label: &str,
    count: usize,
    cx: &mut VisualTestContext,
) {
    let index = modules_row(workspace, label, cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let selector: &'static str = Box::leak(format!("families-row-{index}").into_boxed_str());
    let position = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    for click_count in 1..=count {
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count,
        });
    }
    cx.run_until_parked();
}

#[gpui::test]
fn images_open_in_the_viewer_from_modules_and_share_the_preview_tab(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_modules_for_test(cx)));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::SIDEBAR_EXPAND_ALL,
                CommandArgs::Panel(adoc_engine::SidebarPanel::Modules),
                cx,
            )
            .unwrap();
        })
    });
    cx.run_until_parked();

    click_modules_row(&workspace, "logo.png", 1, &mut cx);
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Ready
    );
    let info = image_info(&workspace, &mut cx).unwrap();
    assert_eq!((info.format, info.width, info.height), ("PNG", 24, 16));
    let logo = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        assert!(engine.document_for_path(&images.join("logo.png")).is_none());
        engine.image_for_path(&images.join("logo.png")).unwrap()
    });
    assert!(cx.update(|_, cx| app.read(cx).engine.is_preview(logo)));

    // The next image browsed to takes the preview tab's place.
    click_modules_row(&workspace, "screenshot.jpg", 1, &mut cx);
    image_settled(&app, &workspace, &mut cx);
    assert_eq!(image_info(&workspace, &mut cx).unwrap().format, "JPEG");
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 1);

    // A double-click keeps it; the next image opens beside it.
    click_modules_row(&workspace, "screenshot.jpg", 2, &mut cx);
    click_modules_row(&workspace, "logo.png", 1, &mut cx);
    image_settled(&app, &workspace, &mut cx);
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 2);

    // A page browsed to replaces the image in the preview tab too.
    click_modules_row(&workspace, "index.adoc", 1, &mut cx);
    let items = cx.update(|_, cx| workspace.read(cx).tab_items(cx));
    assert_eq!(items.len(), 2);
    assert!(items[0].image().is_some() && items[1].document().is_some());
}

#[gpui::test]
fn the_viewer_fits_zooms_and_keeps_a_chosen_zoom_through_a_resize(cx: &mut TestAppContext) {
    let (directory, _images, app, workspace, mut cx) = image_workspace(cx);
    // Wider than any window: it opens shrunk to fit, never past actual size.
    let wide = directory.path().join("wide.png");
    image::RgbaImage::from_pixel(6000, 200, image::Rgba([10, 20, 30, 255]))
        .save(&wide)
        .unwrap();
    open_path(
        &workspace,
        &wide,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    image_settled(&app, &workspace, &mut cx);
    let view = active_image(&workspace, &mut cx).unwrap();
    let percent =
        |cx: &mut VisualTestContext| cx.update(|window, cx| view.read(cx).zoom_percent(window));
    let initial = percent(&mut cx);
    assert!(initial < 100, "{initial}%");
    assert!(cx.debug_bounds("image-picture").is_some());
    assert!(!cx.update(|_, cx| view.read(cx).info().unwrap().has_alpha));

    // 100% is one image pixel to a screen pixel: half as wide as the image in points here,
    // where the test window's scale factor is two.
    click("image-actual-size", &mut cx);
    assert_eq!(percent(&mut cx), 100);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let picture = cx.debug_bounds("image-picture").unwrap();
    assert_eq!(picture.size.width, px(3000.));

    click("image-zoom-in", &mut cx);
    assert_eq!(percent(&mut cx), 125);
    cx.simulate_keystrokes("secondary--");
    cx.run_until_parked();
    assert_eq!(percent(&mut cx), 100, "the zoom keys work in the viewer");

    // A chosen zoom stays through a resize; Fit follows it.
    cx.simulate_resize(size(px(900.), px(700.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(percent(&mut cx), 100);
    click("image-fit", &mut cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let fitted = percent(&mut cx);
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        percent(&mut cx) > fitted,
        "{fitted}% then {}%",
        percent(&mut cx)
    );
    assert_eq!(
        cx.update(|_, cx| view.read(cx).zoom()),
        crate::image_view::Zoom::Fit
    );
}

#[gpui::test]
fn a_transparent_image_says_so_and_a_small_one_is_not_enlarged(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    open_path(
        &workspace,
        &images.join("logo.png"),
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    image_settled(&app, &workspace, &mut cx);
    let view = active_image(&workspace, &mut cx).unwrap();
    assert!(cx.update(|_, cx| view.read(cx).info().unwrap().has_alpha));
    assert_eq!(
        cx.update(|window, cx| view.read(cx).zoom_percent(window)),
        100
    );
    let info = cx
        .debug_bounds("image-info")
        .expect("the information line is drawn");
    assert!(info.size.width > px(0.));
}

#[gpui::test]
fn a_damaged_image_says_why_and_retry_shows_it_once_mended(cx: &mut TestAppContext) {
    let (directory, images, app, workspace, mut cx) = image_workspace(cx);
    let picture = directory.path().join("picture.png");
    std::fs::copy(images.join("broken.png"), &picture).unwrap();
    open_path(
        &workspace,
        &picture,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );

    let state = image_settled(&app, &workspace, &mut cx);
    assert!(
        matches!(
            state,
            crate::image_view::LoadState::Failed(crate::image_decode::DecodeError::Corrupt(_))
        ),
        "{state:?}"
    );
    assert!(cx.debug_bounds("image-error").is_some());
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.documents().count()),
        0
    );

    std::fs::copy(images.join("logo.png"), &picture).unwrap();
    click("image-retry", &mut cx);
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Ready
    );
    assert!(cx.debug_bounds("image-error").is_none());
}

#[gpui::test]
fn reload_shows_the_new_pixels_and_a_deleted_file_shows_stale(cx: &mut TestAppContext) {
    let (directory, images, app, workspace, mut cx) = image_workspace(cx);
    let picture = directory.path().join("picture.png");
    std::fs::copy(images.join("logo.png"), &picture).unwrap();
    open_path(
        &workspace,
        &picture,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    image_settled(&app, &workspace, &mut cx);
    assert_eq!(image_info(&workspace, &mut cx).unwrap().width, 24);

    // Other bytes at the same path, even another format behind the old name.
    std::fs::copy(images.join("screenshot.jpg"), &picture).unwrap();
    click("image-reload", &mut cx);
    image_settled(&app, &workspace, &mut cx);
    let info = image_info(&workspace, &mut cx).unwrap();
    assert_eq!((info.format, info.width, info.height), ("JPEG", 32, 20));

    std::fs::remove_file(&picture).unwrap();
    click("image-reload", &mut cx);
    let state = image_settled(&app, &workspace, &mut cx);
    assert!(matches!(
        state,
        crate::image_view::LoadState::Failed(crate::image_decode::DecodeError::Unreadable(_))
    ));
    assert!(
        cx.debug_bounds("image-stale").is_some(),
        "the last pixels are marked stale"
    );
    assert!(cx.debug_bounds("image-picture").is_some());
}

#[gpui::test]
fn an_older_load_never_replaces_a_newer_one(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    open_path(
        &workspace,
        &images.join("logo.png"),
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    image_settled(&app, &workspace, &mut cx);
    let view = active_image(&workspace, &mut cx).unwrap();
    let older = cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let older = view.generation();
            view.reload_for_test(cx);
            older
        })
    });
    // The older load's answer arrives late, and is dropped.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.finish_load(
                older,
                Err(crate::image_decode::DecodeError::Corrupt("late".to_owned())),
                cx,
            );
        })
    });
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state().clone()),
        crate::image_view::LoadState::Loading
    );
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Ready
    );
}

#[gpui::test]
fn closing_an_image_while_it_loads_leaves_no_tab(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_at(
                &images.join("scan.tiff"),
                SourceRange::default(),
                adoc_engine::OpenDisposition::Persistent,
                window,
                cx,
            );
        });
        let id = app.read(cx).engine.active_image().unwrap();
        app.update(cx, |app, cx| {
            app.invoke(ids::DOCUMENT_CLOSE, CommandArgs::Image(id), cx)
                .unwrap();
        });
    });
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 0);
    assert!(active_image(&workspace, &mut cx).is_none());
}

#[gpui::test]
fn text_commands_leave_pages_alone_while_an_image_is_shown(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    let page = images.join("../pages/index.adoc");
    open_path(
        &workspace,
        &page,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(0, 0),
                    text: "// edited\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        })
    });
    let logo = images.join("logo.png");
    let before = std::fs::read(&logo).unwrap();
    open_path(
        &workspace,
        &logo,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    image_settled(&app, &workspace, &mut cx);

    cx.dispatch_action(crate::editor::bindings::Save);
    cx.dispatch_action(crate::editor::bindings::Undo);
    cx.run_until_parked();
    assert!(
        cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().dirty),
        "Save and Undo have no page to act on"
    );
    cx.dispatch_action(crate::editor::bindings::SaveAll);
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().dirty));
    assert_eq!(std::fs::read(&logo).unwrap(), before);
    assert!(
        cx.debug_bounds("editor-modes").is_none(),
        "no Source, Visual or Split"
    );
}

#[gpui::test]
fn unsupported_and_oddly_named_images_open_in_the_viewer(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    open_path(
        &workspace,
        &images.join("Photo Café.PNG"),
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Ready
    );

    let heic = images.join("photo.heic");
    open_path(
        &workspace,
        &heic,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Failed(crate::image_decode::DecodeError::Unsupported(
            "HEIC".to_owned()
        ))
    );
    // Nothing went to the system until asked.
    let opened = || crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow().clone());
    assert!(opened().is_empty());
    click("image-error-open-externally", &mut cx);
    assert_eq!(opened(), [heic]);
}

#[gpui::test]
fn following_an_image_link_shows_the_image(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    let page = images.join("../pages/index.adoc");
    open_path(
        &workspace,
        &page,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    let (document, offset) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.active().unwrap();
        let text = engine.document(id).unwrap().text_string();
        (id, text.find("logo.png").unwrap() + 1)
    });
    cx.update(|window, cx| {
        crate::workspace_view::follow_link(app.clone(), document, offset, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        image_settled(&app, &workspace, &mut cx),
        crate::image_view::LoadState::Ready
    );
    assert_eq!(image_info(&workspace, &mut cx).unwrap().format, "PNG");
    // Back returns to the page.
    cx.dispatch_action(crate::editor::bindings::GoBack);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.active()),
        Some(document)
    );
}

/// An Antora component whose page links to a PDF, a script and a program, with the window open
/// on it and the page shown.
fn links_workspace(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow_mut().clear());
    crate::files_view::OPENED_URLS.with(|opened| opened.borrow_mut().clear());
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    std::fs::write(root.join("antora.yml"), "name: docs\nversion: ~\n").unwrap();
    let pages = root.join("modules/ROOT/pages");
    let attachments = root.join("modules/ROOT/attachments");
    std::fs::create_dir_all(&pages).unwrap();
    std::fs::create_dir_all(&attachments).unwrap();
    std::fs::write(
        pages.join("index.adoc"),
        "= Downloads\n\nxref:attachment$guide.pdf[Guide]\n\n\
         xref:attachment$run.sh[Script]\n\nxref:attachment$setup.exe[Installer]\n",
    )
    .unwrap();
    std::fs::write(attachments.join("guide.pdf"), b"%PDF-1.7\n").unwrap();
    std::fs::write(attachments.join("run.sh"), "#!/bin/sh\necho hello\n").unwrap();
    std::fs::write(attachments.join("setup.exe"), b"MZ\x90\x00\x03\x00\xff\xff").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| !app.read(cx).engine.has_pending())
    }));
    open_path(
        &workspace,
        &pages.join("index.adoc"),
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    (directory, attachments, app, workspace, cx)
}

#[gpui::test]
fn following_a_link_hands_the_system_only_a_pdf_of_the_workspace(cx: &mut TestAppContext) {
    let (_directory, attachments, app, _workspace, mut cx) = links_workspace(cx);
    let page = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let follow = |name: &str, cx: &mut VisualTestContext| {
        let offset = cx.update(|_, cx| {
            let engine = &app.read(cx).engine;
            engine
                .document(page)
                .unwrap()
                .text_string()
                .find(name)
                .unwrap()
                + 2
        });
        cx.update(|window, cx| {
            crate::workspace_view::follow_link(app.clone(), page, offset, window, cx);
        });
        cx.run_until_parked();
    };
    let opened = || crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow().clone());

    follow("setup.exe", &mut cx);
    follow("run.sh", &mut cx);
    assert!(
        opened().is_empty(),
        "handed to the system: {opened:?}",
        opened = opened()
    );
    // The script opened as text instead.
    let active = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert!(active.ends_with("attachments/run.sh"), "{active:?}");

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let _ = app.invoke(ids::NAVIGATE_BACK, CommandArgs::None, cx);
        })
    });
    follow("guide.pdf", &mut cx);
    assert_eq!(
        opened(),
        [std::fs::canonicalize(attachments.join("guide.pdf")).unwrap()]
    );
}

#[gpui::test]
fn a_preview_link_opens_only_web_and_mail_addresses(cx: &mut TestAppContext) {
    let (_directory, _attachments, app, _workspace, mut cx) = links_workspace(cx);
    let click = |url: &str, cx: &mut VisualTestContext| {
        let link = crate::preview::Link::Url(url.to_owned());
        cx.update(|window, cx| crate::preview::open_link(&app, &link, window, cx));
        cx.run_until_parked();
    };
    let opened = || crate::files_view::OPENED_URLS.with(|opened| opened.borrow().clone());
    let notifications = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };

    for refused in [
        "file:///etc/passwd",
        "vscode://file/tmp/x",
        "smb://server/share",
        "ms-settings:privacy",
        "../setup.exe",
    ] {
        let before = notifications(&mut cx);
        click(refused, &mut cx);
        assert!(opened().is_empty(), "{refused} was opened");
        assert_eq!(notifications(&mut cx), before + 1, "{refused} said nothing");
    }
    click("https://example.com/", &mut cx);
    click("mailto:someone@example.com", &mut cx);
    assert_eq!(
        opened(),
        ["https://example.com/", "mailto:someone@example.com"]
    );
}

#[gpui::test]
fn a_preview_click_on_an_inline_image_naming_a_program_runs_nothing(cx: &mut TestAppContext) {
    let (_directory, attachments, app, _workspace, mut cx) = links_workspace(cx);
    let click = |path: PathBuf, cx: &mut VisualTestContext| {
        let link = crate::preview::Link::File(path);
        cx.update(|window, cx| crate::preview::open_link(&app, &link, window, cx));
        cx.run_until_parked();
    };
    let opened = || crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow().clone());

    click(attachments.join("setup.exe"), &mut cx);
    click(attachments.join("run.sh"), &mut cx);
    assert!(
        opened().is_empty(),
        "handed to the system: {opened:?}",
        opened = opened()
    );

    click(attachments.join("guide.pdf"), &mut cx);
    assert_eq!(
        opened(),
        [std::fs::canonicalize(attachments.join("guide.pdf")).unwrap()]
    );
}

#[gpui::test]
fn diagnostics_show_the_report_and_copy_it(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::ShowDiagnostics);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(cx.debug_bounds("diagnostics-report").is_some());

    click("diagnostics-copy", &mut cx);
    let copied = cx
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap();
    assert!(copied.starts_with("AdocFoundry diagnostics\n"), "{copied}");
    for line in [
        &format!("  Version:  AdocFoundry {}\n", env!("CARGO_PKG_VERSION")),
        "\nDisplay\n  Graphics:",
        "  Font set:",
        "IBM Plex Sans (bundled)\n",
        "  Source font:",
        "  Reading font:",
        "\nTools\n  asciidoctor:",
        "\nSettings\n",
    ] {
        assert!(copied.contains(line), "{line:?} is not in\n{copied}");
    }
}

/// Help › Documentation opens the published documentation in the browser.
#[gpui::test]
fn help_documentation_opens_the_published_site(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    crate::files_view::OPENED_URLS.with(|opened| opened.borrow_mut().clear());

    cx.dispatch_action(crate::editor::bindings::ShowDocumentation);
    cx.run_until_parked();
    assert_eq!(
        crate::files_view::OPENED_URLS.with(|opened| opened.borrow().clone()),
        ["https://bovinemagnet.github.io/AdocFoundry/adocfoundry/index.html"]
    );
}

#[gpui::test]
fn about_shows_the_version_and_each_components_licence(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::ShowAbout);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(cx.debug_bounds("about-details").is_some());
    assert!(cx.debug_bounds("about-licence").is_some());

    let copied = |cx: &mut VisualTestContext| {
        click("about-copy", cx);
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .unwrap()
    };
    let own = copied(&mut cx);
    assert!(
        own.starts_with(&format!(
            "AdocFoundry {}\nLicence: Apache-2.0\n\nLICENSE\n",
            env!("CARGO_PKG_VERSION")
        )),
        "{own}"
    );
    click("about-component-1", &mut cx);
    let first = copied(&mut cx);
    assert_ne!(first, own);
    assert!(
        first.lines().nth(1).unwrap().starts_with("Licence: "),
        "{first}"
    );
}

// A dialog that slides in on the wall clock moves between the frame a click is aimed at and
// the frame its release lands on, so a slow test run would miss the button.
#[gpui::test]
fn dialogs_take_clicks_however_late_they_come(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::ShowDiagnostics);
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(300));
    click("diagnostics-copy", &mut cx);
    assert!(cx
        .update(|_, cx| cx.read_from_clipboard())
        .is_some_and(|item| item.text().is_some()));
}

/// The labels of the rows selected in Navigation and Modules.
fn followed(
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> (Option<String>, Option<String>) {
    use adoc_engine::SidebarPanel::{Modules, Navigation};
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        (
            workspace.selected_row_for_test(Navigation, cx),
            workspace.selected_row_for_test(Modules, cx),
        )
    })
}

#[gpui::test]
fn sidebar_trees_follow_the_active_page(cx: &mut TestAppContext) {
    use adoc_engine::{
        OpenDisposition::Persistent,
        SidebarPanel::{Modules, Navigation},
    };
    let (directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let root = adoc_index::normalize_path(directory.path());
    let pages = root.join("guide-2.0/modules/ROOT/pages");
    let selected_index = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).selected_index_for_test(Navigation, cx))
    };

    // Linux sits under Install, closed at the default depth: the way to it opens.
    let linux = pages.join("linux.adoc");
    open_as(&workspace, &linux, Persistent, &mut cx);
    assert_eq!(
        followed(&workspace, &mut cx),
        (Some("Linux".to_owned()), Some("linux.adoc".to_owned()))
    );
    let navigation = rows(&workspace, Navigation, &mut cx);
    assert_eq!(
        navigation[..4],
        ["Guide 2.0 +", "  Home +", "    Install +", "      Linux"]
    );
    assert_eq!(selected_index(&mut cx), Some(3));
    assert!(
        rows(&workspace, Modules, &mut cx).contains(&"      linux.adoc".to_owned()),
        "{:#?}",
        rows(&workspace, Modules, &mut cx)
    );

    // Install is listed twice: the first entry is selected.
    open_as(&workspace, &pages.join("install.adoc"), Persistent, &mut cx);
    assert_eq!(selected_index(&mut cx), Some(2));
    // A click on the second keeps that one.
    open_as(&workspace, &pages.join("faq.adoc"), Persistent, &mut cx);
    assert_eq!(followed(&workspace, &mut cx).0.as_deref(), Some("FAQ"));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click("nav-row-4", &mut cx);
    assert_eq!(selected_index(&mut cx), Some(4));
    assert_eq!(followed(&workspace, &mut cx).0.as_deref(), Some("Install"));

    // A page in no navigation file is followed in Modules only.
    let more = root.join("guide-2.0/modules/extra/pages/more.adoc");
    open_as(&workspace, &more, Persistent, &mut cx);
    assert_eq!(
        followed(&workspace, &mut cx),
        (None, Some("more.adoc".to_owned()))
    );

    // So is an image, in its family.
    let image = root.join("guide-1.0/modules/ROOT/images/diagram.svg");
    open_as(&workspace, &image, Persistent, &mut cx);
    assert_eq!(
        followed(&workspace, &mut cx),
        (None, Some("diagram.svg".to_owned()))
    );

    // Files has followed too, without being shown.
    let files =
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_files_for_test(cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| files.read(cx).selected_for_test(cx)) == Some(image.clone())
    }));
}

#[gpui::test]
fn a_branch_closed_over_the_active_page_stays_closed(cx: &mut TestAppContext) {
    use adoc_engine::{OpenDisposition::Persistent, SidebarPanel::Navigation};
    let (directory, _app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let pages = adoc_index::normalize_path(directory.path()).join("guide-2.0/modules/ROOT/pages");
    let linux = pages.join("linux.adoc");
    open_as(&workspace, &linux, Persistent, &mut cx);
    // Collapse All (after the version's Export as Single PDF… and Collapse Below; Linux is
    // shown, so everything above it is open and Expand Below is disabled), then the same page
    // again: nothing reopens.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click_selector("nav-row-0", gpui::MouseButton::Right, &mut cx);
    cx.simulate_keystrokes("down down down down enter");
    cx.run_until_parked();
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        ["Guide 2.0 -", "Guide 1.0 -"]
    );
    open_as(&workspace, &linux, Persistent, &mut cx);
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        ["Guide 2.0 -", "Guide 1.0 -"]
    );
    // Another page opens the way to it.
    open_as(&workspace, &pages.join("faq.adoc"), Persistent, &mut cx);
    assert_eq!(
        rows(&workspace, Navigation, &mut cx),
        ["Guide 2.0 +", "  Home -", "  FAQ", "Guide 1.0 -"]
    );
    assert_eq!(followed(&workspace, &mut cx).0.as_deref(), Some("FAQ"));
}

#[gpui::test]
fn with_follow_active_off_the_trees_stay_put(cx: &mut TestAppContext) {
    use adoc_engine::{OpenDisposition::Persistent, SidebarPanel::Navigation};
    let settings_dir = tempfile::tempdir().unwrap();
    let user = settings_dir.path().join("settings.toml");
    std::fs::write(&user, "[sidebar]\nfollow_active = false\n").unwrap();
    let settings = Settings::load(Some(&user), None).unwrap();
    let (directory, _app, workspace, mut cx) = expansion_workspace(settings, cx);
    let before = rows(&workspace, Navigation, &mut cx);
    let linux = adoc_index::normalize_path(directory.path())
        .join("guide-2.0/modules/ROOT/pages/linux.adoc");
    open_as(&workspace, &linux, Persistent, &mut cx);
    assert_eq!(rows(&workspace, Navigation, &mut cx), before);
    assert_eq!(followed(&workspace, &mut cx), (None, None));
}

/// Settings, and the app's state, kept in `directory`, so recovery and local history have
/// somewhere to write.
fn settings_in(directory: &Path) -> Settings {
    let file = directory.join("adocfoundry.toml");
    if !file.exists() {
        std::fs::write(&file, "").unwrap();
    }
    Settings::load(Some(&file), None)
        .unwrap()
        .with_git_opt_in()
        .with_state_dir(Some(directory.join("state")))
}

#[gpui::test]
fn unsaved_edits_of_a_session_that_ended_are_offered_at_start_up(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&pages.path().join("page.adoc"));
    std::fs::write(&page, "= Page\n").unwrap();
    // The session before ended with an edit unsaved.
    {
        let mut engine = Engine::new(settings_in(config.path()));
        engine.enable_recovery();
        let id = engine.open(&page).unwrap();
        engine
            .invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(7, 7),
                    text: "Unsaved.\n".to_owned(),
                },
            )
            .unwrap();
        engine.write_recovery_now();
    }

    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(cx.debug_bounds("recovery-item-0").is_some());
    assert!(cx.debug_bounds("recovery-diff").is_some());

    click("recovery-recover", &mut cx);
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(document_text(&app, &mut cx), "= Page\nUnsaved.\n");
    assert!(cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine.document(engine.active().unwrap()).unwrap().dirty
    }));
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Page\n");
}

#[gpui::test]
fn local_history_restores_a_saved_version(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&pages.path().join("page.adoc"));
    std::fs::write(&page, "first\n").unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(0, 6),
                    text: "second\n".to_owned(),
                },
                cx,
            )
            .unwrap();
            app.invoke(ids::DOCUMENT_SAVE, CommandArgs::Document(id), cx)
                .unwrap();
        });
    });
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::LocalHistory);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(cx.debug_bounds("history-item-0").is_some());
    assert!(cx.debug_bounds("history-diff").is_some());
    // The older version: the file before the save.
    click("history-item-1", &mut cx);
    click("history-restore", &mut cx);
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(document_text(&app, &mut cx), "first\n");
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "second\n");
}

/// A long diff draws only the lines in view, as every long list does.
#[gpui::test]
fn local_history_draws_only_the_diff_lines_in_view(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&pages.path().join("page.adoc"));
    let before: String = (0..600).map(|n| format!("old line {n}\n")).collect();
    let after: String = (0..600).map(|n| format!("new line {n}\n")).collect();
    std::fs::write(&page, &before).unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(0, before.len()),
                    text: after.clone(),
                },
                cx,
            )
            .unwrap();
            app.invoke(ids::DOCUMENT_SAVE, CommandArgs::Document(id), cx)
                .unwrap();
        });
    });
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::bindings::LocalHistory);
    cx.run_until_parked();
    // The version before the save: 600 lines removed and 600 added.
    click("history-item-1", &mut cx);
    assert!(cx.debug_bounds("history-diff-line-0").is_some());
    assert!(
        cx.debug_bounds("history-diff-line-1199").is_none(),
        "lines out of view are not drawn"
    );
}

#[gpui::test]
fn a_misspelt_word_is_underlined_and_replaced_in_one_undo_step(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("page.adoc");
    let text = "= Page\n\nWe recieve it.\n";
    std::fs::write(&path, text).unwrap();
    let mut engine = Engine::new(Settings::default());
    let document = engine.open(&path).unwrap();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    settle_engine(&app, &mut cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| editor.read(cx).spelling_hints_for_test(cx)),
        ["Unknown word: recieve"]
    );

    let start = text.find("recieve").unwrap();
    let choices =
        cx.update(|_, cx| crate::spelling::choices(&app.read(cx).engine, document, start + 2));
    assert_eq!(
        choices.last().map(|(label, _)| label.as_str()),
        Some("Add to Workspace Dictionary")
    );
    let (first, choice) = choices[0].clone();
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(start, start), window, cx)
        });
    });
    cx.dispatch_action(crate::spelling::ApplySpelling { document, choice });
    cx.run_until_parked();
    let replaced = format!("= Page\n\nWe {first} it.\n");
    assert_eq!(document_text(&app, &mut cx), replaced);
    assert_eq!(widget_text(&editor, &mut cx), replaced);

    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(document_text(&app, &mut cx), text);
}

#[gpui::test]
fn a_misspelt_word_in_the_visual_editor_is_underlined_and_replaced(cx: &mut TestAppContext) {
    let text = "= Page\n\nWe recieve it.\n";
    let (app, _workspace, visual, id, mut cx) = visual_workspace(text, cx);
    settle_engine(&app, &mut cx);
    let start = text.find("recieve").unwrap();
    let underlined = cx.update(|_, cx| {
        let visual = visual.read(cx);
        visual
            .shown()
            .map(|shown| visual.misspelt(shown, cx))
            .unwrap_or_default()
    });
    assert_eq!(
        underlined,
        [SourceRange::new(start, start + "recieve".len())]
    );

    let first = cx.update(|_, cx| {
        crate::spelling::choices(&app.read(cx).engine, id, start)[0]
            .0
            .clone()
    });
    // Right-click the word, then take the first item.
    let position = cx.update(|_, cx| {
        let layouts = visual.read(cx).layouts().borrow();
        layouts
            .get(&vec![1])
            .expect("the paragraph is laid out")
            .position_for_index("We re".len())
            .expect("laid out")
            + gpui::point(px(1.), px(2.))
    });
    let button = gpui::MouseButton::Right;
    cx.simulate_event(gpui::MouseDownEvent {
        button,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(
        text_of(&app, id, &mut cx),
        format!("= Page\n\nWe {first} it.\n")
    );
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::EDIT_UNDO, CommandArgs::Document(id), cx)
        })
    })
    .unwrap();
    assert_eq!(text_of(&app, id, &mut cx), text);
}

#[gpui::test]
fn the_pdf_preview_shows_the_pages_and_a_click_goes_to_the_source(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let text = "= Page\n\nFirst paragraph.\n\n<<<\n\nLast paragraph.\n";
    std::fs::write(&page, text).unwrap();
    let (app, workspace, mut cx) = previewing(vec![page.clone()], cx);
    cx.dispatch_action(crate::editor::bindings::TogglePdfPreview);
    let typeset = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .preview()
                .read(cx)
                .pdf_shown()
                .and_then(|shown| shown.pages.as_ref().ok().map(Vec::len))
                == Some(2)
        })
    };
    assert!(drain_until(&app, &mut cx, typeset), "the pages are shown");
    cx.update(|window, cx| window.draw(cx).clear(cx));

    // A click on the second page's line goes to its paragraph.
    let anchor = cx.update(|_, cx| {
        let preview = workspace.read(cx).preview().read(cx);
        let pages = preview.pdf_shown().unwrap().pages.clone().unwrap();
        pages[1]
            .anchors
            .iter()
            .find(|anchor| anchor.offset == text.find("Last paragraph").unwrap())
            .cloned()
            .expect("the paragraph's line")
    });
    let middle = ((anchor.top + anchor.bottom) / 2.0) as f32;
    workspace.update_in(&mut cx, |workspace, _, cx| {
        workspace
            .preview()
            .update(cx, |preview, cx| preview.pdf_scroll_to_page(1, cx));
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let position = cx
        .update(|_, cx| {
            workspace
                .read(cx)
                .preview()
                .read(cx)
                .pdf_position(1, middle)
        })
        .unwrap();
    cx.simulate_click(position, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        caret(&workspace, &mut cx),
        text.find("Last paragraph").unwrap()
    );

    // Back to the rendered page.
    cx.dispatch_action(crate::editor::bindings::TogglePdfPreview);
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| app.read(cx).engine.preview_layout().pdf));
}

/// The book fixture copied to `directory/book` with `settings` as its `.adocfoundry.toml`, opened
/// in a workspace window on `page`.
fn profile_workspace(
    directory: &Path,
    settings: &str,
    page: &str,
    cx: &mut TestAppContext,
) -> (
    PathBuf,
    Entity<AppState>,
    std::sync::mpsc::Receiver<adoc_engine::EngineEvent>,
    VisualTestContext,
) {
    let root = adoc_index::normalize_path(&directory.join("book"));
    copy_dir(&fixture("pdf/book"), &root);
    std::fs::write(root.join(".adocfoundry.toml"), settings).unwrap();
    let page = root.join(page);
    let mut engine_settings = Settings::load(None, Some(&root)).unwrap();
    engine_settings.git.enabled = false;
    let mut engine = Engine::new(engine_settings);
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| app.read(cx).engine.active().is_some())
    }));
    (root, app, events, cx)
}

#[gpui::test]
fn export_pdf_profile_writes_what_the_command_line_writes(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let (root, app, events, mut cx) = profile_workspace(
        directory.path(),
        "[pdf.profiles.install]\npage = \"guide/modules/ROOT/pages/install.adoc\"\noutput = \"build/install.pdf\"\ntheme = \"default-sans\"\n",
        "guide/modules/ROOT/pages/use.adoc",
        cx,
    );
    let output = root.join("build/install.pdf");
    // What the command line writes: the profile's arguments, exported and waited for.
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let args = app.engine.profile_export_args("install").unwrap();
            app.engine
                .export_blocking(args, std::time::Duration::from_secs(120))
                .unwrap();
        })
    });
    let from_cli = std::fs::read(&output).unwrap();
    std::fs::remove_file(&output).unwrap();
    let _ = events.try_iter().count();

    cx.dispatch_action(crate::editor::bindings::ExportPdfProfile);
    cx.run_until_parked();
    cx.simulate_input("install");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let mut finished = None;
    assert!(drain_until(&app, &mut cx, |_| {
        finished = finished.take().or_else(|| {
            events.try_iter().find_map(|event| match event {
                adoc_engine::EngineEvent::ExportFinished { output, result } => {
                    Some((output, result))
                }
                _ => None,
            })
        });
        finished.is_some()
    }));
    let (written, result) = finished.unwrap();
    assert_eq!(written, output);
    assert!(result.is_ok(), "{result:?}");
    assert!(
        std::fs::read(&output).unwrap() == from_cli,
        "the app's PDF differs from the command line's"
    );
}

#[gpui::test]
fn export_page_with_theme_offers_the_bundled_and_workspace_themes(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let (root, app, events, mut cx) = profile_workspace(
        directory.path(),
        "[pdf]\nthemes_dir = \"themes\"\n",
        "guide/modules/ROOT/pages/use.adoc",
        cx,
    );
    std::fs::create_dir_all(root.join("themes")).unwrap();
    std::fs::write(
        root.join("themes/sans-theme.yml"),
        "extends: default-sans\nbase:\n  font-color: #112233\n",
    )
    .unwrap();
    cx.dispatch_action(crate::editor::bindings::ExportPagePdfWithTheme);
    cx.run_until_parked();
    cx.simulate_input("sans —");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let output = directory.path().join("themed.pdf");
    let result = finish_export(&app, &events, &output, &mut cx);
    assert!(result.is_ok(), "{result:?}");
    // The workspace theme extends the sans theme: the PDF embeds Noto Sans, not Noto Serif.
    let bytes = String::from_utf8_lossy(&std::fs::read(&output).unwrap()).into_owned();
    assert!(bytes.contains("NotoSans"), "not the sans theme");
    assert!(!bytes.contains("NotoSerif"), "the default theme was used");
}

#[gpui::test]
fn export_page_to_word_with_theme_offers_the_looks(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let (root, app, events, mut cx) = profile_workspace(
        directory.path(),
        "[pdf]\nthemes_dir = \"themes\"\n",
        "guide/modules/ROOT/pages/use.adoc",
        cx,
    );
    std::fs::create_dir_all(root.join("themes")).unwrap();
    std::fs::write(
        root.join("themes/sans-theme.yml"),
        "extends: default-sans\nbase:\n  font-color: #112233\n",
    )
    .unwrap();
    // The picker lists the bundled themes, the workspace's and no theme.
    let looks = cx.update(|_, cx| app.read(cx).engine.docx_looks());
    assert!(looks
        .iter()
        .any(|look| look.name == "default" && look.path.is_none()));
    assert!(looks
        .iter()
        .any(|look| look.name == "sans" && look.path.is_some()));
    assert_eq!(looks.last().unwrap().choice, adoc_engine::LookChoice::None);

    cx.dispatch_action(crate::editor::bindings::ExportPageDocxThemed);
    cx.run_until_parked();
    cx.simulate_input("sans —");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let output = directory.path().join("themed.docx");
    let summary = finish_export(&app, &events, &output, &mut cx).unwrap();
    let look = summary
        .look
        .clone()
        .expect("a Word export reports its look");
    assert_eq!(look.kind, adoc_engine::LookKind::PdfTheme);
    assert_eq!(
        look.path.as_deref(),
        Some(root.join("themes/sans-theme.yml").as_path())
    );
    let message = crate::workspace_view::export_message(&output, &Ok(summary));
    assert!(
        message.contains("with the PDF theme sans-theme.yml"),
        "{message}"
    );

    // The same look chosen through the engine writes the same bytes.
    let from_app = std::fs::read(&output).unwrap();
    let again = directory.path().join("again.docx");
    let page = root.join("guide/modules/ROOT/pages/use.adoc");
    let summary = cx.update(|_, cx| {
        app.update(cx, |state, _| {
            let id = state.engine.open(&page).unwrap();
            state.engine.export_docx_blocking(
                adoc_engine::DocxExportArgs {
                    target: adoc_engine::ExportTarget::Page(id),
                    output: again.clone(),
                    attributes: Vec::new(),
                    paper: None,
                    landscape: None,
                    look: Some(
                        looks
                            .iter()
                            .find(|look| look.name == "sans")
                            .unwrap()
                            .choice
                            .clone(),
                    ),
                },
                std::time::Duration::from_secs(120),
            )
        })
    });
    assert!(summary.is_ok(), "{summary:?}");
    assert!(
        std::fs::read(&again).unwrap() == from_app,
        "the app's Word document differs from the engine's"
    );
}

/// Read-only exports, READONLY 5/5 (`docs/prd/PRD-AdocFoundry_READONLY.md` §10, test 24): the
/// app takes the engine's decision, says before asking where to save when the format cannot
/// carry it, says when a document is read-only, and leaves the page and its editor editable.
#[gpui::test]
fn protection_app_keeps_editors_editable(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let (root, app, events, mut cx) = profile_workspace(
        directory.path(),
        "",
        "guide/modules/ROOT/pages/install.adoc",
        cx,
    );
    let page = root.join("guide/modules/ROOT/pages/approved.adoc");
    let text = "= Approved\n:export-read-only:\n\nThe procedure.\n";
    std::fs::write(&page, text).unwrap();
    let id = cx.update(|_, cx| {
        app.update(cx, |state, _| {
            let id = state.engine.open(&page).unwrap();
            state.engine.set_active(id);
            id
        })
    });
    cx.run_until_parked();

    // A PDF cannot carry it: said at once, and no save dialog.
    cx.dispatch_action(crate::editor::bindings::ExportPagePdf);
    cx.run_until_parked();
    assert!(
        !cx.did_prompt_for_new_path(),
        "asked where to save a PDF that would be refused"
    );

    // Word can: the document is read-only, and the message says so.
    cx.dispatch_action(crate::editor::bindings::ExportPageDocx);
    let output = directory.path().join("approved.docx");
    let summary = finish_export(&app, &events, &output, &mut cx).unwrap();
    assert!(summary.protected);
    let message = crate::workspace_view::export_message(&output, &Ok(summary));
    assert!(message.ends_with(", read-only"), "{message}");

    // The page is as editable as before: its source takes an edit, and it was not touched.
    assert_eq!(std::fs::read_to_string(&page).unwrap(), text);
    cx.update(|_, cx| {
        app.update(cx, |state, _| {
            state
                .engine
                .invoke(
                    adoc_engine::commands::ids::EDIT_INSERT_TEXT,
                    adoc_engine::CommandArgs::Text {
                        id,
                        range: adoc_core::SourceRange::new(text.len(), text.len()),
                        text: "More.\n".to_owned(),
                    },
                )
                .unwrap();
            let edited = state.engine.document(id).unwrap().text.to_string();
            assert!(edited.ends_with("More.\n"), "{edited}");
        });
    });
}

/// The Antora workspace with two components, copied, with Alpha's page `page` open.
fn drag_workspace(
    page: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    copy_dir(&fixture("antora-multi-component"), &root);
    let page = root.join("alpha/modules/ROOT/pages").join(page);
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("nav-row-0").is_some()
            && cx.update(|_, cx| app.read(cx).engine.active().is_some())
    }));
    (directory, app, workspace, cx)
}

/// The selector of the Navigation row labelled `label`.
fn nav_row(
    workspace: &Entity<WorkspaceView>,
    label: &str,
    cx: &mut VisualTestContext,
) -> &'static str {
    let rows = cx.update(|_, cx| {
        workspace
            .read(cx)
            .tree_rows_for_test(adoc_engine::SidebarPanel::Navigation, cx)
    });
    let index = rows
        .iter()
        .position(|row| row.trim_start().trim_end_matches([' ', '+', '-']) == label)
        .unwrap_or_else(|| panic!("no {label} row in {rows:?}"));
    // Debug selectors are static.
    format!("nav-row-{index}").leak()
}

/// Where the caret goes at `offset` in the active source editor.
fn source_point(
    workspace: &Entity<WorkspaceView>,
    offset: usize,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    cx.update(|_, cx| {
        let editor = workspace
            .read(cx)
            .active_editor_for_test()
            .unwrap()
            .read(cx);
        editor
            .state_for_test()
            .read(cx)
            .range_to_bounds(&(offset..offset))
    })
    .expect("the offset is laid out")
    .left_center()
        + gpui::point(px(1.), px(0.))
}

/// Drags the element drawn for `selector` to `to` with the mouse, and drops it there.
fn drag_to(selector: &'static str, to: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let from = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    let button = gpui::MouseButton::Left;
    cx.simulate_mouse_move(from, None, gpui::Modifiers::none());
    cx.simulate_mouse_down(from, button, gpui::Modifiers::none());
    cx.simulate_mouse_move(
        from + gpui::point(px(20.), px(0.)),
        Some(button),
        gpui::Modifiers::none(),
    );
    cx.simulate_mouse_move(to, Some(button), gpui::Modifiers::none());
    cx.simulate_mouse_up(to, button, gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn dragging_a_page_into_the_source_editor_inserts_an_xref(cx: &mut TestAppContext) {
    let (_directory, app, workspace, mut cx) = drag_workspace("index.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let text = text_of(&app, id, &mut cx);
    // The end of the line that links to Beta.
    let at = text.find("\n\nThe xref").unwrap();
    let editor = cx
        .update(|_, cx| workspace.read(cx).active_editor_for_test().cloned())
        .expect("a source editor");
    let to = source_point(&workspace, at, &mut cx);
    let row = nav_row(&workspace, "Beta home", &mut cx);
    drag_to(row, to, &mut cx);

    let xref = "xref:beta::index.adoc[Beta]";
    assert_eq!(
        text_of(&app, id, &mut cx),
        format!("{}{xref}{}", &text[..at], &text[at..])
    );
    assert_eq!(
        cx.update(|_, cx| editor.read(cx).cursor(cx)),
        at + xref.len(),
        "the caret follows the xref"
    );
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.active()),
        Some(id),
        "a drag opens nothing"
    );
}

#[gpui::test]
fn dragging_a_page_into_the_visual_editor_inserts_an_xref(cx: &mut TestAppContext) {
    let (_directory, app, workspace, mut cx) = drag_workspace("index.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    cx.simulate_keystrokes("secondary-k w");
    cx.run_until_parked();
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    let text = text_of(&app, id, &mut cx);
    // Before "See", at the start of the first paragraph.
    let at = text.find("See").unwrap();
    let to = cx.update(|_, cx| {
        let layouts = visual.read(cx).layouts().borrow();
        layouts
            .get(&vec![1])
            .expect("the paragraph is laid out")
            .position_for_index(0)
            .expect("its start is laid out")
            + gpui::point(px(1.), px(2.))
    });
    let row = nav_row(&workspace, "reference.adoc", &mut cx);
    drag_to(row, to, &mut cx);

    assert_eq!(
        text_of(&app, id, &mut cx),
        format!(
            "{}xref:beta:api:reference.adoc[API Reference]{}",
            &text[..at],
            &text[at..]
        )
    );
    // Typing goes on after the link.
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert!(text_of(&app, id, &mut cx).contains("[API Reference] See"));
}

#[gpui::test]
fn dragging_an_outline_section_inserts_a_reference_to_it(cx: &mut TestAppContext) {
    let (_directory, app, workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let text = text_of(&app, id, &mut cx);
    let at = text.find("Set it up.").unwrap() + "Set it up.".len();
    let to = source_point(&workspace, at, &mut cx);
    // The page's title is row 0, its Setup section row 1.
    drag_to("outline-row-1", to, &mut cx);
    assert_eq!(
        text_of(&app, id, &mut cx),
        format!("{}<<setup,Setup>>{}", &text[..at], &text[at..])
    );

    // The page's own title links nowhere from the page.
    let text = text_of(&app, id, &mut cx);
    drag_to(
        "outline-row-0",
        source_point(&workspace, 0, &mut cx),
        &mut cx,
    );
    assert_eq!(text_of(&app, id, &mut cx), text);
}

/// Two components, copied: Alpha's guide declares `setup`, and pages in both name it.
fn anchored_workspace(
    page: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("alpha/antora.yml", "name: alpha\nversion: '1.0'\n");
    write(
        "alpha/modules/ROOT/pages/guide.adoc",
        "= Guide\n\n[[setup]]\n== Setup\n\nSee <<setup>>.\n",
    );
    write(
        "alpha/modules/ROOT/pages/index.adoc",
        "= Alpha\n\nStart with xref:guide.adoc#setup[setting up].\n",
    );
    write("beta/antora.yml", "name: beta\nversion: ~\n");
    write(
        "beta/modules/ROOT/pages/index.adoc",
        "= Beta\n\nRead xref:alpha::guide.adoc#setup[Alpha's set-up].\n",
    );
    let page = root.join(page);
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    (directory, app, workspace, cx)
}

/// Puts the source caret at `offset` of the active page.
fn source_caret(workspace: &Entity<WorkspaceView>, offset: usize, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(offset, offset), window, cx)
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
fn find_references_lists_them_by_file_and_opens_one(cx: &mut TestAppContext) {
    let (_directory, app, workspace, mut cx) =
        anchored_workspace("alpha/modules/ROOT/pages/guide.adoc", cx);
    let guide = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let offset = text_of(&app, guide, &mut cx).find("setup]]").unwrap();
    source_caret(&workspace, offset, &mut cx);

    cx.simulate_keystrokes("alt-shift-f12");
    cx.run_until_parked();
    let rows = cx.update(|_, cx| workspace.read(cx).references_for_test(cx));
    assert_eq!(
        rows,
        [
            "3 references in 3 files",
            "alpha/modules/ROOT/pages/guide.adoc",
            "6  See <<setup>>.",
            "alpha/modules/ROOT/pages/index.adoc",
            "3  Start with xref:guide.adoc#setup[setting up].",
            "beta/modules/ROOT/pages/index.adoc",
            "3  Read xref:alpha::guide.adoc#setup[Alpha's set-up].",
        ]
    );

    // A click opens the page at the reference.
    click("reference-2", &mut cx);
    let opened = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert!(
        opened.ends_with("beta/modules/ROOT/pages/index.adoc"),
        "{opened:?}"
    );
}

#[gpui::test]
fn inspect_attribute_shows_where_its_value_comes_from_and_opens_one(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "docs/antora.yml",
        "name: guide\nversion: '1.0'\nasciidoc:\n  attributes:\n    edition: Standard@\n",
    );
    let text = "= Index\n:edition: Enterprise\n\nThe {edition} edition.\n";
    write("docs/modules/ROOT/pages/index.adoc", text);
    let page = root.join("docs/modules/ROOT/pages/index.adoc");
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    source_caret(&workspace, text.find("{edition}").unwrap() + 2, &mut cx);

    cx.dispatch_action(crate::editor::bindings::InspectAttribute);
    cx.run_until_parked();
    let rows = cx.update(|_, cx| workspace.read(cx).attribute_for_test(cx));
    assert_eq!(
        rows,
        [
            "edition is “Enterprise” here",
            "antora.yml  Standard  soft set, overridden by this page  docs/antora.yml:5",
            "✓ This page  Enterprise  wins  docs/modules/ROOT/pages/index.adoc:2",
        ]
    );

    // A click opens antora.yml at the attribute.
    click("attribute-row-0", &mut cx);
    let opened = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .path
            .clone()
    });
    assert!(opened.ends_with("docs/antora.yml"), "{opened:?}");
}

#[gpui::test]
fn go_to_symbol_opens_a_section_in_another_component(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("alpha/antora.yml", "name: alpha\nversion: '1.0'\n");
    write(
        "alpha/modules/ROOT/pages/index.adoc",
        "= Alpha\n\nWelcome.\n",
    );
    write("beta/antora.yml", "name: beta\nversion: ~\n");
    let guide = "= Guide\n\n== Before\n\nFirst.\n\n== Installing the Server\n\nThen.\n";
    write("beta/modules/admin/pages/guide.adoc", guide);
    let alpha = root.join("alpha/modules/ROOT/pages/index.adoc");
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![alpha.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    let active_path = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let engine = &app.read(cx).engine;
            engine
                .document(engine.active().unwrap())
                .unwrap()
                .path
                .clone()
        })
    };
    let caret = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .active_editor_for_test()
                .unwrap()
                .read(cx)
                .cursor(cx)
        })
    };

    cx.simulate_keystrokes("secondary-t");
    cx.run_until_parked();
    cx.simulate_input("instal serv");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        active_path(&mut cx),
        root.join("beta/modules/admin/pages/guide.adoc")
    );
    assert_eq!(caret(&mut cx), guide.find("Installing").unwrap());

    // In the page, with the page's own symbols.
    cx.simulate_keystrokes("secondary-r");
    cx.run_until_parked();
    cx.simulate_input("bef");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(caret(&mut cx), guide.find("Before").unwrap());

    // Back returns to the section gone to first, then to Alpha.
    cx.simulate_keystrokes("ctrl--");
    cx.run_until_parked();
    assert_eq!(caret(&mut cx), guide.find("Installing").unwrap());
    cx.simulate_keystrokes("ctrl--");
    cx.run_until_parked();
    assert_eq!(active_path(&mut cx), alpha);
}

#[gpui::test]
fn f2_on_a_heading_renames_its_section_id(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\n== First Steps\n\nSee <<_first_steps>>.\n";
    std::fs::write(&page, text).unwrap();
    std::fs::write(
        root.join("other.adoc"),
        "= Other\n\nRead xref:page.adoc#_first_steps[the first steps].\n",
    )
    .unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let heading = text.find("First").unwrap();
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(heading, heading), window, cx)
        });
    });
    cx.run_until_parked();

    // F2 asks for the new id, starting from the generated one; Enter previews, Enter applies.
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("begin");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\n[[begin]]\n== First Steps\n\nSee <<begin>>.\n"
    );
    let other = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let other = engine.document_for_path(&root.join("other.adoc")).unwrap();
        engine.document(other).unwrap().text_string()
    });
    assert_eq!(
        other,
        "= Other\n\nRead xref:page.adoc#begin[the first steps].\n"
    );
}

/// A page open in the workspace, with every start-up event drained, for counting renders.
fn settled_workspace(
    text: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    std::fs::write(&page, text).unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| workspace.read(cx).active_editor_for_test().is_some())
    }));
    settle(&app, &mut cx);
    (directory, app, workspace, cx)
}

/// Lets every debounce run out and drains what it produced.
fn settle(app: &Entity<AppState>, cx: &mut VisualTestContext) {
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        cx.update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn typing_renders_the_workspace_once_per_keystroke(cx: &mut TestAppContext) {
    use crate::renders::{self, View};
    let (_directory, app, _workspace, mut cx) = settled_workspace("= Page\n\nSome words.\n", cx);
    renders::reset();
    let mut each = Vec::new();
    for key in "a b c d e f g h i j".split(' ') {
        let before = renders::count(View::Workspace);
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        each.push(renders::count(View::Workspace) - before);
    }
    let typed = renders::count(View::Workspace);
    settle(&app, &mut cx);
    let settled = renders::count(View::Workspace) - typed;
    assert!(document_text(&app, &mut cx).contains("abcdefghij"));
    // Once per keystroke, for the caret's line and column in the status bar, and once more as
    // the first one marks the page's tab unsaved.
    assert_eq!(each, [2, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
    assert!(
        settled <= 4,
        "the settles rendered the workspace {settled} times"
    );
    // The editor redraws for its own text, not for the settles.
    assert!(
        renders::count(View::Editor) <= 12,
        "{}",
        renders::count(View::Editor)
    );
}

#[gpui::test]
fn word_count_change_does_not_redraw_the_editor(cx: &mut TestAppContext) {
    use crate::renders::{self, View};
    let (_directory, app, _workspace, mut cx) = settled_workspace("= Page\n\nSome words.\n", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    renders::reset();
    cx.update(|_, cx| {
        app.update(cx, |_, cx| {
            cx.emit(adoc_engine::EngineEvent::WordCountChanged(id))
        })
    });
    cx.run_until_parked();
    eprintln!(
        "word count: workspace {}, editor {}",
        renders::count(View::Workspace),
        renders::count(View::Editor)
    );
    // The status bar shows it; the editor does not.
    assert!(renders::count(View::Workspace) <= 1);
    assert_eq!(renders::count(View::Editor), 0);

    // An event no part of the workspace window shows draws nothing.
    renders::reset();
    cx.update(|_, cx| {
        app.update(cx, |_, cx| {
            cx.emit(adoc_engine::EngineEvent::DirectoryListed(
                std::path::PathBuf::from("/elsewhere"),
            ))
        })
    });
    cx.run_until_parked();
    assert_eq!(renders::count(View::Workspace), 0);
    assert_eq!(renders::count(View::Editor), 0);
}

/// The visual editor draws the engine's misspellings, so a spelling change redraws it; an event
/// it does not draw, such as a word count, does not.
#[gpui::test]
fn the_visual_editor_redraws_for_spelling_but_not_word_counts(cx: &mut TestAppContext) {
    use crate::renders::{self, View};
    let (app, _, _visual, id, mut cx) = visual_workspace("= Page\n\nSome wrods here.\n", cx);
    cx.run_until_parked();
    renders::reset();
    cx.update(|_, cx| {
        app.update(cx, |_, cx| {
            cx.emit(adoc_engine::EngineEvent::WordCountChanged(id))
        })
    });
    cx.run_until_parked();
    assert_eq!(renders::count(View::Visual), 0);
    cx.update(|_, cx| {
        app.update(cx, |_, cx| {
            cx.emit(adoc_engine::EngineEvent::SpellingChanged(id))
        })
    });
    cx.run_until_parked();
    assert_eq!(renders::count(View::Visual), 1);
}

#[gpui::test]
fn a_restored_session_s_pages_open_after_the_first_draw(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let one = adoc_index::normalize_path(&pages.path().join("one.adoc"));
    let two = adoc_index::normalize_path(&pages.path().join("two.adoc"));
    std::fs::write(&one, "= One\n\nThe first page.\n").unwrap();
    std::fs::write(&two, "= Two\n\nThe second page.\n").unwrap();
    let caret = "= Two\n\nThe second".len();
    // The session before ended with the source page active and the visual one behind it.
    {
        let mut engine = Engine::new(settings_in(config.path()));
        engine.enable_sessions();
        let one = engine.open(&one).unwrap();
        let two = engine.open(&two).unwrap();
        engine
            .invoke(ids::VIEW_SHOW_VISUAL, CommandArgs::Document(two))
            .unwrap();
        engine.set_active(one);
        engine
            .write_session(&std::collections::HashMap::from([(one, 0), (two, caret)]))
            .unwrap();
    }

    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let mut workspace = None;
    let mut opened_while_built = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| WorkspaceView::new(app.clone(), None, Vec::new(), window, cx));
        // GPUI draws the window as soon as it is built; nothing of the session is open yet.
        opened_while_built = Some(app.read(cx).engine.tab_order().len());
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    assert_eq!(opened_while_built, Some(0));
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_count(cx)), 2);

    // The visual page behind has no model until it is shown; then its caret comes back.
    let two = cx.update(|_, cx| app.read(cx).engine.document_for_path(&two).unwrap());
    assert!(cx.update(|_, cx| app.read(cx).engine.visual(two).is_none()));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.engine.set_active(two);
            app.drain(cx);
        });
    });
    cx.run_until_parked();
    let head = cx.update(|_, cx| {
        let visual = workspace.read(cx).visual_for_test(two).unwrap();
        visual.read(cx).selection().head
    });
    assert_eq!(head, caret);
}

/// A page whose earlier line changes on disk while the caret is on its last.
const BEFORE_RELOAD: &str = "= Page\n\nFirst.\n\nLast.\n";

fn reload_with_an_earlier_line_changed(
    app: &Entity<AppState>,
    id: adoc_engine::DocumentId,
    cx: &mut VisualTestContext,
) -> String {
    let path = cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().path.clone());
    let after = BEFORE_RELOAD.replace("First.", "First, changed.");
    std::fs::write(&path, &after).unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::DOCUMENT_RELOAD, CommandArgs::Document(id), cx)
                .unwrap();
        });
    });
    cx.run_until_parked();
    after
}

#[gpui::test]
fn caret_survives_an_edit_elsewhere(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, BEFORE_RELOAD).unwrap();
    let mut engine = Engine::new(Settings::default());
    let id = engine.open(&page).unwrap();
    let app = app_with(engine, cx);
    let (editor, window) = editor_window(&app, id, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let end = BEFORE_RELOAD.len() - 1;
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(end, end), window, cx);
        });
    });
    cx.run_until_parked();

    let after = reload_with_an_earlier_line_changed(&app, id, &mut cx);
    assert_eq!(widget_text(&editor, &mut cx), after);
    let moved = end + ", changed".len();
    assert_eq!(cx.update(|_, cx| editor.read(cx).cursor(cx)), moved);
}

#[gpui::test]
fn visual_caret_survives_an_edit_elsewhere(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) = visual_workspace(BEFORE_RELOAD, cx);
    let end = BEFORE_RELOAD.len() - 1;
    place_caret(&visual, end, &mut cx);

    reload_with_an_earlier_line_changed(&app, id, &mut cx);
    let selection = cx.update(|_, cx| visual.read(cx).selection());
    let moved = end + ", changed".len();
    assert_eq!((selection.anchor, selection.head), (moved, moved));
}

#[gpui::test]
fn a_failed_command_is_reported_once(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    // There is nowhere to go back to.
    cx.dispatch_action(crate::editor::bindings::GoBack);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len()),
        1
    );
}

#[gpui::test]
fn a_save_conflict_asks_without_a_notification(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.simulate_input("x");
    // Someone else writes the file before the page is saved.
    std::fs::write(&page, "= Changed elsewhere\n").unwrap();
    cx.dispatch_action(crate::editor::bindings::Save);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len()),
        0
    );
}

/// A window on one page with an unsaved edit.
fn window_with_an_unsaved_page(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.simulate_input("x");
    cx.run_until_parked();
    (directory, page, app, cx)
}

/// The pages with unsaved edits, read without the window, which may have closed.
fn unsaved(app: &Entity<AppState>, cx: &mut VisualTestContext) -> usize {
    cx.cx.update(|cx| {
        app.read(cx)
            .engine
            .documents()
            .filter(|document| document.dirty)
            .count()
    })
}

/// Whether the test's one window is still open.
fn window_is_open(cx: &mut VisualTestContext) -> bool {
    cx.cx.update(|cx| !cx.windows().is_empty())
}

#[gpui::test]
fn closing_the_window_asks_about_unsaved_pages(cx: &mut TestAppContext) {
    let (_directory, page, app, mut cx) = window_with_an_unsaved_page(cx);
    assert!(!cx.simulate_close(), "the window stays while it asks");
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    // Cancel keeps the window and the edit.
    click_selector("close-window-cancel", gpui::MouseButton::Left, &mut cx);
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(window_is_open(&mut cx));
    assert_eq!(unsaved(&app, &mut cx), 1);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Page\n");
}

#[gpui::test]
fn closing_the_window_can_save_first(cx: &mut TestAppContext) {
    let (_directory, page, app, mut cx) = window_with_an_unsaved_page(cx);
    assert!(!cx.simulate_close());
    cx.run_until_parked();
    click_selector("close-window-save", gpui::MouseButton::Left, &mut cx);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "x= Page\n");
    assert_eq!(unsaved(&app, &mut cx), 0);
    assert!(!window_is_open(&mut cx));
}

#[gpui::test]
fn closing_the_window_can_discard(cx: &mut TestAppContext) {
    let (_directory, page, app, mut cx) = window_with_an_unsaved_page(cx);
    assert!(!cx.simulate_close());
    cx.run_until_parked();
    click_selector("close-window-discard", gpui::MouseButton::Left, &mut cx);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Page\n");
    // Closed without saving, so recovery has nothing to offer back.
    assert_eq!(unsaved(&app, &mut cx), 0);
    assert!(!window_is_open(&mut cx));
}

#[gpui::test]
fn a_window_with_nothing_unsaved_closes_at_once(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    assert!(cx.simulate_close());
}

/// The path of the first node of `visual`'s model that `wanted` picks, as its debug
/// selectors spell it.
fn visual_path(
    visual: &Entity<crate::visual::VisualView>,
    cx: &mut VisualTestContext,
    wanted: impl Fn(&adoc_engine::Node) -> bool,
) -> String {
    fn find(
        nodes: &[adoc_engine::Node],
        path: &mut Vec<usize>,
        wanted: &dyn Fn(&adoc_engine::Node) -> bool,
    ) -> Option<Vec<usize>> {
        for (index, node) in nodes.iter().enumerate() {
            path.push(index);
            if wanted(node) {
                return Some(path.clone());
            }
            if let Some(found) = find(&node.children, path, wanted) {
                return Some(found);
            }
            path.pop();
        }
        None
    }
    cx.update(|_, cx| {
        let shown = visual.read(cx).shown().cloned().expect("a model");
        let path = find(&shown.model.blocks, &mut Vec::new(), &wanted).expect("the node");
        path.iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join("-")
    })
}

#[gpui::test]
fn a_paragraph_without_substitutions_is_drawn_with_its_asterisks(cx: &mut TestAppContext) {
    let text = "= Page\n\n[subs=none]\nSome *literal stars* here.\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    draw_visual(&visual, &mut cx);
    let path = visual_path(&visual, &mut cx, |node| {
        node.kind == adoc_engine::NodeKind::Paragraph
    });
    assert!(
        cx.debug_bounds(format!("visual-parsed-{path}").leak())
            .is_some(),
        "drawn as parsed"
    );
    // What it is drawn from keeps the asterisks.
    let parsed = cx.update(|_, cx| {
        let shown = visual.read(cx).shown().cloned().unwrap();
        shown
            .view
            .blocks
            .iter()
            .find_map(|block| match &block.kind {
                adoc_render::ViewKind::Paragraph(content) => {
                    Some(adoc_render::ViewInline::plain_text(content))
                }
                _ => None,
            })
            .unwrap()
    });
    assert_eq!(parsed, "Some *literal stars* here.");
}

#[gpui::test]
fn a_bibliography_item_is_drawn_without_a_stray_marker(cx: &mut TestAppContext) {
    let text = "= Page\n\n[bibliography]\n== References\n\n* [[[ref]]] Reference.\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    draw_visual(&visual, &mut cx);
    let path = visual_path(&visual, &mut cx, |node| {
        matches!(node.kind, adoc_engine::NodeKind::ListItem { .. })
    });
    assert!(
        cx.debug_bounds(format!("visual-parsed-{path}").leak())
            .is_some(),
        "drawn as parsed"
    );
    let parsed = cx.update(|_, cx| {
        let shown = visual.read(cx).shown().cloned().unwrap();
        let mut stack: Vec<&adoc_render::ViewBlock> = shown.view.blocks.iter().collect();
        while let Some(block) = stack.pop() {
            if let adoc_render::ViewKind::List { items, .. } = &block.kind {
                return adoc_render::ViewInline::plain_text(&items[0].content);
            }
            stack.extend(block.child_refs());
        }
        panic!("no list");
    });
    assert!(!parsed.contains("[]"), "{parsed:?}");
    assert!(parsed.contains("Reference."), "{parsed:?}");
}

#[gpui::test]
fn every_engine_tab_has_a_tab_after_apply(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\n== First Steps\n\nSee <<_first_steps>>.\n";
    std::fs::write(&page, text).unwrap();
    let other = root.join("other.adoc");
    std::fs::write(
        &other,
        "= Other\n\nRead xref:page.adoc#_first_steps[the first steps].\n",
    )
    .unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    let heading = text.find("First").unwrap();
    cx.update(|window, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(heading, heading), window, cx)
        });
    });
    cx.run_until_parked();
    // Renaming the section id rewrites `other.adoc` too, which is not open.
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("begin");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    // The engine opened it, unsaved; the strip shows it, and the page stays active.
    let (order, active) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        (engine.tab_order().to_vec(), engine.active())
    });
    assert_eq!(order.len(), 2);
    assert_eq!(cx.update(|_, cx| workspace.read(cx).tab_items(cx)), order);
    assert!(
        cx.debug_bounds("editor-tab-1").is_some(),
        "a tab for other.adoc"
    );
    assert_eq!(
        active,
        cx.update(|_, cx| app.read(cx).engine.document_for_path(&page))
    );
    // Its tab shows it.
    click_selector("editor-tab-1", gpui::MouseButton::Left, &mut cx);
    let shown = cx.update(|_, cx| {
        let editor = workspace.read(cx).active_editor_for_test().unwrap().clone();
        let document = editor.read(cx).document();
        app.read(cx).engine.document(document).unwrap().path.clone()
    });
    assert_eq!(shown, other);
}

// --- the link graph ---------------------------------------------------------------------------

/// A copy of the graph fixture open in a workspace window, its graph built, with `pages` open.
fn graph_workspace(
    pages: &[&str],
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("docs"));
    copy_tree(&fixture("graph"), &root);
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let files: Vec<PathBuf> = pages.iter().map(|page| root.join(page)).collect();
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(app.clone(), Some(root.clone()), files.clone(), window, cx)
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| app.read(cx).engine.graph_revision() > 0)
    }));
    (directory, root, app, workspace, cx)
}

const GRAPH_PAGES: &str = "guide/modules/ROOT/pages";

fn graph_key(path: &Path) -> adoc_engine::GraphKey {
    adoc_engine::GraphKey::File(std::sync::Arc::from(
        adoc_index::normalize_path(path).as_path(),
    ))
}

/// Opens the graph window from the workspace, returning its view and a context over it.
fn open_graph_window(
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) -> (
    WindowHandle<Root>,
    Entity<crate::graph_view::GraphView>,
    VisualTestContext,
) {
    cx.dispatch_action(crate::editor::bindings::ShowGraph);
    cx.run_until_parked();
    let (handle, view) = cx
        .update(|_, cx| workspace.read(cx).graph_window_for_test().cloned())
        .expect("the graph window opened");
    let mut graph_cx = VisualTestContext::from_window(handle.into(), &cx.cx);
    graph_cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        view.update(cx, |view, _| view.settle_for_test());
        window.refresh();
    });
    graph_cx.run_until_parked();
    (handle, view, graph_cx)
}

/// The active page's path, and whether it is in the preview tab.
fn active_page(app: &Entity<AppState>, cx: &mut VisualTestContext) -> Option<(PathBuf, bool)> {
    cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.active()?;
        Some((
            engine.document(id)?.path.clone(),
            engine.is_preview(adoc_engine::TabItem::Document(id)),
        ))
    })
}

#[gpui::test]
fn graph_window_opens_and_shows_the_workspace(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, _graph_cx) = open_graph_window(&workspace, &mut cx);
    let (shown, expected) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let expected = engine.graph(
            &adoc_engine::GraphScope::Workspace,
            &engine.settings().graph.filter(),
        );
        (view.read(cx).snapshot_for_test().clone(), expected)
    });
    assert_eq!(shown, expected);
    assert!(shown
        .node(&graph_key(&root.join(GRAPH_PAGES).join("orphan.adoc")))
        .is_some());
}

#[gpui::test]
fn the_graph_window_has_a_title_bar_above_its_toolbar(cx: &mut TestAppContext) {
    // The window's title bar is transparent, so without a drawn one its toolbar sat under the
    // macOS window buttons, and on Windows and Linux there were no window buttons at all.
    let (_directory, _root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, _view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let search = graph_cx
        .debug_bounds("graph-search")
        .expect("the search field is shown");
    assert!(
        search.origin.y >= gpui_component::TITLE_BAR_HEIGHT,
        "the search field starts at {:?}, inside the title bar",
        search.origin.y
    );
}

#[gpui::test]
fn clicking_a_node_opens_its_page_as_a_preview(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let install = root.join(GRAPH_PAGES).join("install.adoc");
    let at = graph_cx
        .update(|_, cx| view.read(cx).node_position_for_test(&graph_key(&install)))
        .unwrap();
    graph_cx.simulate_click(at, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        == Some((install.clone(), true))));
    assert_eq!(
        graph_cx.update(|_, cx| view.read(cx).selected_for_test().cloned()),
        Some(graph_key(&install))
    );
}

#[gpui::test]
fn double_clicking_a_node_keeps_its_page_open(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let configure = root.join(GRAPH_PAGES).join("configure.adoc");
    let at = graph_cx
        .update(|_, cx| view.read(cx).node_position_for_test(&graph_key(&configure)))
        .unwrap();
    for clicks in 1..=2 {
        graph_cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: clicks,
            first_mouse: false,
        });
        graph_cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: clicks,
        });
    }
    graph_cx.run_until_parked();
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        == Some((configure.clone(), false))));
}

#[gpui::test]
fn graph_window_refreshes_on_graph_changed(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) =
        graph_workspace(&["guide/modules/ROOT/pages/orphan.adoc"], cx);
    let (_, view, _graph_cx) = open_graph_window(&workspace, &mut cx);
    let orphan = graph_key(&root.join(GRAPH_PAGES).join("orphan.adoc"));
    let index = graph_key(&root.join(GRAPH_PAGES).join("index.adoc"));
    let linked = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.read(cx)
                .snapshot_for_test()
                .edges
                .iter()
                .any(|edge| edge.from == orphan && edge.to == index)
        })
    };
    assert!(!linked(&mut cx));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            let end = app.engine.document(id).unwrap().text.len();
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(end, end),
                    text: "See xref:index.adoc[].\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| linked(cx)));
}

#[gpui::test]
fn opening_the_graph_again_focuses_its_window(cx: &mut TestAppContext) {
    let (_directory, _root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (first, _, _graph_cx) = open_graph_window(&workspace, &mut cx);
    let windows = cx.update(|_, cx| cx.windows().len());
    let (second, _, _graph_cx) = open_graph_window(&workspace, &mut cx);
    assert_eq!(first.window_id(), second.window_id());
    assert_eq!(cx.update(|_, cx| cx.windows().len()), windows);
}

#[gpui::test]
fn graph_window_reopens_where_it_was(cx: &mut TestAppContext) {
    let (_directory, _root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (handle, _, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let opened = graph_cx.update(|window, _| window.bounds());
    assert_eq!(opened.size, size(px(1100.), px(760.)));
    graph_cx.simulate_resize(size(px(900.), px(600.)));
    let placement = cx
        .update(|_, cx| app.read(cx).engine.graph_window())
        .unwrap();
    assert_eq!((placement.width, placement.height), (900., 600.));

    cx.update(|_, cx| {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    });
    cx.run_until_parked();
    let (reopened, _, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    assert_ne!(reopened.window_id(), handle.window_id());
    let bounds = graph_cx.update(|window, _| window.bounds());
    assert_eq!(bounds.size, size(px(900.), px(600.)));
    assert_eq!(
        (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
        (placement.x, placement.y)
    );
}

#[gpui::test]
fn graph_window_off_screen_is_recentred(cx: &mut TestAppContext) {
    let (_directory, _root, app, workspace, mut cx) = graph_workspace(&[], cx);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.engine.set_graph_window(adoc_engine::WindowPlacement {
                x: 5000.,
                y: 4000.,
                width: 2400.,
                height: 1500.,
                maximised: false,
            });
        });
    });
    let (_, _, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let display = graph_cx.update(|_, cx| cx.primary_display().unwrap().bounds());
    let bounds = graph_cx.update(|window, _| window.bounds());
    assert!(bounds.size.width <= display.size.width && bounds.size.height <= display.size.height);
    assert_eq!(bounds.center(), display.center());
}

/// The Graph panel, shown, with `page` active.
fn graph_panel(
    page: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<crate::graph_view::GraphView>,
    VisualTestContext,
) {
    let (directory, root, app, workspace, mut cx) = graph_workspace(&[page], cx);
    let panel = cx.update(|_, cx| {
        workspace.update(cx, |workspace, cx| workspace.show_graph_panel_for_test(cx))
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (directory, root, app, panel, cx)
}

fn panel_nodes(
    panel: &Entity<crate::graph_view::GraphView>,
    root: &Path,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| {
        panel
            .read(cx)
            .snapshot_for_test()
            .nodes
            .iter()
            .filter_map(|node| {
                node.key.path().map(|path| {
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
            })
            .collect()
    })
}

#[gpui::test]
fn local_graph_follows_the_active_tab(cx: &mut TestAppContext) {
    let (_directory, root, app, panel, mut cx) =
        graph_panel("guide/modules/ROOT/pages/configure.adoc", cx);
    assert_eq!(
        panel_nodes(&panel, &root, &mut cx),
        [
            format!("{GRAPH_PAGES}/configure.adoc"),
            format!("{GRAPH_PAGES}/index.adoc"),
            format!("{GRAPH_PAGES}/install.adoc"),
        ]
    );
    let api = root.join("reference/modules/ROOT/pages/api.adoc");
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::DOCUMENT_OPEN, CommandArgs::Path(api.clone()), cx)
                .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        panel_nodes(&panel, &root, cx)
            == [
                format!("{GRAPH_PAGES}/index.adoc"),
                "reference/modules/ROOT/pages/api.adoc".to_owned(),
            ]
    }));
}

#[gpui::test]
fn local_graph_is_empty_for_an_image(cx: &mut TestAppContext) {
    let (_directory, root, app, panel, mut cx) =
        graph_panel("guide/modules/ROOT/pages/configure.adoc", cx);
    let picture = root.join("picture.svg");
    std::fs::write(
        &picture,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#,
    )
    .unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::DOCUMENT_OPEN, CommandArgs::Path(picture.clone()), cx)
                .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        panel_nodes(&panel, &root, cx).is_empty()
            && cx.debug_bounds("graph-message-No page").is_some()
    }));
}

#[gpui::test]
fn local_graph_lists_links_and_backlinks(cx: &mut TestAppContext) {
    let (_directory, _root, _app, _panel, mut cx) =
        graph_panel("guide/modules/ROOT/pages/install.adoc", cx);
    // Configure is linked by an xref and a navigation entry: one row.
    assert!(cx.debug_bounds("graph-out-Configure").is_some());
    assert!(cx.debug_bounds("graph-back-Home").is_some());
    assert!(cx.debug_bounds("graph-back-Users").is_some());
}

#[gpui::test]
fn local_graph_shows_the_place_in_navigation(cx: &mut TestAppContext) {
    let (_directory, root, app, _panel, mut cx) =
        graph_panel("guide/modules/ROOT/pages/configure.adoc", cx);
    assert!(cx.debug_bounds("graph-trail-0").is_some());
    assert!(cx.debug_bounds("graph-trail-none").is_none());

    let orphan = root.join(GRAPH_PAGES).join("orphan.adoc");
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::DOCUMENT_OPEN, CommandArgs::Path(orphan.clone()), cx)
                .unwrap();
        });
    });
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("graph-trail-none").is_some()
    }));
}

fn mouse(
    cx: &mut VisualTestContext,
    down: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    up_modifiers: gpui::Modifiers,
) {
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(down, left, gpui::Modifiers::none());
    // In steps, as a hand moves, past the distance a click may wander.
    for step in 1..=4 {
        let at = gpui::point(
            down.x + (to.x - down.x) * (step as f32 / 4.),
            down.y + (to.y - down.y) * (step as f32 / 4.),
        );
        cx.simulate_event(gpui::MouseMoveEvent {
            position: at,
            pressed_button: Some(left),
            modifiers: gpui::Modifiers::none(),
        });
    }
    cx.simulate_mouse_up(to, left, up_modifiers);
    cx.run_until_parked();
}

fn near(a: gpui::Point<gpui::Pixels>, b: gpui::Point<gpui::Pixels>) -> bool {
    f32::from((a.x - b.x).abs()) < 1.0 && f32::from((a.y - b.y).abs()) < 1.0
}

#[gpui::test]
fn graph_canvas_pans_and_zooms_around_the_pointer(cx: &mut TestAppContext) {
    let (_directory, root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let install = graph_key(&root.join(GRAPH_PAGES).join("install.adoc"));
    let position = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).node_position_for_test(&install).unwrap())
    };
    // Dragging the background, from the canvas's corner where no node is, pans.
    let canvas = graph_cx.debug_bounds("graph-canvas").unwrap();
    let before = position(&mut graph_cx);
    let from = canvas.origin + gpui::point(px(6.), px(6.));
    mouse(
        &mut graph_cx,
        from,
        from + gpui::point(px(50.), px(30.)),
        gpui::Modifiers::none(),
    );
    assert!(near(
        position(&mut graph_cx),
        before + gpui::point(px(50.), px(30.))
    ));

    // The wheel zooms in around the pointer: the node under it stays put, its neighbours
    // move away.
    let zoom = graph_cx.update(|_, cx| view.read(cx).zoom_for_test());
    let at = position(&mut graph_cx);
    graph_cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(120.))),
        modifiers: gpui::Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    graph_cx.run_until_parked();
    assert!(graph_cx.update(|_, cx| view.read(cx).zoom_for_test()) > zoom);
    assert!(near(position(&mut graph_cx), at));
    // A pinch zooms out the same way.
    graph_cx.simulate_event(gpui::PinchEvent {
        position: at,
        delta: -0.5,
        modifiers: gpui::Modifiers::none(),
        phase: gpui::TouchPhase::Moved,
    });
    graph_cx.run_until_parked();
    assert!(graph_cx.update(|_, cx| view.read(cx).zoom_for_test()) <= zoom);
    assert!(near(position(&mut graph_cx), at));
}

#[gpui::test]
fn dragging_a_node_pins_it_and_alt_lets_it_go(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let orphan = graph_key(&root.join(GRAPH_PAGES).join("orphan.adoc"));
    let start = graph_cx.update(|_, cx| view.read(cx).node_position_for_test(&orphan).unwrap());
    // Towards the middle of the canvas, away from the window's edge.
    let middle = graph_cx.debug_bounds("graph-canvas").unwrap().center();
    let drop = gpui::point(
        start.x + (middle.x - start.x) * 0.5,
        start.y + (middle.y - start.y) * 0.5,
    );
    mouse(&mut graph_cx, start, drop, gpui::Modifiers::none());
    assert!(graph_cx.update(|_, cx| view.read(cx).is_pinned_for_test(&orphan)));
    // Let the others settle around it: it stays where it was dropped.
    for _ in 0..50 {
        graph_cx.update(|window, _| window.refresh());
        graph_cx.run_until_parked();
    }
    let pinned = graph_cx.update(|_, cx| view.read(cx).node_position_for_test(&orphan).unwrap());
    assert!(near(pinned, drop), "{pinned:?} vs {drop:?}");
    // A drag is not a click: nothing opened.
    assert_eq!(active_page(&app, &mut cx), None);

    let alt = gpui::Modifiers {
        alt: true,
        ..gpui::Modifiers::none()
    };
    mouse(
        &mut graph_cx,
        pinned,
        pinned + gpui::point(px(10.), px(10.)),
        alt,
    );
    assert!(!graph_cx.update(|_, cx| view.read(cx).is_pinned_for_test(&orphan)));
}

#[gpui::test]
fn creating_a_ghosts_page_from_its_menu_opens_it(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    click_selector("graph-unresolved", gpui::MouseButton::Left, &mut graph_cx);
    let ghost = adoc_engine::GraphKey::Unresolved("missing.adoc".to_owned());
    let at = graph_cx.update(|_, cx| view.read(cx).node_position_for_test(&ghost).unwrap());
    graph_cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    graph_cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    // Create Page is the menu's last item.
    graph_cx.simulate_keystrokes("up enter");
    graph_cx.run_until_parked();

    let page = root.join(GRAPH_PAGES).join("missing.adoc");
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Missing\n");
    assert_eq!(
        active_page(&app, &mut cx).map(|(path, _)| path),
        Some(adoc_index::normalize_path(&page))
    );
    let made = graph_key(&page);
    assert!(drain_until(&app, &mut cx, |cx| cx.update(|_, cx| {
        let snapshot = view.read(cx).snapshot_for_test();
        snapshot.node(&made).is_some() && snapshot.node(&ghost).is_none()
    })));
}

/// Right-clicks `key`'s node in the graph window and chooses the item `keys` reach.
fn choose_from_node_menu(
    view: &Entity<crate::graph_view::GraphView>,
    key: &adoc_engine::GraphKey,
    keys: &str,
    graph_cx: &mut VisualTestContext,
) {
    let at = graph_cx.update(|_, cx| view.read(cx).node_position_for_test(key).unwrap());
    graph_cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    graph_cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    graph_cx.simulate_keystrokes(keys);
    graph_cx.run_until_parked();
}

#[gpui::test]
fn linking_the_active_page_from_the_graph_writes_an_xref_and_an_include(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) =
        graph_workspace(&["guide/modules/ROOT/pages/orphan.adoc"], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let orphan = graph_key(&root.join(GRAPH_PAGES).join("orphan.adoc"));
    let configure = graph_key(&root.join(GRAPH_PAGES).join("configure.adoc"));
    let note = graph_key(&root.join("guide/modules/ROOT/partials/note.adoc"));
    // Open, Open to the Side, then Insert Xref at Caret on a page and Include at Caret on a
    // partial.
    choose_from_node_menu(&view, &configure, "down down down enter", &mut graph_cx);
    choose_from_node_menu(&view, &note, "down down down enter", &mut graph_cx);

    let text = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.active().unwrap())
            .unwrap()
            .text
            .to_string()
    });
    assert!(text.contains("xref:configure.adoc[]"), "{text}");
    assert!(text.contains("\ninclude::partial$note.adoc[]"), "{text}");
    assert!(drain_until(&app, &mut cx, |cx| cx.update(|_, cx| {
        let snapshot = view.read(cx).snapshot_for_test();
        let linked = |to: &adoc_engine::GraphKey, kind| {
            snapshot
                .edges
                .iter()
                .any(|edge| edge.from == orphan && edge.to == *to && edge.kind == kind)
        };
        linked(&configure, adoc_engine::EdgeKind::Xref)
            && linked(&note, adoc_engine::EdgeKind::Include)
    })));
}

#[gpui::test]
fn creating_a_ghost_includes_partial_from_its_menu_opens_it(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) =
        graph_workspace(&["guide/modules/ROOT/pages/orphan.adoc"], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            let end = app.engine.document(id).unwrap().text.len();
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(end, end),
                    text: "\ninclude::partial$tips.adoc[]\n".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    click_selector("graph-unresolved", gpui::MouseButton::Left, &mut graph_cx);
    let ghost = adoc_engine::GraphKey::Unresolved("partial$tips.adoc".to_owned());
    assert!(drain_until(&app, &mut cx, |cx| cx.update(|_, cx| {
        view.read(cx).snapshot_for_test().node(&ghost).is_some()
    })));
    // Create Page, disabled, then Create Partial, the menu's last item.
    choose_from_node_menu(&view, &ghost, "up enter", &mut graph_cx);

    let partial = root.join("guide/modules/ROOT/partials/tips.adoc");
    assert_eq!(std::fs::read_to_string(&partial).unwrap(), "");
    assert_eq!(
        active_page(&app, &mut cx).map(|(path, _)| path),
        Some(adoc_index::normalize_path(&partial))
    );
}

/// Exports the graph to `output`, answering the save dialog.
fn export_graph_to(output: &Path, cx: &mut VisualTestContext) {
    cx.dispatch_action(crate::editor::bindings::ExportGraph);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    let chosen = output.to_path_buf();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
}

#[gpui::test]
fn exporting_the_graph_writes_an_svg_and_a_png(cx: &mut TestAppContext) {
    let (directory, _root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    // With no graph window, the workspace's graph is laid out afresh.
    let svg = directory.path().join("graph.svg");
    export_graph_to(&svg, &mut cx);
    let text = std::fs::read_to_string(&svg).unwrap();
    assert!(text.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(text.contains(">Install</text>"), "{text}");
    assert_eq!(text.matches("class=\"node nav\"").count(), 1);

    // With the window open, its drawing, as a PNG.
    let (_, view, _graph_cx) = open_graph_window(&workspace, &mut cx);
    let drawn = cx.update(|_, cx| view.read(cx).to_svg(false, cx));
    assert!(drawn.contains(">Install</text>"));
    let png = directory.path().join("graph.png");
    export_graph_to(&png, &mut cx);
    let bytes = std::fs::read(&png).unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let image = image::load_from_memory(&bytes).unwrap();
    assert!(image.width() > 100 && image.height() > 100);
}

#[gpui::test]
fn shift_clicking_two_nodes_shows_the_path_between_them(cx: &mut TestAppContext) {
    let (_directory, root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let page = |name: &str| graph_key(&root.join(GRAPH_PAGES).join(name));
    let (home, install, configure, orphan) = (
        page("index.adoc"),
        page("install.adoc"),
        page("configure.adoc"),
        page("orphan.adoc"),
    );
    let users = graph_key(&root.join("guide/modules/admin/pages/users.adoc"));
    let click = |key: &adoc_engine::GraphKey, modifiers, graph_cx: &mut VisualTestContext| {
        let at = graph_cx.update(|_, cx| view.read(cx).node_position_for_test(key).unwrap());
        graph_cx.simulate_click(at, modifiers);
        graph_cx.run_until_parked();
    };
    let shift = gpui::Modifiers {
        shift: true,
        ..gpui::Modifiers::none()
    };
    let steps = |graph_cx: &mut VisualTestContext| {
        [
            "graph-path-step-0",
            "graph-path-step-1",
            "graph-path-step-2",
            "graph-path-step-3",
        ]
        .into_iter()
        .filter(|selector| graph_cx.debug_bounds(selector).is_some())
        .count()
    };
    click(&home, gpui::Modifiers::none(), &mut graph_cx);
    click(&configure, shift, &mut graph_cx);
    // Home → Install → Configure, listed in order; everything else dimmed.
    assert_eq!(steps(&mut graph_cx), 3);
    let dimmed = graph_cx.update(|_, cx| view.read(cx).dimmed_for_test(cx));
    assert!(dimmed.contains(&users));
    assert!(!dimmed.contains(&home) && !dimmed.contains(&install) && !dimmed.contains(&configure));
    // A Shift-click leaves the selection where it was.
    assert_eq!(
        graph_cx.update(|_, cx| view.read(cx).selected_for_test().cloned()),
        Some(home.clone())
    );

    // Either way, Configure's xref back to Home is the one step.
    click_selector(
        "graph-path-directed",
        gpui::MouseButton::Left,
        &mut graph_cx,
    );
    assert_eq!(steps(&mut graph_cx), 2);

    // Nothing reaches the orphan.
    click(&orphan, shift, &mut graph_cx);
    assert!(graph_cx.debug_bounds("graph-path-none").is_some());
    assert_eq!(steps(&mut graph_cx), 0);

    // Esc clears the path.
    click(&configure, shift, &mut graph_cx);
    assert_eq!(steps(&mut graph_cx), 2);
    graph_cx.simulate_keystrokes("escape");
    graph_cx.run_until_parked();
    assert_eq!(steps(&mut graph_cx), 0);
    assert!(graph_cx.debug_bounds("graph-path-none").is_none());
    // The selection's highlight is back: Users, off the path but linked from Home, is lit.
    let dimmed = graph_cx.update(|_, cx| view.read(cx).dimmed_for_test(cx));
    assert!(!dimmed.contains(&users) && dimmed.contains(&orphan));
}

#[gpui::test]
fn hovering_a_node_highlights_it_and_its_neighbours(cx: &mut TestAppContext) {
    let (_directory, root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let page = |name: &str| graph_key(&root.join(GRAPH_PAGES).join(name));
    let at = graph_cx.update(|_, cx| {
        view.read(cx)
            .node_position_for_test(&page("configure.adoc"))
            .unwrap()
    });
    assert!(graph_cx
        .update(|_, cx| view.read(cx).dimmed_for_test(cx))
        .is_empty());
    graph_cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    assert_eq!(
        graph_cx.update(|_, cx| view.read(cx).hovered_for_test().cloned()),
        Some(page("configure.adoc"))
    );
    let dimmed = graph_cx.update(|_, cx| view.read(cx).dimmed_for_test(cx));
    for lit in ["configure.adoc", "install.adoc", "index.adoc"] {
        assert!(!dimmed.contains(&page(lit)), "{lit} is dimmed");
    }
    assert!(dimmed.contains(&page("orphan.adoc")));
}

#[gpui::test]
fn graph_toolbar_filters_and_searches(cx: &mut TestAppContext) {
    let (_directory, root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let kinds = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.read(cx)
                .snapshot_for_test()
                .nodes
                .iter()
                .map(|node| node.kind)
                .collect::<Vec<_>>()
        })
    };
    assert!(kinds(&mut graph_cx).contains(&adoc_engine::GraphNodeKind::Partial));
    click("graph-partials", &mut graph_cx);
    assert!(!kinds(&mut graph_cx).contains(&adoc_engine::GraphNodeKind::Partial));
    click("graph-nav", &mut graph_cx);
    assert!(!kinds(&mut graph_cx).contains(&adoc_engine::GraphNodeKind::Nav));
    click("graph-unresolved", &mut graph_cx);
    assert!(kinds(&mut graph_cx).contains(&adoc_engine::GraphNodeKind::Unresolved));
    let orphan = graph_key(&root.join(GRAPH_PAGES).join("orphan.adoc"));
    click("graph-orphans", &mut graph_cx);
    assert!(graph_cx.update(|_, cx| view.read(cx).snapshot_for_test().node(&orphan).is_none()));

    // Search dims every node it does not match.
    click("graph-search", &mut graph_cx);
    graph_cx.simulate_input("inst");
    graph_cx.run_until_parked();
    let dimmed = graph_cx.update(|_, cx| view.read(cx).dimmed_for_test(cx));
    let install = graph_key(&root.join(GRAPH_PAGES).join("install.adoc"));
    assert!(!dimmed.contains(&install));
    assert!(dimmed.contains(&graph_key(&root.join(GRAPH_PAGES).join("index.adoc"))));
}

/// Stops the graph's layout and draws the window again, so nodes and hulls stay where a test
/// clicks them.
fn settle_graph(view: &Entity<crate::graph_view::GraphView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        view.update(cx, |view, _| view.settle_for_test());
        window.refresh();
    });
    cx.run_until_parked();
}

#[gpui::test]
fn grouping_the_graph_collapses_and_expands_a_module(cx: &mut TestAppContext) {
    let (_directory, root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let grouping =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).grouping_for_test());
    assert_eq!(grouping(&mut graph_cx), (None, None));
    click("graph-group", &mut graph_cx);
    let module = Some(adoc_engine::GroupBy::Module);
    assert_eq!(grouping(&mut graph_cx), (module, module));
    settle_graph(&view, &mut graph_cx);

    // A click on the hull's label collapses the module into one node.
    let name = "1.0@guide:ROOT";
    let group = adoc_engine::GraphKey::Group(name.to_owned());
    let install = graph_key(&root.join(GRAPH_PAGES).join("install.adoc"));
    let label = graph_cx
        .update(|_, cx| view.read(cx).hull_label_for_test(name))
        .expect("the module's hull is drawn");
    graph_cx.simulate_click(label, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext, key: &adoc_engine::GraphKey| {
        cx.update(|_, cx| view.read(cx).snapshot_for_test().node(key).is_some())
    };
    assert!(shown(&mut graph_cx, &group));
    assert!(!shown(&mut graph_cx, &install));
    assert!(graph_cx
        .update(|_, cx| view.read(cx).hull_label_for_test(name))
        .is_none());

    // A click on the group's node expands it again.
    settle_graph(&view, &mut graph_cx);
    let at = graph_cx
        .update(|_, cx| view.read(cx).node_position_for_test(&group))
        .unwrap();
    graph_cx.simulate_click(at, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    assert!(!shown(&mut graph_cx, &group));
    assert!(shown(&mut graph_cx, &install));

    // Grouping by component version, then not at all.
    click("graph-group", &mut graph_cx);
    let component = Some(adoc_engine::GroupBy::Component);
    assert_eq!(grouping(&mut graph_cx), (component, component));
    click("graph-group", &mut graph_cx);
    assert_eq!(grouping(&mut graph_cx), (None, None));
}

#[gpui::test]
fn the_graph_switches_to_a_mind_map_and_reroots_on_a_double_click(cx: &mut TestAppContext) {
    let (_directory, root, _app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let arrangement =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).arrangement_for_test());
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.read(cx)
                .snapshot_for_test()
                .nodes
                .iter()
                .map(|node| node.title.clone())
                .collect::<std::collections::BTreeSet<_>>()
        })
    };
    let nav = graph_key(&root.join("guide/modules/ROOT/nav.adoc"));
    let install = graph_key(&root.join(GRAPH_PAGES).join("install.adoc"));
    let mind_map = adoc_engine::GraphLayout::MindMap(adoc_engine::TreeStyle::Horizontal);

    // With nothing selected and no page open, the map is the navigation's.
    click("graph-layout", &mut graph_cx);
    assert_eq!(arrangement(&mut graph_cx), (mind_map, Some(nav.clone())));
    assert_eq!(
        shown(&mut graph_cx),
        std::collections::BTreeSet::from(
            ["Configure", "Home", "Install", "Users", "nav.adoc"].map(str::to_owned)
        )
    );
    settle_graph(&view, &mut graph_cx);

    // A double click roots it at the page, one link out.
    let at = graph_cx
        .update(|_, cx| view.read(cx).node_position_for_test(&install))
        .unwrap();
    for clicks in 1..=2 {
        graph_cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: clicks,
            first_mouse: false,
        });
        graph_cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: clicks,
        });
    }
    graph_cx.run_until_parked();
    assert_eq!(
        arrangement(&mut graph_cx),
        (mind_map, Some(install.clone()))
    );
    let around = shown(&mut graph_cx);
    assert!(
        around.contains("Configure") && around.contains("Home"),
        "{around:?}"
    );
    assert!(!around.contains("API"), "two links away: {around:?}");

    // Its disclosure closes the branch.
    settle_graph(&view, &mut graph_cx);
    let fold = graph_cx
        .update(|_, cx| view.read(cx).fold_position_for_test(&install))
        .expect("the root has a disclosure");
    graph_cx.simulate_click(fold, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    assert_eq!(
        shown(&mut graph_cx),
        std::collections::BTreeSet::from(["Install".to_owned()])
    );

    // Radial, then by force again with the whole workspace.
    click("graph-layout", &mut graph_cx);
    assert_eq!(
        arrangement(&mut graph_cx).0,
        adoc_engine::GraphLayout::MindMap(adoc_engine::TreeStyle::Radial)
    );
    click("graph-layout", &mut graph_cx);
    assert_eq!(
        arrangement(&mut graph_cx),
        (adoc_engine::GraphLayout::Force, None)
    );
    assert!(shown(&mut graph_cx).contains("Orphan"));
}

#[gpui::test]
fn the_graph_colours_by_age_and_rings_stale_pages(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("docs"));
    copy_tree(&fixture("graph"), &root);
    // Everything committed two years ago, then Install edited yesterday.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let day = 86_400;
    let repo = adoc_git::testing::TestRepo::init(directory.path());
    repo.commit_all_at("first", now - 730 * day);
    let install = root.join(GRAPH_PAGES).join("install.adoc");
    std::fs::write(&install, "= Install\n\nSee xref:configure.adoc[].\n").unwrap();
    repo.commit_all_at("edit Install", now - day);

    let app = app_with(Engine::new(Settings::default()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), vec![], window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            let engine = &app.read(cx).engine;
            engine.graph_revision() > 0 && engine.has_page_ages()
        })
    }));
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    let install = graph_key(&install);
    let index = graph_key(&root.join(GRAPH_PAGES).join("index.adoc"));

    // Component, Module, Family, then Age, which rings the pages unchanged for a year.
    for _ in 0..3 {
        click("graph-colour", &mut graph_cx);
    }
    assert_eq!(
        graph_cx.update(|_, cx| view.read(cx).colour_for_test()),
        adoc_engine::GraphColour::Age
    );
    let stale = graph_cx.update(|_, cx| view.read(cx).stale_for_test(cx));
    assert!(stale.contains(&index), "{stale:?}");
    assert!(!stale.contains(&install));
    click("graph-colour", &mut graph_cx);
    assert_eq!(
        graph_cx.update(|_, cx| view.read(cx).colour_for_test()),
        adoc_engine::GraphColour::Component
    );
    assert!(graph_cx
        .update(|_, cx| view.read(cx).stale_for_test(cx))
        .is_empty());

    // Stale keeps the stale pages and their neighbours: Install links to Configure, which is
    // stale, so it stays; the orphan nobody links to is stale on its own.
    click("graph-stale", &mut graph_cx);
    let shown = |cx: &mut VisualTestContext, key: &adoc_engine::GraphKey| {
        cx.update(|_, cx| view.read(cx).snapshot_for_test().node(key).is_some())
    };
    assert!(shown(&mut graph_cx, &index) && shown(&mut graph_cx, &install));
    assert!(!graph_cx
        .update(|_, cx| view.read(cx).stale_for_test(cx))
        .is_empty());

    // The side panel says when the selected page last changed.
    settle_graph(&view, &mut graph_cx);
    let at = graph_cx
        .update(|_, cx| view.read(cx).node_position_for_test(&install))
        .unwrap();
    graph_cx.simulate_click(at, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    assert!(graph_cx.debug_bounds("graph-last-changed").is_some());
}

#[gpui::test]
fn tab_moves_through_the_nodes_and_enter_opens_one(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = graph_workspace(&[], cx);
    let (_, view, mut graph_cx) = open_graph_window(&workspace, &mut cx);
    // A press on the background focuses the canvas and opens nothing.
    let corner =
        graph_cx.debug_bounds("graph-canvas").unwrap().origin + gpui::point(px(6.), px(6.));
    graph_cx.simulate_click(corner, gpui::Modifiers::none());
    graph_cx.run_until_parked();
    let selected =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).selected_for_test().cloned());
    // In title order: API, Chapter, Configure, …
    graph_cx.simulate_keystrokes("tab");
    assert_eq!(
        selected(&mut graph_cx),
        Some(graph_key(
            &root.join("reference/modules/ROOT/pages/api.adoc")
        ))
    );
    graph_cx.simulate_keystrokes("tab tab");
    let configure = root.join(GRAPH_PAGES).join("configure.adoc");
    assert_eq!(selected(&mut graph_cx), Some(graph_key(&configure)));
    graph_cx.simulate_keystrokes("shift-tab");
    assert_eq!(
        selected(&mut graph_cx),
        Some(graph_key(&root.join("loose/chapter.adoc")))
    );
    graph_cx.simulate_keystrokes("tab enter");
    graph_cx.run_until_parked();
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        == Some((configure.clone(), true))));
}

/// A copy of the audit fixture in a workspace window, with its first page of `guide` open and
/// the audit run, once the problems and the overview show it.
fn audited_workspace(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("docs"));
    copy_tree(&fixture("audit"), &root);
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let guide = root.join("guide/modules/ROOT/pages/intro.adoc");
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![guide.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| workspace.update(cx, |workspace, cx| workspace.run_audit(window, cx)));
    let ready = drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            let workspace = workspace.read(cx);
            !workspace.quality_for_test().sections.is_empty()
                && workspace
                    .problem_entries_for_test(cx)
                    .iter()
                    .any(|(_, label)| label.contains("is in no navigation file"))
                && !app.read(cx).engine.has_pending()
        })
    });
    assert!(ready, "the audit arrives in the overview and the problems");
    (directory, root, app, workspace, cx)
}

/// Draws the window as the platform would, so rows have bounds to click.
fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

/// Clicks the element tagged with the selector `selector` names.
fn click_drawn(selector: String, cx: &mut VisualTestContext) {
    let selector: &'static str = Box::leak(selector.into_boxed_str());
    draw(cx);
    click(selector, cx);
}

/// A quality finding in Problems opens its page at its place, though it is in another
/// component from the page open.
#[gpui::test]
fn audit_panel_opens_exact_source_location(cx: &mut TestAppContext) {
    let (_directory, root, app, workspace, mut cx) = audited_workspace(cx);
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_problems_for_test(cx)));
    let rows = cx.update(|_, cx| workspace.read(cx).problem_rows_for_test(cx));
    let snippet = rows
        .iter()
        .position(|row| row.ends_with("snippet.adoc"))
        .expect("the partial's problems");
    let row = snippet + 1;
    assert!(
        rows[row].starts_with("3:1 "),
        "the image's place: {rows:#?}"
    );
    click_drawn(format!("problems-row-{row}"), &mut cx);
    let opened = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .active()
            .and_then(|id| engine.document(id))
            .map(|document| document.path.clone())
    });
    assert_eq!(
        opened,
        Some(root.join("product/modules/ROOT/partials/snippet.adoc"))
    );
    draw(&mut cx);
    // The image macro is selected, on line 3 from its first column.
    let selection = cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_editor_for_test()
            .map(|editor| editor.read(cx).selection(cx))
    });
    let start = "A snippet.\n\n".len();
    assert_eq!(selection, Some(start..start + "image::p.png[]".len()));
    let caret = cx.update(|window, cx| workspace.read(cx).caret_line_column(window, cx));
    assert_eq!(caret.map(|(line, _)| line), Some(2), "line 3");
}

/// A count in the Quality overview shows Problems filtered to exactly the findings it counts.
#[gpui::test]
fn audit_overview_counts_filter_problems(cx: &mut TestAppContext) {
    let (_directory, _root, app, workspace, mut cx) = audited_workspace(cx);
    let report = cx.update(|_, cx| {
        app.read(cx)
            .engine
            .audit_report(&adoc_engine::audit::AuditScope::Workspace)
            .unwrap()
    });
    let alt = adoc_engine::audit::FindingCode::Rule(adoc_engine::audit::RuleId::MISSING_ALT);
    let unlisted = adoc_engine::audit::FindingCode::Rule(adoc_engine::audit::RuleId::UNLISTED_PAGE);
    // Each finding as Problems shows it: its file and its row.
    let expected = |keep: &dyn Fn(&adoc_engine::audit::Finding) -> bool| -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> = report
            .findings()
            .iter()
            .filter(|finding| keep(finding))
            .map(|finding| {
                let file = finding
                    .location
                    .path
                    .replace('/', std::path::MAIN_SEPARATOR_STR);
                (file, finding.message.clone())
            })
            .collect();
        rows.sort();
        rows
    };
    let shown = |cx: &mut VisualTestContext| -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> = cx
            .update(|_, cx| workspace.read(cx).problem_entries_for_test(cx))
            .into_iter()
            .map(|(file, label)| {
                // A problem at a place starts with its line and column.
                let message = match label.split_once(' ') {
                    Some((place, rest))
                        if place.contains(':')
                            && place.chars().next().is_some_and(|c| c.is_ascii_digit()) =>
                    {
                        rest.to_owned()
                    }
                    _ => label,
                };
                (file, message)
            })
            .collect();
        rows.sort();
        rows
    };
    let open = |label: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |workspace, cx| workspace.show_quality_for_test(cx))
        });
        let labels = cx.update(|_, cx| workspace.read(cx).quality_for_test().labels());
        let index = labels
            .iter()
            .position(|row| row == label)
            .unwrap_or_else(|| panic!("{label} in {labels:#?}"));
        click_drawn(format!("quality-row-{index}"), cx);
        let (filter, in_problems) = cx.update(|_, cx| {
            let (filter, shown) = workspace.read(cx).problem_filter_for_test();
            (filter.clone(), shown)
        });
        assert!(in_problems, "{label} opens Problems");
        filter
    };

    let filter = open("quality.image.missing-alt: 3", &mut cx);
    assert_eq!(filter.code, Some(alt));
    let rows = shown(&mut cx);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows, expected(&|finding| finding.code == alt));

    let filter = open("product 3.0: 7 of 8 pages listed", &mut cx);
    assert_eq!(filter.version, Some(Some("3.0".to_owned())));
    assert_eq!(
        shown(&mut cx),
        expected(&|finding| finding.code == unlisted
            && finding.coordinate.as_ref().is_some_and(|coordinate| {
                coordinate.component == "product" && coordinate.version.as_deref() == Some("3.0")
            }))
    );

    let warnings = report.counts().warning;
    open(&format!("Warnings: {warnings}"), &mut cx);
    assert_eq!(
        shown(&mut cx),
        expected(&|finding| finding.severity == adoc_engine::audit::Severity::Warning),
        "every warning the audit counts, and no other"
    );
}

/// Each choice the Problems filter has made is a button that clears it.
#[gpui::test]
fn problem_filter_choices_clear_one_by_one(cx: &mut TestAppContext) {
    let (_directory, _root, app, workspace, mut cx) = audited_workspace(cx);
    let alt = adoc_engine::audit::FindingCode::Rule(adoc_engine::audit::RuleId::MISSING_ALT);
    cx.update(|_, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.filter_problems(
                adoc_engine::ProblemFilter {
                    severity: Some(adoc_core::DiagnosticSeverity::Warning),
                    code: Some(alt),
                    ..adoc_engine::ProblemFilter::default()
                },
                cx,
            );
        });
    });
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).problem_entries_for_test(cx).len())
    };
    assert_eq!(shown(&mut cx), 3);
    // The severity's button comes first; then the rule's is first.
    click_drawn("problems-filter-clear-0".to_owned(), &mut cx);
    let filter = cx.update(|_, cx| workspace.read(cx).problem_filter_for_test().0.clone());
    assert_eq!(filter.severity, None);
    assert_eq!(filter.code, Some(alt));
    click_drawn("problems-filter-clear-0".to_owned(), &mut cx);
    let filter = cx.update(|_, cx| workspace.read(cx).problem_filter_for_test().0.clone());
    assert!(filter.is_empty());
    let all = cx.update(|_, cx| app.read(cx).engine.problem_count());
    assert_eq!(shown(&mut cx), all);
}

/// A window on the folder `site`, empty until `prepare` fills it, once its welcome is drawn.
fn welcome_window(
    prepare: impl FnOnce(&Path),
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    welcome_window_with(Settings::default(), prepare, cx)
}

/// [`welcome_window`] with the engine's settings given.
fn welcome_window_with(
    settings: Settings,
    prepare: impl FnOnce(&Path),
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    Entity<WorkspaceView>,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("site"));
    std::fs::create_dir(&root).unwrap();
    prepare(&root);
    let app = app_with(Engine::new(settings.with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), vec![], window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("welcome").is_some()
    }));
    (directory, root, app, workspace, cx)
}

/// Draws the window again once the engine has been drained.
fn redraw(app: &Entity<AppState>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// How many files the New Project dialog lists.
fn listed_files(cx: &mut VisualTestContext) -> usize {
    (0..)
        .take_while(|number| {
            cx.debug_bounds(Box::leak(
                format!("new-project-file-{number}").into_boxed_str(),
            ))
            .is_some()
        })
        .count()
}

#[gpui::test]
fn empty_folder_shows_the_welcome_panel(cx: &mut TestAppContext) {
    let (_directory, _root, app, _workspace, mut cx) = welcome_window(|_| {}, cx);
    assert!(cx.debug_bounds("welcome-no-documentation").is_some());
    assert!(cx.debug_bounds("welcome-not-antora").is_none());

    click("welcome-new-project", &mut cx);
    redraw(&app, &mut cx);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    // Named from the folder, in the folder itself: ten files and nothing wrong.
    assert_eq!(listed_files(&mut cx), 10);
    assert!(cx.debug_bounds("new-project-problem-location").is_none());
    assert!(cx.debug_bounds("new-project-problem-name").is_none());
}

#[gpui::test]
fn non_antora_pages_folder_offers_a_project(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, mut cx) = welcome_window(
        |root| std::fs::write(root.join("notes.adoc"), "= Notes\n").unwrap(),
        cx,
    );
    assert!(cx.debug_bounds("welcome-not-antora").is_some());
    click("welcome-new-project", &mut cx);
    redraw(&app, &mut cx);
    // The folder has pages, so the project goes in `docs`.
    assert_eq!(listed_files(&mut cx), 10);
    assert!(cx.debug_bounds("new-project-problem-location").is_none());
    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(root.join("docs/antora.yml").is_file());
    assert!(
        root.join("notes.adoc").is_file(),
        "the pages stay where they are"
    );
}

#[gpui::test]
fn new_project_dialog_validates_live_and_previews_the_tree(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, mut cx) = welcome_window(|_| {}, cx);
    cx.dispatch_action(crate::editor::bindings::NewProject);
    redraw(&app, &mut cx);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(listed_files(&mut cx), 10);

    // The name field has focus, holding `site`: a space makes it no component name.
    cx.simulate_input(" X");
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("new-project-problem-name").is_some());
    assert!(cx.debug_bounds("new-project-component").is_none());
    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(
        cx.update(gpui_component::WindowExt::has_active_dialog),
        "refused, the dialog stays open"
    );
    assert!(!root.join("antora.yml").exists());

    cx.simulate_keystrokes("backspace backspace");
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("new-project-problem-name").is_none());
    assert!(cx.debug_bounds("new-project-component").is_some());

    // Without a README the list is one file shorter, and three without the playbook.
    click("new-project-readme", &mut cx);
    redraw(&app, &mut cx);
    assert_eq!(listed_files(&mut cx), 9);
    click("new-project-playbook", &mut cx);
    redraw(&app, &mut cx);
    assert_eq!(listed_files(&mut cx), 6);
}

#[gpui::test]
fn new_project_opens_index_with_preview_and_trees(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, mut cx) = welcome_window(|_| {}, cx);
    cx.dispatch_action(crate::editor::bindings::NewProject);
    redraw(&app, &mut cx);
    cx.simulate_keystrokes("enter");
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("nav-row-0").is_some()
    }));
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    let index = root.join("modules/ROOT/pages/index.adoc");
    let (active, preview, component) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        (
            engine
                .document(engine.active().unwrap())
                .unwrap()
                .path
                .clone(),
            engine.preview_layout().visible,
            engine.workspace().antora.component("site", None).is_some(),
        )
    });
    assert_eq!(active, index);
    assert!(preview, "the preview is docked");
    assert!(component);
    assert!(cx.debug_bounds("welcome").is_none());
    assert!(root.join(".git").is_dir(), "a repository by default");
    assert_eq!(
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len()),
        1
    );
}

#[gpui::test]
fn new_project_toast_undo_removes_the_files(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, mut cx) = welcome_window(|_| {}, cx);
    cx.dispatch_action(crate::editor::bindings::NewProject);
    redraw(&app, &mut cx);
    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(root.join("antora.yml").is_file());
    click("new-project-undo", &mut cx);
    redraw(&app, &mut cx);
    let left: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, [".git"], "only the repository is kept");
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("welcome-no-documentation").is_some()
    }));
}

/// Build Site (#293) from the menu's action: the Build panel shows the log as it arrives, and
/// Open Site hands the built site to the system.
#[cfg(unix)]
#[gpui::test]
fn build_site_panel_shows_the_log_and_opens_the_site(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    let tools = tempfile::tempdir().unwrap();
    let node = tools.path().join("node");
    let npm = tools.path().join("npm");
    std::fs::write(&node, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::write(
        &npm,
        "#!/bin/sh\necho \"npm $*\"\nmkdir -p node_modules build/site\n\
         echo '<html></html>' > build/site/index.html\n",
    )
    .unwrap();
    for tool in [&node, &npm] {
        std::fs::set_permissions(tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let user = tools.path().join("settings.toml");
    std::fs::write(
        &user,
        format!("[tools]\nnode = {:?}\n", node.display().to_string()),
    )
    .unwrap();
    let settings = Settings::load(Some(&user), None).unwrap();
    let (_directory, root, app, workspace, mut cx) = welcome_window_with(settings, |_| {}, cx);
    cx.dispatch_action(crate::editor::bindings::NewProject);
    redraw(&app, &mut cx);
    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(root.join("antora-playbook.yml").is_file());
    assert!(cx.update(|_, cx| app
        .read(cx)
        .engine
        .command_available(adoc_engine::commands::ids::PROJECT_BUILD_SITE)));

    // The first build asks, naming what it will run.
    cx.dispatch_action(crate::editor::bindings::BuildSite);
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("build-confirm").is_some());
    assert!(cx.update(|_, cx| app.read(cx).engine.site_build().is_none()));
    cx.simulate_keystrokes("enter");
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("build-open-site").is_some()
    }));
    assert!(cx.debug_bounds("build-status").is_some());
    assert!(
        cx.debug_bounds("build-line-0").is_some(),
        "the log is drawn"
    );
    let log = cx.update(|_, cx| app.read(cx).engine.site_build().unwrap().log.clone());
    assert_eq!(
        log,
        [
            "$ npm install",
            "npm install",
            "$ npm run build",
            "npm run build"
        ]
    );

    crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow_mut().clear());
    click("build-open-site", &mut cx);
    let opened = crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow().clone());
    assert_eq!(opened, [root.join("build/site/index.html")]);

    // The next build of the same folder does not ask again. The menu dispatches from the
    // window's focus, which the dialog left nowhere.
    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(workspace.read(cx), cx);
        window.focus(&focus, cx);
    });
    cx.dispatch_action(crate::editor::bindings::BuildSite);
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("build-confirm").is_none());
    let finished = drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.site_build().is_some_and(|build| {
                build.log == ["$ npm run build", "npm run build"]
                    && build.state != adoc_engine::SiteBuildState::Running
            })
        })
    });
    assert!(
        finished,
        "{:?}",
        cx.update(|_, cx| app.read(cx).engine.site_build().cloned())
    );
}

/// The template picker (#295) lists the built-ins, and choosing one that uses fewer fields
/// hides the rest: `single-page` has no component name, version, README or playbook.
#[gpui::test]
fn template_picker_hides_unused_fields(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, mut cx) = welcome_window(|_| {}, cx);
    cx.dispatch_action(crate::editor::bindings::NewProject);
    redraw(&app, &mut cx);
    for shown in [
        "new-project-name",
        "new-project-version",
        "new-project-readme",
        "new-project-playbook",
    ] {
        assert!(
            cx.debug_bounds(shown).is_some(),
            "{shown} shown for Minimal"
        );
    }
    let minimal = listed_files(&mut cx);

    // Single page is the fourth template.
    click("new-project-template", &mut cx);
    redraw(&app, &mut cx);
    cx.simulate_keystrokes("down down down enter");
    redraw(&app, &mut cx);
    for hidden in [
        "new-project-name",
        "new-project-version",
        "new-project-readme",
        "new-project-playbook",
    ] {
        assert!(
            cx.debug_bounds(hidden).is_none(),
            "{hidden} hidden for Single page"
        );
    }
    assert!(cx.debug_bounds("new-project-git").is_some());
    assert_eq!(listed_files(&mut cx), 2, "index.adoc and .adocfoundry.toml");
    assert_ne!(minimal, 2);
    assert!(
        !root.join("index.adoc").exists(),
        "nothing made until Create"
    );
}

// --- the impact inspector ---------------------------------------------------------------------

/// Impact PRD §11 test 10: Inspect Impact on a partial lists the pages that include it, grouped,
/// with the render dependency path; a row opens the page, and Graph shows that path in the graph
/// window under its own title. The panel draws the kept report and never analyses while drawing.
#[gpui::test]
fn impact_ui_drilldown_and_graph_path(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("impact"));
    copy_tree(&fixture("impact"), &root);
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), vec![], window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| app.read(cx).engine.graph_revision() > 0)
    }));

    let nested = root.join("v1/modules/ROOT/partials/nested.adoc");
    cx.update(|_, cx| workspace.update(cx, |view, cx| view.inspect_impact_of(&nested, cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("impact-row-0").is_some()
    }));
    let source = cx.update(|_, cx| {
        matches!(
            app.read(cx).engine.impact_inspection().map(|inspection| &inspection.source),
            Some(adoc_engine::ChangeSource::Removal(paths)) if *paths == [nested.clone()]
        )
    });
    assert!(source);
    assert!(cx.debug_bounds("impact-source").is_some());
    assert!(cx.debug_bounds("impact-stale").is_none());

    // Drawing again analyses nothing: the kept report is the same object, still ready.
    let before = cx.update(|_, cx| app.read(cx).engine.impact_inspection().cloned());
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.impact_inspection().cloned()),
        before
    );

    // The render impacts are rows; the one for index.adoc opens that page.
    let (row, index) = cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let Some(adoc_engine::InspectionState::Ready(report)) = engine
            .impact_inspection()
            .map(|inspection| &inspection.state)
        else {
            panic!("ready");
        };
        let rendered: Vec<&adoc_engine::impact::Impact> = report
            .impacts
            .iter()
            .filter(|impact| impact.kind == adoc_engine::impact::ImpactKind::Render)
            .collect();
        let row = rendered
            .iter()
            .position(|impact| impact.path == "v1/modules/ROOT/pages/index.adoc")
            .expect("index.adoc is rendered from the partial");
        (row, root.join("v1/modules/ROOT/pages/index.adoc"))
    });
    click(
        Box::leak(format!("impact-row-{row}").into_boxed_str()),
        &mut cx,
    );
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        .is_some_and(|(path, _)| path == index)));

    // Graph shows the path the analysis followed, titled as a render dependency.
    click(
        Box::leak(format!("impact-graph-{row}").into_boxed_str()),
        &mut cx,
    );
    let (_, view) = cx
        .update(|_, cx| workspace.read(cx).graph_window_for_test().cloned())
        .expect("the graph window opened");
    let (title, steps) = cx
        .update(|_, cx| view.read(cx).trail_for_test())
        .expect("a path is shown");
    assert_eq!(title.as_ref(), "Render dependency");
    let keys: Vec<adoc_engine::GraphKey> = steps.iter().map(|step| step.key.clone()).collect();
    assert_eq!(
        keys,
        [
            graph_key(&nested),
            graph_key(&root.join("v1/modules/ROOT/partials/intro.adoc")),
            graph_key(&index),
        ]
    );
    assert!(steps[1..].iter().all(|step| step.backwards));

    // An edit makes the report out of date, and says so.
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                adoc_engine::commands::ids::EDIT_INSERT_TEXT,
                adoc_engine::CommandArgs::Text {
                    id,
                    range: adoc_core::SourceRange::new(0, 0),
                    text: "x".to_owned(),
                },
                cx,
            )
            .unwrap();
        });
    });
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("impact-stale").is_some());
}

/// #100: Delete File asks first, listing what removing the page would break (worked out by
/// Inspect Impact while it asks); deleting closes the tab, and the notification's Undo puts the
/// page back and opens it again.
#[gpui::test]
fn delete_file_lists_what_breaks_and_undo_puts_it_back(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("impact"));
    copy_tree(&fixture("impact"), &root);
    let settings = Settings::default()
        .with_git_opt_in()
        .with_state_dir(Some(directory.path().join("state")));
    let app = app_with(Engine::new(settings), cx);
    let install = root.join("v1/modules/ROOT/pages/install.adoc");
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![install.clone()],
                window,
                cx,
            )
        });
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        .is_some_and(|(path, _)| path == install)));
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| app.read(cx).engine.graph_revision() > 0)
    }));

    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(workspace.read(cx), cx);
        window.focus(&focus, cx);
    });
    cx.dispatch_action(crate::editor::bindings::DeleteFile);
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("delete-confirm").is_some());
    assert!(install.is_file(), "nothing is deleted while it asks");
    let listed = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .delete_consequences_for_test(&install, cx)
        })
    };
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        !listed(cx)[0].starts_with("Working out")
    }));
    let lines = listed(&mut cx);
    for expected in [
        "Linked from v1/modules/ROOT/pages/guide.adoc",
        "Linked from v1/modules/ROOT/pages/index.adoc",
        "Listed in v1/modules/ROOT/nav.adoc",
    ] {
        assert!(lines.iter().any(|line| line == expected), "{lines:?}");
    }
    assert!(cx.debug_bounds("delete-consequences").is_some());

    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(!install.exists());
    assert!(cx.update(|_, cx| app.read(cx).engine.document_for_path(&install).is_none()));
    assert!(cx.debug_bounds("delete-confirm").is_none());

    click("undo-delete", &mut cx);
    redraw(&app, &mut cx);
    assert!(install.is_file());
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        .is_some_and(|(path, _)| path == install)));
}

/// #434: File › Restore Deleted File… lists the deletions an earlier session left, newest
/// first, and puts back the one chosen, opening it.
#[gpui::test]
fn restore_deleted_file_puts_back_an_earlier_sessions_deletion(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("impact"));
    copy_tree(&fixture("impact"), &root);
    let settings = Settings::default()
        .with_git_opt_in()
        .with_state_dir(Some(directory.path().join("state")));
    let pages = root.join("v1/modules/ROOT/pages");
    let (guide, install) = (pages.join("guide.adoc"), pages.join("install.adoc"));
    let text = std::fs::read_to_string(&install).unwrap();
    {
        let mut earlier = Engine::new(settings.clone());
        earlier.open_workspace(vec![root.clone()]).unwrap();
        for page in [&guide, &install] {
            earlier
                .invoke(ids::FILE_DELETE, CommandArgs::Path(page.clone()))
                .unwrap();
        }
    }
    let app = app_with(Engine::new(settings), cx);
    let mut workspace = None;
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), vec![], window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| cx.update(|_, cx| app
        .read(cx)
        .engine
        .command_available(ids::FILE_RESTORE_DELETED))));

    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(workspace.read(cx), cx);
        window.focus(&focus, cx);
    });
    cx.dispatch_action(crate::editor::bindings::RestoreDeletedFile);
    redraw(&app, &mut cx);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    // The newest first: Install.
    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(std::fs::read_to_string(&install).unwrap(), text);
    assert!(!guide.exists(), "only the one chosen");
    assert!(drain_until(&app, &mut cx, |cx| active_page(&app, cx)
        .is_some_and(|(path, _)| path == install)));
    let kept = cx.update(|_, cx| app.read(cx).engine.kept_deletions());
    assert_eq!(
        kept.iter().map(|kept| &kept.path).collect::<Vec<_>>(),
        [&guide]
    );
}

/// `window_with_an_unsaved_page` (or one with nothing unsaved) as the app opens it: the window
/// known as the main one, and the app's own actions bound, so Quit goes the way it does there.
fn as_main_window(
    app: &Entity<AppState>,
    workspace: &Entity<WorkspaceView>,
    cx: &mut VisualTestContext,
) {
    let handle = cx.update(|window, _| window.window_handle());
    let workspace = workspace.downgrade();
    cx.update(|_, cx| {
        app.update(cx, |app, _| app.main = Some((handle, workspace)));
        crate::app::bind_app_actions(app, cx);
    });
    crate::app::QUIT_ASKED.with(|asked| asked.set(false));
}

/// A file the system hands over (Finder's open event on macOS) opens in a tab of the main
/// window, with the workspace it belongs to when none is open; a second keeps that workspace.
#[gpui::test]
fn files_handed_over_by_the_system_open_in_the_main_window(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let pages = root.join("docs/modules/ROOT/pages");
    std::fs::create_dir_all(&pages).unwrap();
    std::fs::write(root.join("antora-playbook.yml"), "site:\n  title: Docs\n").unwrap();
    std::fs::write(root.join("docs/antora.yml"), "name: docs\nversion: ~\n").unwrap();
    std::fs::write(pages.join("index.adoc"), "= Index\n").unwrap();
    std::fs::write(pages.join("guide.adoc"), "= Guide\n").unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    let open = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let engine = &app.read(cx).engine;
            let paths: Vec<PathBuf> = engine
                .documents()
                .map(|document| document.path.clone())
                .collect();
            (engine.roots().to_vec(), paths)
        })
    };

    let url = format!("file://{}", pages.join("index.adoc").display());
    let path = adoc_engine::file_url_path(&url).unwrap();
    cx.cx
        .update(|cx| crate::app::open_paths(&app, vec![path], cx));
    cx.run_until_parked();
    assert_eq!(
        open(&mut cx),
        (vec![root.clone()], vec![pages.join("index.adoc")])
    );

    cx.cx
        .update(|cx| crate::app::open_paths(&app, vec![pages.join("guide.adoc")], cx));
    cx.run_until_parked();
    let (roots, mut paths) = open(&mut cx);
    paths.sort();
    assert_eq!(roots, vec![root]);
    assert_eq!(
        paths,
        vec![pages.join("guide.adoc"), pages.join("index.adoc")]
    );
}

fn quit_asked() -> bool {
    crate::app::QUIT_ASKED.with(std::cell::Cell::get)
}

/// File › Quit asks about unsaved pages as closing the window does, titled for quitting: Cancel
/// keeps everything, Don't Save quits without saving, Save saves and quits.
#[gpui::test]
fn quit_asks_about_unsaved_pages_as_closing_does(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.simulate_input("x");
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);

    cx.dispatch_action(crate::editor::bindings::Quit);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(!quit_asked(), "nothing quits while it asks");
    click_selector("close-window-cancel", gpui::MouseButton::Left, &mut cx);
    assert!(!quit_asked());
    assert!(window_is_open(&mut cx));
    assert_eq!(unsaved(&app, &mut cx), 1);

    cx.dispatch_action(crate::editor::bindings::Quit);
    cx.run_until_parked();
    click_selector("close-window-save", gpui::MouseButton::Left, &mut cx);
    assert!(quit_asked());
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "x= Page\n");
    assert_eq!(unsaved(&app, &mut cx), 0);
}

#[gpui::test]
fn quit_can_discard_unsaved_pages(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.simulate_input("x");
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    cx.dispatch_action(crate::editor::bindings::Quit);
    cx.run_until_parked();
    click_selector("close-window-discard", gpui::MouseButton::Left, &mut cx);
    assert!(quit_asked());
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Page\n");
    // Closed without saving, so recovery has nothing to offer back.
    assert_eq!(unsaved(&app, &mut cx), 0);
}

/// Quit, Don't Save: the session written before the pages close keeps their tabs, and the
/// app's quitting afterwards does not write it again with none.
#[gpui::test]
fn quit_without_saving_keeps_the_session_s_tabs(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&pages.path().join("page.adoc"));
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.simulate_input("x");
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    cx.dispatch_action(crate::editor::bindings::Quit);
    cx.run_until_parked();
    click_selector("close-window-discard", gpui::MouseButton::Left, &mut cx);
    assert!(quit_asked());
    // The app quits, running its quit observers with the window still there.
    cx.cx.quit();

    let mut engine = Engine::new(settings_in(config.path()));
    engine.enable_sessions();
    engine.restore_session();
    let restored: Vec<PathBuf> = engine
        .documents()
        .map(|document| document.path.clone())
        .collect();
    assert_eq!(restored, vec![page]);
}

/// Don't Save closes pinned pages too, so their unsaved text is not kept for recovery.
#[gpui::test]
fn closing_without_saving_discards_pinned_pages(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let pages = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&pages.path().join("page.adoc"));
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    cx.simulate_input("x");
    cx.run_until_parked();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let id = app.engine.active().unwrap();
            app.invoke(ids::DOCUMENT_PIN_TAB, CommandArgs::Document(id), cx)
                .unwrap();
        });
    });
    assert!(!cx.simulate_close());
    cx.run_until_parked();
    click_selector("close-window-discard", gpui::MouseButton::Left, &mut cx);
    assert!(!window_is_open(&mut cx));
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "= Page\n");
    // Closed, so its recovery record went with it and none is written at quitting.
    let open = cx.cx.update(|cx| app.read(cx).engine.documents().count());
    assert_eq!(open, 0, "no page left open");
}

/// With nothing unsaved Quit quits at once, from the workspace window or any other; with the
/// workspace window gone, as macOS allows, it quits too.
#[gpui::test]
fn quit_with_nothing_unsaved_quits_at_once(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    cx.dispatch_action(crate::editor::bindings::Quit);
    cx.run_until_parked();
    assert!(quit_asked());
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));

    crate::app::QUIT_ASKED.with(|asked| asked.set(false));
    assert!(cx.simulate_close());
    cx.run_until_parked();
    cx.cx.update(|cx| crate::app::quit(&app, cx));
    cx.cx.run_until_parked();
    assert!(quit_asked(), "no window left to ask in");
}

/// Updates are readied by a stand-in that downloads nothing; the count is how many times one
/// was finished, which is when the new version would be put in place.
fn with_staged_updates(
    app: &Entity<AppState>,
    cx: &mut VisualTestContext,
) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = finished.clone();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.prepare = std::sync::Arc::new(move |_, _| {
                let counted = counted.clone();
                Ok(crate::updates::Staged::new(
                    move || {
                        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        Ok(())
                    },
                    Vec::new(),
                ))
            });
        });
    });
    finished
}

/// Updates to 99.0.0, as the update dialog's Update button does.
fn start_update(app: &Entity<AppState>, cx: &mut VisualTestContext) {
    let release = adoc_engine::updates::Release {
        version: adoc_engine::updates::Version::parse("99.0.0").unwrap(),
        tag: "v99.0.0".to_owned(),
        page: "https://example.org/v99.0.0".to_owned(),
        assets: Vec::new(),
    };
    cx.update(|window, cx| crate::updates::update(app, &release, window, cx));
    cx.run_until_parked();
}

fn finished(count: &std::sync::atomic::AtomicUsize) -> usize {
    count.load(std::sync::atomic::Ordering::SeqCst)
}

/// A page typed into while the update downloads is asked about as on any quit, and the update
/// is put in place only once the question is answered.
#[gpui::test]
fn finishing_an_update_asks_about_unsaved_pages_before_installing(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    let count = with_staged_updates(&app, &mut cx);
    cx.simulate_input("x");
    cx.run_until_parked();

    start_update(&app, &mut cx);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(!quit_asked(), "nothing quits while it asks");
    assert_eq!(finished(&count), 0, "nothing is installed while it asks");

    click_selector("close-window-save", gpui::MouseButton::Left, &mut cx);
    assert!(quit_asked());
    assert_eq!(finished(&count), 1);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "x= Page\n");
}

/// Cancel keeps the app and its pages and discards the update: a later quit installs nothing.
#[gpui::test]
fn cancelling_the_quit_of_an_update_discards_it(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    let count = with_staged_updates(&app, &mut cx);
    cx.simulate_input("x");
    cx.run_until_parked();

    start_update(&app, &mut cx);
    click_selector("close-window-cancel", gpui::MouseButton::Left, &mut cx);
    assert!(!quit_asked());
    assert_eq!(finished(&count), 0);
    assert_eq!(unsaved(&app, &mut cx), 1);
    assert!(cx.update(|_, cx| app.read(cx).staged_update.is_none()));

    cx.dispatch_action(crate::editor::bindings::Quit);
    cx.run_until_parked();
    click_selector("close-window-discard", gpui::MouseButton::Left, &mut cx);
    assert!(quit_asked());
    assert_eq!(finished(&count), 0, "the update went with Cancel");
}

/// With nothing unsaved, a readied update quits at once and is put in place as it does.
#[gpui::test]
fn an_update_with_nothing_unsaved_installs_as_it_quits(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    as_main_window(&app, &workspace, &mut cx);
    let count = with_staged_updates(&app, &mut cx);

    start_update(&app, &mut cx);
    assert!(quit_asked());
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(finished(&count), 1);
}

/// In a window shorter than the File menu, the menu scrolls below the title bar rather than
/// being moved up over the menu names, so another menu can still be chosen from them.
#[gpui::test]
fn a_long_menu_leaves_the_menu_names_in_a_short_window(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let window = cx.open_window(size(px(1200.), px(420.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::new(app.clone(), None, vec![page.clone()], window, cx));
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    click("app-menu", &mut cx);
    let names = cx.debug_bounds("app-menu-View").expect("View is shown");
    // Nothing is drawn over View: clicking it opens the View menu, whose Toggle Preview runs.
    click("app-menu-View", &mut cx);
    let steps = cx.update(|_, cx| {
        let menus = crate::menus::menus(&app.read(cx).engine);
        let view = menus.iter().find(|menu| menu.name == "View").unwrap();
        view.items
            .iter()
            .filter(|item| matches!(item, crate::menus::Item::Action { .. }))
            .position(|item| {
                matches!(item, crate::menus::Item::Action { label, .. } if label == "Toggle Preview")
            })
            .unwrap()
    });
    for _ in 0..=steps {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        cx.update(|_, cx| app.read(cx).engine.preview_layout().visible),
        "the View menu opened from its name at {names:?}"
    );
}

/// Right-clicks the row `selector`, then picks the menu's `item`th item (from one) with the
/// keyboard.
fn pick_from_menu(selector: &'static str, item: usize, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click_selector(selector, gpui::MouseButton::Right, cx);
    let keys = vec!["down"; item].join(" ");
    cx.simulate_keystrokes(&format!("{keys} enter"));
    cx.run_until_parked();
}

/// The open text of the document at `path`.
fn text_at(app: &Entity<AppState>, path: &Path, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        let id = engine.document_for_path(path).expect("the file is open");
        engine.document(id).unwrap().text.to_string()
    })
}

fn active_path(app: &Entity<AppState>, cx: &mut VisualTestContext) -> Option<PathBuf> {
    cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .active()
            .and_then(|id| engine.document(id))
            .map(|document| document.path.clone())
    })
}

#[gpui::test]
fn the_files_menu_makes_a_file_and_adds_a_page_to_the_navigation(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let module = adoc_index::normalize_path(directory.path()).join("guide-2.0/modules/ROOT");
    let pages = module.join("pages");
    let files =
        cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_files_for_test(cx)));
    cx.update(|_, cx| files.update(cx, |files, cx| files.reveal(&pages, cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx)
            .iter()
            .any(|row| row.trim_start() == "pages")
    }));

    // A folder's menu: Copy Path, Copy Relative Path, Reveal, then New File….
    let folder = files_row(&files, "pages", &mut cx);
    let selector: &'static str = Box::leak(format!("files-row-{folder}").into_boxed_str());
    pick_from_menu(selector, 4, &mut cx);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_input("notes.adoc");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let notes = pages.join("notes.adoc");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "");
    assert_eq!(active_path(&app, &mut cx), Some(notes.clone()));

    // A page's menu: Open, Open Externally, Show in Graph, Inspect Impact, Copy Path, Copy
    // Relative Path, Reveal, New File…, Rename…, then Add to Navigation, offered as the page
    // is in no navigation.
    cx.update(|_, cx| files.update(cx, |files, cx| files.reveal(&notes, cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx)
            .iter()
            .any(|row| row.trim_start() == "notes.adoc")
    }));
    let row = files_row(&files, "notes.adoc", &mut cx);
    let selector: &'static str = Box::leak(format!("files-row-{row}").into_boxed_str());
    pick_from_menu(selector, 10, &mut cx);
    assert!(
        text_at(&app, &module.join("nav.adoc"), &mut cx).ends_with("* xref:notes.adoc[]\n"),
        "{}",
        text_at(&app, &module.join("nav.adoc"), &mut cx)
    );
    assert!(!cx.update(|_, cx| app.read(cx).engine.can_add_to_nav(&notes)));
}

#[gpui::test]
fn a_navigation_entry_offers_a_new_page_after_it(cx: &mut TestAppContext) {
    use adoc_engine::SidebarPanel::Navigation;
    let (directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let module = adoc_index::normalize_path(directory.path()).join("guide-2.0/modules/ROOT");
    let home = rows(&workspace, Navigation, &mut cx)
        .iter()
        .position(|row| row.trim_start().starts_with("Home"))
        .expect("a Home entry");
    let selector: &'static str = Box::leak(format!("nav-row-{home}").into_boxed_str());

    // An entry's menu starts with New Page Here…, which opens the entry's page and asks.
    pick_from_menu(selector, 1, &mut cx);
    assert_eq!(
        active_path(&app, &mut cx),
        Some(module.join("pages/index.adoc"))
    );
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_input("Upgrade");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(module.join("pages/upgrade.adoc").is_file());
    // After Home and the entries beneath it, at Home's level.
    let nav = text_at(&app, &module.join("nav.adoc"), &mut cx);
    assert!(
        nav.contains("** xref:install.adoc[Install]\n* xref:upgrade.adoc[]\n* xref:faq.adoc[FAQ]"),
        "{nav}"
    );
}

#[gpui::test]
fn a_row_s_rename_or_new_page_asks_nothing_when_its_page_does_not_open(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = expansion_workspace(Settings::default(), cx);
    let pages = adoc_index::normalize_path(directory.path()).join("guide-2.0/modules/ROOT/pages");
    let index = pages.join("index.adoc");
    open_path(
        &workspace,
        &index,
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    assert_eq!(active_path(&app, &mut cx), Some(index.clone()));
    // A legacy page in Latin-1, which is not UTF-8, so it cannot be opened.
    let legacy = pages.join("legacy.adoc");
    std::fs::write(&legacy, b"= Caf\xe9\n").unwrap();

    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.rename_file(&legacy, window, cx)
        })
    });
    cx.run_until_parked();
    assert!(
        !cx.update(gpui_component::WindowExt::has_active_dialog),
        "Rename… asked about another page"
    );
    assert_eq!(active_path(&app, &mut cx), Some(index.clone()));

    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_page_after(&legacy, window, cx)
        })
    });
    cx.run_until_parked();
    assert!(
        !cx.update(gpui_component::WindowExt::has_active_dialog),
        "New Page Here… asked after another page"
    );
    assert_eq!(active_path(&app, &mut cx), Some(index));
}

/// A window whose settings file is `user`'s, holding `text`.
fn themed_window(
    text: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<AppState>,
    VisualTestContext,
) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let user = config.path().join("adocfoundry.toml");
    std::fs::write(&user, text).unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, cx) = workspace_window(&app, Vec::new(), cx);
    (config, user, app, cx)
}

/// The interface and monospaced families every window draws with.
fn shown_families(cx: &mut VisualTestContext) -> (String, String) {
    cx.update(|_, cx| {
        let theme = gpui_component::Theme::global(cx);
        (
            theme.font_family.to_string(),
            theme.mono_font_family.to_string(),
        )
    })
}

/// The source editor's family every window draws with.
fn shown_source(app: &Entity<AppState>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| crate::fonts::source(app.read(cx).engine.settings(), cx).0)
}

#[gpui::test]
fn workshop_draws_every_role_by_default(cx: &mut TestAppContext) {
    let (_config, _user, app, mut cx) = themed_window("", cx);
    assert_eq!(
        shown_families(&mut cx),
        ("IBM Plex Sans".to_owned(), "IBM Plex Mono".to_owned())
    );
    assert_eq!(shown_source(&app, &mut cx), "IBM Plex Mono");
    let reading = cx.update(|_, cx| crate::fonts::reading_style(cx));
    assert_eq!(reading.font_family.as_deref(), Some("IBM Plex Sans"));
    assert_eq!(reading.font_size, Some(px(15.).into()));
}

#[gpui::test]
fn the_reading_size_follows_the_font_scale(cx: &mut TestAppContext) {
    let text = "[appearance]\nfont_scale = 2\nfont_set = \"reading-room\"\n";
    let (_config, _user, _app, mut cx) = themed_window(text, cx);
    let reading = cx.update(|_, cx| crate::fonts::reading_style(cx));
    assert_eq!(reading.font_family.as_deref(), Some("Source Serif 4"));
    assert_eq!(reading.font_size, Some(px(34.).into()));
}

#[gpui::test]
fn current_puts_back_the_fonts_the_app_started_with(cx: &mut TestAppContext) {
    let (_config, user, _app, mut cx) = themed_window("", cx);
    std::fs::write(&user, "[appearance]\nfont_set = \"current\"\n").unwrap();
    cx.dispatch_action(crate::editor::bindings::ReloadSettings);
    cx.run_until_parked();
    let (interface, mono) = shown_families(&mut cx);
    assert_ne!(interface, "IBM Plex Sans");
    assert_ne!(mono, "IBM Plex Mono");
    let reading = cx.update(|_, cx| crate::fonts::reading_style(cx));
    assert_eq!(reading.font_family, None);
    assert_eq!(reading.font_size, None);
}

#[gpui::test]
fn a_set_overrides_a_themes_fonts_and_current_keeps_them(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let user = config.path().join("adocfoundry.toml");
    std::fs::create_dir(config.path().join("themes")).unwrap();
    std::fs::write(
        config.path().join("themes/paper.json"),
        r#"{"name": "Paper", "themes": [{"name": "Paper", "mode": "light",
            "font.family": "Paper Sans", "mono_font.family": "Paper Mono"}]}"#,
    )
    .unwrap();
    let text = "[appearance]\nmode = \"light\"\nlight_theme = \"Paper\"\n";
    std::fs::write(&user, text).unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (_workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    assert_eq!(shown_families(&mut cx).0, "IBM Plex Sans");
    std::fs::write(&user, format!("{text}font_set = \"current\"\n")).unwrap();
    cx.dispatch_action(crate::editor::bindings::ReloadSettings);
    cx.run_until_parked();
    assert_eq!(
        shown_families(&mut cx),
        ("Paper Sans".to_owned(), "Paper Mono".to_owned())
    );
}

#[gpui::test]
fn a_set_naming_a_missing_font_warns_and_falls_back(cx: &mut TestAppContext) {
    let text = "[appearance]\nfont_set = \"house\"\n\
                [appearance.font_sets.house]\ninterface = \"No Such Font\"\n";
    let (_config, _user, _app, mut cx) = themed_window(text, cx);
    cx.run_until_parked();
    assert_ne!(shown_families(&mut cx).0, "No Such Font");
}

#[gpui::test]
fn the_font_picker_previews_without_saving(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"light\"\n";
    let (_config, user, app, mut cx) = themed_window(text, cx);
    cx.dispatch_action(crate::editor::bindings::SelectFontSet);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    let mut interface = std::collections::BTreeSet::new();
    let mut source = std::collections::BTreeSet::new();
    for _ in 0..3 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        interface.insert(shown_families(&mut cx).0);
        source.insert(shown_source(&app, &mut cx));
    }
    assert!(
        interface.len() > 1,
        "highlighting shows each: {interface:?}"
    );
    assert!(source.len() > 1, "the editor too: {source:?}");
    assert_eq!(
        std::fs::read_to_string(&user).unwrap(),
        text,
        "nothing saved"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(shown_families(&mut cx).0, "IBM Plex Sans", "put back");
    assert_eq!(shown_source(&app, &mut cx), "IBM Plex Mono", "put back");
    assert_eq!(std::fs::read_to_string(&user).unwrap(), text);
}

#[gpui::test]
fn the_font_picker_saves_the_set_confirmed(cx: &mut TestAppContext) {
    let (_config, user, app, mut cx) = themed_window("# mine\n[editor]\ntab_width = 4\n", cx);
    cx.dispatch_action(crate::editor::bindings::SelectFontSet);
    cx.run_until_parked();
    for _ in 0..3 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let saved = std::fs::read_to_string(&user).unwrap();
    assert!(
        saved.starts_with("# mine\n[editor]\ntab_width = 4\n"),
        "{saved}"
    );
    let id = cx.update(|_, cx| app.read(cx).engine.settings().appearance.font_set.clone());
    let id = id.expect("a set was chosen");
    assert!(saved.contains(&format!("font_set = \"{id}\"")), "{saved}");
    assert_ne!(id, "workshop", "the picker moved from the first set");
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
}

/// The name of the theme every window shows.
fn shown_theme(cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| gpui_component::Theme::global(cx).theme_name().to_string())
}

#[gpui::test]
fn theme_picker_previews_without_save(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"light\"\n";
    let (_config, user, _app, mut cx) = themed_window(text, cx);
    let before = shown_theme(&mut cx);
    cx.dispatch_action(crate::editor::bindings::SelectTheme);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..4 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        seen.insert(shown_theme(&mut cx));
    }
    assert!(seen.len() > 1, "highlighting shows each theme: {seen:?}");
    assert!(seen.iter().any(|name| *name != before), "{seen:?}");
    assert_eq!(
        std::fs::read_to_string(&user).unwrap(),
        text,
        "nothing saved"
    );
}

#[gpui::test]
fn theme_picker_cancel_restores(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"dark\"\ndark_theme = \"Tokyo Night\"\n";
    let (_config, user, _app, mut cx) = themed_window(text, cx);
    assert_eq!(shown_theme(&mut cx), "Tokyo Night");
    cx.dispatch_action(crate::editor::bindings::SelectTheme);
    cx.run_until_parked();
    // Light themes are listed first, so these show light ones, in light mode.
    cx.simulate_keystrokes("down down down");
    cx.run_until_parked();
    assert_ne!(shown_theme(&mut cx), "Tokyo Night");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(shown_theme(&mut cx), "Tokyo Night");
    assert!(cx.update(|_, cx| gpui_component::Theme::global(cx).mode.is_dark()));
    assert_eq!(std::fs::read_to_string(&user).unwrap(), text);
}

#[gpui::test]
fn theme_picker_commit_persists(cx: &mut TestAppContext) {
    let (_config, user, app, mut cx) = themed_window("# mine\n[editor]\nfont_size = 14\n", cx);
    cx.dispatch_action(crate::editor::bindings::SelectTheme);
    cx.run_until_parked();
    cx.simulate_input("Mocha");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    let text = std::fs::read_to_string(&user).unwrap();
    assert!(
        text.starts_with("# mine\n[editor]\nfont_size = 14\n"),
        "{text}"
    );
    assert!(text.contains("dark_theme = \"Catppuccin Mocha\""), "{text}");
    // Following the system, as before: Mocha is the dark half.
    assert!(text.contains("mode = \"auto\""), "{text}");
    let appearance = cx.update(|_, cx| app.read(cx).engine.settings().appearance.clone());
    assert_eq!(appearance.dark_theme.as_deref(), Some("Catppuccin Mocha"));
    // As after a relaunch: the file alone gives the choice back.
    let reread = Settings::load(Some(&user), None).unwrap();
    assert_eq!(
        reread.appearance.dark_theme.as_deref(),
        Some("Catppuccin Mocha")
    );
}

#[gpui::test]
fn theme_toggle_is_persistent(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"light\"\ndark_theme = \"Solarized Dark\"\n";
    let (_config, user, _app, mut cx) = themed_window(text, cx);
    cx.dispatch_action(crate::editor::bindings::ToggleTheme);
    cx.run_until_parked();
    assert_eq!(shown_theme(&mut cx), "Solarized Dark");
    assert!(std::fs::read_to_string(&user)
        .unwrap()
        .contains("mode = \"dark\""));
    cx.dispatch_action(crate::editor::bindings::FollowSystemAppearance);
    cx.run_until_parked();
    assert!(std::fs::read_to_string(&user)
        .unwrap()
        .contains("mode = \"auto\""));
}

#[gpui::test]
fn theme_editor_syntax_switches(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"dark\"\n";
    let (_config, _user, _app, mut cx) = themed_window(text, cx);
    let highlight = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            gpui_component::Theme::global(cx)
                .highlight_theme
                .name
                .clone()
        })
    };
    let before = highlight(&mut cx);
    cx.dispatch_action(crate::editor::bindings::SelectTheme);
    cx.run_until_parked();
    cx.simulate_input("Tokyo Night");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(shown_theme(&mut cx), "Tokyo Night");
    assert_ne!(
        highlight(&mut cx),
        before,
        "the highlighting is the theme's"
    );
}

#[gpui::test]
fn font_scale_enlarges_the_text(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"light\"\nfont_scale = 1.5\n";
    let (_config, user, app, mut cx) = themed_window(text, cx);
    let sizes = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let theme = gpui_component::Theme::global(cx);
            (theme.font_size, theme.mono_font_size, window.rem_size())
        })
    };
    let half_as_large_again = (px(24.), px(19.5), px(24.));
    assert_eq!(sizes(&mut cx), half_as_large_again);
    // Another theme keeps the scale.
    cx.dispatch_action(crate::editor::bindings::ToggleTheme);
    cx.run_until_parked();
    assert!(cx.update(|_, cx| gpui_component::Theme::global(cx).mode.is_dark()));
    assert_eq!(sizes(&mut cx), half_as_large_again);
    // A new scale shows once the settings are read again.
    let saved = std::fs::read_to_string(&user).unwrap();
    std::fs::write(&user, saved.replace("font_scale = 1.5", "font_scale = 2")).unwrap();
    app.update(&mut cx, |app, cx| {
        app.invoke(ids::SETTINGS_RELOAD, CommandArgs::None, cx)
            .unwrap();
    });
    cx.run_until_parked();
    assert_eq!(sizes(&mut cx), (px(32.), px(26.), px(32.)));
}

#[gpui::test]
fn appearance_invalid_theme_falls_back(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"dark\"\ndark_theme = \"No Such Theme\"\n";
    let (_config, user, app, mut cx) = themed_window(text, cx);
    let default = cx.update(|_, cx| {
        gpui_component::theme::ThemeRegistry::global(cx)
            .default_dark_theme()
            .name
            .to_string()
    });
    assert_eq!(shown_theme(&mut cx), default);
    // The name is kept, to be used if the theme comes back.
    let appearance = cx.update(|_, cx| app.read(cx).engine.settings().appearance.clone());
    assert_eq!(appearance.dark_theme.as_deref(), Some("No Such Theme"));
    assert_eq!(std::fs::read_to_string(&user).unwrap(), text);
}

#[gpui::test]
fn theme_reloads_without_busy_loop(cx: &mut TestAppContext) {
    let text = "[appearance]\nmode = \"light\"\nlight_theme = \"Paper\"\n";
    let (config, _user, _app, mut cx) = themed_window(text, cx);
    // Not there yet: the light default, the name kept.
    assert_ne!(shown_theme(&mut cx), "Paper");
    let themes = config.path().join("themes");
    std::fs::create_dir_all(&themes).unwrap();
    std::fs::write(
        themes.join("paper.json"),
        r#"{"name": "Paper", "themes": [{"name": "Paper", "mode": "light"}]}"#,
    )
    .unwrap();
    // Nothing watches the folder: Reload Themes reads it.
    cx.run_until_parked();
    assert_ne!(shown_theme(&mut cx), "Paper");
    cx.dispatch_action(crate::editor::bindings::ReloadThemes);
    cx.run_until_parked();
    assert_eq!(shown_theme(&mut cx), "Paper");
    // Taken away, the default comes back on the next reload.
    std::fs::remove_file(themes.join("paper.json")).unwrap();
    cx.dispatch_action(crate::editor::bindings::ReloadThemes);
    cx.run_until_parked();
    assert_ne!(shown_theme(&mut cx), "Paper");
}

/// An app with one page open, its pump asleep: whatever opening the page woke it for is done.
fn sleeping_app(
    cx: &mut TestAppContext,
) -> (tempfile::TempDir, Entity<AppState>, std::path::PathBuf) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let settings = Settings::load(None, None).unwrap().with_git_opt_in();
    let app = app_with(Engine::new(settings), cx);
    app.update(cx, |app, _| {
        let id = app.engine.open(&page).unwrap();
        app.engine.set_active(id);
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.update(cx, |app, cx| {
        app.drain(cx);
        app.engine.has_pending()
    }) && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    (directory, app, page)
}

#[gpui::test]
fn an_idle_app_does_not_pump(cx: &mut TestAppContext) {
    let (_directory, app, _) = sleeping_app(cx);
    let before = app.read_with(cx, |app, _| app.pumps);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(10));
    cx.run_until_parked();
    let pumps = app.read_with(cx, |app, _| app.pumps) - before;
    assert!(pumps <= 3, "{pumps} pumps in ten idle seconds");
}

#[gpui::test]
fn a_call_into_the_engine_wakes_the_pump(cx: &mut TestAppContext) {
    let (_directory, app, _) = sleeping_app(cx);
    let before = app.read_with(cx, |app, _| app.pumps);
    app.update(cx, |app, _| {
        let id = app.engine.active().unwrap();
        app.engine.set_active(id);
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(20));
    cx.run_until_parked();
    assert!(app.read_with(cx, |app, _| app.pumps) > before);
}

/// The pump wakes for the settle's deadline, and what follows it, with no other drain.
#[gpui::test]
fn a_pause_in_typing_is_indexed_by_the_sleeping_pump(cx: &mut TestAppContext) {
    let (_directory, app, page) = sleeping_app(cx);
    app.update(cx, |app, cx| {
        let id = app.engine.active().unwrap();
        app.invoke(
            adoc_engine::commands::ids::EDIT_INSERT_TEXT,
            adoc_engine::CommandArgs::Text {
                id,
                range: adoc_core::SourceRange::new(7, 7),
                text: "x".to_owned(),
            },
            cx,
        )
        .unwrap();
    });
    let indexed = |app: &AppState| {
        app.engine
            .workspace()
            .index
            .file(&adoc_engine::normalize_path(&page))
            .is_some_and(|file| file.document.text.contains('x'))
    };
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        cx.run_until_parked();
        if app.read_with(cx, |app, _| indexed(app)) {
            return;
        }
    }
    panic!("the pause was not indexed");
}

/// A change on disk reaches a pump asleep with nothing due: only the file watcher can wake it,
/// through the engine's waker, well before the idle timeout.
#[gpui::test]
fn a_change_on_disk_wakes_the_sleeping_pump(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.adoc");
    std::fs::write(&page, "= Page\n").unwrap();
    let settings = Settings::load(None, None).unwrap().with_git_opt_in();
    let mut engine = Engine::new(settings);
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    cx.executor().allow_parking();
    app.update(cx, |app, _| app.wake_from_other_threads());
    // What the watcher saw of the setup, which FSEvents can report late, is applied first.
    let mut quiet = std::time::Instant::now();
    let deadline = quiet + std::time::Duration::from_secs(10);
    while quiet.elapsed() < std::time::Duration::from_millis(400)
        && std::time::Instant::now() < deadline
    {
        let pending = app.update(cx, |app, cx| {
            app.drain(cx);
            app.engine.has_pending()
        });
        if pending {
            quiet = std::time::Instant::now();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(50));
    cx.run_until_parked();

    let before = app.read_with(cx, |app, _| app.pumps);
    std::fs::write(&page, "= Page, changed\n").unwrap();
    // At most 3.75 s by the test's clock, short of the idle timeout, and 5 s by the system's.
    for _ in 0..250 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(15));
        cx.run_until_parked();
        if app.read_with(cx, |app, _| app.pumps) > before {
            return;
        }
    }
    panic!("nothing woke the pump");
}

// --- pasting and dropping images (#73) -----------------------------------------------------------

const SCREENSHOT: &[u8] = b"\x89PNG screenshot";

/// The clipboard holding a screenshot, as a screen-capture tool leaves it.
fn copy_screenshot(cx: &mut VisualTestContext) {
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, SCREENSHOT.to_vec());
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image)));
}

/// Drops `paths` from outside the app at `position`, with no mouse event from the platform
/// before it: a file dragged in from another program brings none.
fn drop_files(paths: &[PathBuf], position: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_event(gpui::FileDropEvent::Entered {
        position,
        paths: gpui::ExternalPaths(paths.iter().cloned().collect()),
    });
    cx.simulate_event(gpui::FileDropEvent::Submit { position });
    cx.simulate_event(gpui::FileDropEvent::Ended);
    cx.run_until_parked();
}

/// A file outside the workspace.
fn file_elsewhere(name: &str, cx: &mut VisualTestContext) -> PathBuf {
    cx.update(|_, _| ());
    let path = tempfile::tempdir().unwrap().keep().join(name);
    std::fs::write(&path, SCREENSHOT).unwrap();
    adoc_index::normalize_path(&path)
}

/// `drag_workspace`, its active page shown visually, with the view and the page.
fn visual_antora(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<AppState>,
    Entity<crate::visual::VisualView>,
    adoc_engine::DocumentId,
    VisualTestContext,
) {
    let (directory, app, workspace, mut cx) = drag_workspace("guide.adoc", cx);
    cx.simulate_keystrokes("secondary-k w");
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    (directory, app, visual, id, cx)
}

fn module_images(directory: &tempfile::TempDir) -> PathBuf {
    adoc_index::normalize_path(directory.path()).join("alpha/modules/ROOT/images")
}

#[gpui::test]
fn a_screenshot_pasted_in_the_source_editor_is_named_saved_and_written(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let before = text_of(&app, id, &mut cx);
    copy_screenshot(&mut cx);

    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(cx.debug_bounds("paste-image-path").is_some());
    assert_eq!(
        text_of(&app, id, &mut cx),
        before,
        "nothing until it is named"
    );

    cx.simulate_input("flow");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(
        std::fs::read(module_images(&directory).join("flow.png")).unwrap(),
        SCREENSHOT
    );
    let after = text_of(&app, id, &mut cx);
    assert!(after.contains("image::flow.png[]"), "{after}");

    // Typing goes on in the empty alt text.
    cx.simulate_input("The flow");
    cx.run_until_parked();
    assert!(text_of(&app, id, &mut cx).contains("image::flow.png[The flow]"));
}

#[gpui::test]
fn the_name_offered_for_a_pasted_image_is_kept_when_nothing_is_typed(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    copy_screenshot(&mut cx);
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(module_images(&directory).join("guide-1.png").is_file());
    assert!(text_of(&app, id, &mut cx).contains("image::guide-1.png[]"));
}

#[gpui::test]
fn a_name_in_use_is_refused_as_it_is_typed(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let before = text_of(&app, id, &mut cx);
    let images = module_images(&directory);
    std::fs::create_dir_all(&images).unwrap();
    std::fs::write(images.join("taken.png"), b"already here").unwrap();
    copy_screenshot(&mut cx);
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();

    cx.simulate_input("taken");
    cx.run_until_parked();
    assert!(cx.debug_bounds("paste-image-problem").is_some());
    assert!(cx.debug_bounds("paste-image-path").is_none());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        cx.update(gpui_component::WindowExt::has_active_dialog),
        "refused, the dialog stays open"
    );
    assert_eq!(
        std::fs::read(images.join("taken.png")).unwrap(),
        b"already here"
    );
    assert_eq!(text_of(&app, id, &mut cx), before);
}

#[gpui::test]
fn cancelling_the_name_leaves_everything_as_it_was(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let before = text_of(&app, id, &mut cx);
    copy_screenshot(&mut cx);
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(text_of(&app, id, &mut cx), before);
    assert!(!module_images(&directory).exists());
}

#[gpui::test]
fn pasting_text_in_the_source_editor_is_still_pasting_text(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".to_owned())));
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(text_of(&app, id, &mut cx).contains("pasted"));
    assert!(!module_images(&directory).exists());
}

#[gpui::test]
fn pasting_a_picture_into_a_file_that_is_not_asciidoc_asks_nothing(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap().keep();
    let file = adoc_index::normalize_path(&directory.join("notes.txt"));
    std::fs::write(&file, "words\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![file], cx);
    cx.run_until_parked();
    copy_screenshot(&mut cx);
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(document_text(&app, &mut cx), "words\n");
}

#[gpui::test]
fn image_files_copied_in_a_file_manager_paste_without_asking(cx: &mut TestAppContext) {
    let (directory, app, _workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let file = file_elsewhere("copied.png", &mut cx);
    let item = gpui::ClipboardItem {
        entries: vec![
            gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths([file].into_iter().collect())),
            gpui::ClipboardEntry::String(gpui::ClipboardString::new("copied.png".to_owned())),
        ],
    };
    cx.update(|_, cx| cx.write_to_clipboard(item));
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(module_images(&directory).join("copied.png").is_file());
    assert!(text_of(&app, id, &mut cx).contains("image::copied.png[]"));
}

#[gpui::test]
fn an_image_file_dropped_on_the_source_editor_goes_in_under_the_pointer(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let text = text_of(&app, id, &mut cx);
    let at = text.find('\n').unwrap();
    let to = source_point(&workspace, at, &mut cx);
    let file = file_elsewhere("dropped.png", &mut cx);
    // Typing just before: no hitbox counts as hovered until the mouse is used again.
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert!(cx.update(|window, _| window.last_input_was_keyboard()));

    drop_files(&[file], to, &mut cx);

    assert!(module_images(&directory).join("dropped.png").is_file());
    let after = text_of(&app, id, &mut cx);
    let macro_at = after.find("image::dropped.png[]").expect("the macro");
    assert_eq!(&after[..at], &text[..at], "the text before it is untouched");
    assert!(macro_at <= at + 2, "at the line dropped on: {after}");

    cx.simulate_input("Dropped");
    cx.run_until_parked();
    assert!(text_of(&app, id, &mut cx).contains("image::dropped.png[Dropped]"));
}

#[gpui::test]
fn undo_after_a_drop_takes_the_macro_and_the_file_back(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let text = text_of(&app, id, &mut cx);
    let to = source_point(&workspace, text.find('\n').unwrap(), &mut cx);
    let file = file_elsewhere("dropped.png", &mut cx);
    drop_files(&[file], to, &mut cx);
    assert!(module_images(&directory).join("dropped.png").is_file());

    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), text);
    assert!(!module_images(&directory).join("dropped.png").exists());
}

#[gpui::test]
fn a_dropped_file_that_is_not_an_image_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let (directory, app, workspace, mut cx) = drag_workspace("guide.adoc", cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let text = text_of(&app, id, &mut cx);
    let to = source_point(&workspace, text.find('\n').unwrap(), &mut cx);
    let file = file_elsewhere("notes.txt", &mut cx);
    drop_files(&[file], to, &mut cx);
    assert_eq!(
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len()),
        1
    );
    assert_eq!(text_of(&app, id, &mut cx), text);
    assert!(!module_images(&directory).exists());
}

#[gpui::test]
fn a_screenshot_pasted_in_the_visual_editor_asks_its_name_and_alt_text(cx: &mut TestAppContext) {
    let (directory, app, visual, id, mut cx) = visual_antora(cx);
    let text = text_of(&app, id, &mut cx);
    place_caret(&visual, text.find("Set it up").unwrap(), &mut cx);
    copy_screenshot(&mut cx);

    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_input("flow");
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    cx.simulate_input("The flow");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(module_images(&directory).join("flow.png").is_file());
    let after = text_of(&app, id, &mut cx);
    assert!(after.contains("image::flow.png[The flow]\n"), "{after}");

    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), text);
    assert!(!module_images(&directory).join("flow.png").exists());
}

/// Where the text block holding `offset` begins in the visual editor.
fn visual_point(
    visual: &Entity<crate::visual::VisualView>,
    offset: usize,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|_, cx| {
        let visual = visual.read(cx);
        let shown = visual.shown().expect("a model");
        let (path, _, _) = shown.model.text_block_at(offset).expect("a text block");
        let layouts = visual.layouts().borrow();
        layouts
            .get(&path)
            .expect("the block is laid out")
            .position_for_index(0)
            .expect("its start is laid out")
            + gpui::point(px(1.), px(2.))
    })
}

#[gpui::test]
fn an_image_file_dropped_on_a_visual_block_goes_after_it_and_asks_for_its_alt_text(
    cx: &mut TestAppContext,
) {
    let (directory, app, visual, id, mut cx) = visual_antora(cx);
    let text = text_of(&app, id, &mut cx);
    // The caret in the later paragraph, the drop on the earlier.
    place_caret(&visual, text.find("Built by").unwrap(), &mut cx);
    let to = visual_point(&visual, text.find("Set it up").unwrap(), &mut cx);
    let file = file_elsewhere("dropped.png", &mut cx);

    drop_files(&[file], to, &mut cx);

    assert!(module_images(&directory).join("dropped.png").is_file());
    assert!(text_of(&app, id, &mut cx).contains("Set it up.\n\nimage::dropped.png[]\n\nBuilt by"));
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    cx.simulate_input("Dropped");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(text_of(&app, id, &mut cx).contains("image::dropped.png[Dropped]"));
}

#[gpui::test]
fn files_dropped_beside_the_visual_blocks_go_after_the_caret_s_and_several_ask_for_nothing(
    cx: &mut TestAppContext,
) {
    let (directory, app, visual, id, mut cx) = visual_antora(cx);
    let text = text_of(&app, id, &mut cx);
    let at = text.find("Set it up").unwrap();
    place_caret(&visual, at, &mut cx);
    let files = [
        file_elsewhere("one.png", &mut cx),
        file_elsewhere("two.png", &mut cx),
    ];
    // Below the page's text, still in the editor.
    let beside = gpui::point(visual_point(&visual, at, &mut cx).x, px(780.));

    drop_files(&files, beside, &mut cx);

    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(module_images(&directory).join("two.png").is_file());
    assert!(text_of(&app, id, &mut cx)
        .contains("Set it up.\n\nimage::one.png[]\n\nimage::two.png[]\n\nBuilt by"));
}

/// Issue #420: the title bar's PDF buttons open the PDF beside the editor or in its own window
/// and close what they opened, and the preview's close button closes it.
#[gpui::test]
fn the_pdf_buttons_close_what_they_opened(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    std::fs::write(&page, "= Page\n\nText.\n").unwrap();
    let app = app_with(Engine::new(Settings::default()), cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    let layout = |cx: &mut VisualTestContext| {
        let layout = cx.update(|_, cx| app.read(cx).engine.preview_layout());
        (layout.visible, layout.detached, layout.pdf)
    };
    let press = |selector: &'static str, cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        click(selector, cx);
    };

    press("title-pdf", &mut cx);
    assert_eq!(layout(&mut cx), (true, false, true), "the PDF, docked");
    press("title-pdf", &mut cx);
    assert_eq!(layout(&mut cx), (false, false, false), "closed again");

    press("title-pdf-window", &mut cx);
    assert_eq!(layout(&mut cx), (true, true, true), "the PDF in a window");
    press("title-pdf", &mut cx);
    assert_eq!(
        layout(&mut cx),
        (true, false, true),
        "docked from the window"
    );
    press("title-pdf-window", &mut cx);
    press("title-pdf-window", &mut cx);
    assert_eq!(layout(&mut cx), (false, false, false), "closed again");

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::VIEW_TOGGLE_PREVIEW, CommandArgs::None, cx)
                .unwrap();
        });
    });
    cx.run_until_parked();
    press("preview-close", &mut cx);
    assert_eq!(
        layout(&mut cx),
        (false, false, false),
        "closed by its button"
    );

    // The Preview button shows and hides the rendered page, and turns a PDF back into it.
    press("title-preview", &mut cx);
    assert_eq!(layout(&mut cx), (true, false, false), "the rendered page");
    press("title-pdf", &mut cx);
    press("title-preview", &mut cx);
    assert_eq!(
        layout(&mut cx),
        (true, false, false),
        "the rendered page again"
    );
    press("title-preview", &mut cx);
    assert_eq!(layout(&mut cx), (false, false, false), "closed");
    press("title-pdf-window", &mut cx);
    press("title-preview", &mut cx);
    assert_eq!(
        layout(&mut cx),
        (true, false, false),
        "the rendered page, docked"
    );
}

/// Issue #420: the PDF pages open fitted to the preview's width, and zoom from the toolbar, from
/// the zoom keys' actions wherever focus is, and on a scroll with the platform's modifier.
#[gpui::test]
fn the_pdf_preview_zooms(cx: &mut TestAppContext) {
    use crate::preview::pdf::PdfZoom;
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    std::fs::write(
        &page,
        "= Page\n\nFirst paragraph.\n\n<<<\n\nLast paragraph.\n",
    )
    .unwrap();
    let (app, workspace, mut cx) = previewing(vec![page], cx);
    cx.dispatch_action(crate::editor::bindings::TogglePdfPreview);
    let typeset = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .preview()
                .read(cx)
                .pdf_shown()
                .and_then(|shown| shown.pages.as_ref().ok().map(Vec::len))
                == Some(2)
        })
    };
    assert!(drain_until(&app, &mut cx, typeset), "the pages are shown");
    let zoom = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| workspace.read(cx).preview().read(cx).pdf_zoom())
    };
    let (mode, fitted) = zoom(&mut cx);
    assert_eq!(mode, PdfZoom::FitWidth);
    let width = cx
        .debug_bounds("pdf-preview-scroll")
        .expect("the pages are drawn")
        .size
        .width;
    let expected = (f32::from(width) - 32.0) / 595.0;
    assert!((fitted - expected).abs() < 0.01, "{fitted} for {width:?}");

    click("pdf-actual-size", &mut cx);
    assert_eq!(zoom(&mut cx), (PdfZoom::Scale(1.0), 1.0));
    click("pdf-zoom-in", &mut cx);
    assert_eq!(zoom(&mut cx), (PdfZoom::Scale(1.1), 1.1));
    click("pdf-zoom-out", &mut cx);
    click("pdf-zoom-out", &mut cx);
    assert_eq!(zoom(&mut cx), (PdfZoom::Scale(0.9), 0.9));
    click("pdf-fit-page", &mut cx);
    assert_eq!(zoom(&mut cx).0, PdfZoom::FitPage);

    // The keys' actions reach the PDF from the editor too.
    cx.dispatch_action(crate::image_view::ActualSize);
    cx.dispatch_action(crate::image_view::ZoomIn);
    assert_eq!(zoom(&mut cx), (PdfZoom::Scale(1.1), 1.1));
    cx.dispatch_action(crate::image_view::FitWidth);
    assert_eq!(zoom(&mut cx).0, PdfZoom::FitWidth);

    // A scroll up with the platform's modifier zooms in, and does not scroll.
    cx.dispatch_action(crate::image_view::ActualSize);
    let bounds = cx.debug_bounds("pdf-preview-scroll").unwrap();
    let modifiers = cx.update(|_, cx| gpui::Modifiers::secondary_key(cx));
    cx.simulate_event(gpui::ScrollEvent {
        position: bounds.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(40.))),
        modifiers,
        ..Default::default()
    });
    let (mode, scale) = zoom(&mut cx);
    assert!(matches!(mode, PdfZoom::Scale(_)) && scale > 1.1, "{scale}");

    // At 400% the pages in view are drawn again, sharper, once the zoom settles; at 100% they
    // are drawn again for that, with fewer pixels.
    let drawn = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| workspace.read(cx).preview().read(cx).pdf_drawn_pages())
    };
    workspace.update_in(&mut cx, |workspace, _, cx| {
        workspace.preview().update(cx, |preview, cx| {
            preview.zoom_pdf(crate::preview::pdf::ZoomStep::To(PdfZoom::Scale(4.0)), cx);
        });
    });
    let scale_factor = cx.update(|window, _| window.scale_factor());
    let sharp = drawn(&mut cx);
    assert!(!sharp.is_empty(), "no page was drawn");
    // As the zoom and the display ask for (or a page's pixels allow).
    assert!(
        sharp
            .iter()
            .all(|(_, scale)| *scale > 2.5 && *scale <= 4.0 * scale_factor + 0.01),
        "{sharp:?}"
    );
    cx.dispatch_action(crate::image_view::ActualSize);
    let actual = drawn(&mut cx);
    assert!(
        !actual.is_empty()
            && actual
                .iter()
                .all(|(_, scale)| (*scale - scale_factor).abs() < 0.01),
        "{actual:?}"
    );
}

/// Issue #499: of many pages only those near the view are drawn, at the scale the view needs,
/// and closing the PDF's window lets the GPU go of them.
#[gpui::test]
fn the_pdf_preview_draws_only_the_pages_near_the_view(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let mut text = "= Page\n\nFirst paragraph.\n".to_owned();
    for _ in 0..11 {
        text.push_str("\n<<<\n\nAnother paragraph.\n");
    }
    std::fs::write(&page, text).unwrap();
    let (app, workspace, mut cx) = previewing(vec![page], cx);
    cx.dispatch_action(crate::editor::bindings::TogglePdfPreview);
    let typeset = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .preview()
                .read(cx)
                .pdf_shown()
                .and_then(|shown| shown.pages.as_ref().ok().map(Vec::len))
                == Some(12)
        })
    };
    assert!(drain_until(&app, &mut cx, typeset), "the pages are shown");
    let drawn = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| workspace.read(cx).preview().read(cx).pdf_drawn_pages())
    };
    let first = drawn(&mut cx);
    let indices: Vec<usize> = first.iter().map(|(index, _)| *index).collect();
    assert!(
        !indices.is_empty() && indices.len() <= 3 && indices[0] == 0,
        "only the first pages, in view: {first:?}"
    );
    let (_, scale) = cx.update(|_, cx| workspace.read(cx).preview().read(cx).pdf_zoom());
    let scale_factor = cx.update(|window, _| window.scale_factor());
    assert!(
        first
            .iter()
            .all(|(_, drawn)| (drawn - scale * scale_factor).abs() < 0.01),
        "drawn for the view, not larger: {first:?} at {scale}"
    );

    // Detached, the PDF's own window draws its pages; closing it lets them go.
    crate::preview::pdf::RELEASED.with(|released| released.set(0));
    let press = |selector: &'static str, cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        click(selector, cx);
    };
    press("title-pdf-window", &mut cx);
    let detached_drawn = |cx: &mut VisualTestContext| {
        cx.cx.update(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, cx| window.draw(cx).clear(cx));
            }
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .detached_preview()
                .is_some_and(|preview| !preview.read(cx).pdf_drawn_pages().is_empty())
        })
    };
    assert!(drain_until(&app, &mut cx, detached_drawn));
    press("title-pdf-window", &mut cx);
    cx.run_until_parked();
    assert!(cx.update(|_, cx| workspace.read(cx).detached_preview().is_none()));
    assert!(
        crate::preview::pdf::RELEASED.with(std::cell::Cell::get) > 0,
        "the closed window's pages were let go"
    );
}

/// A long page name shortens in the preview's header rather than pushing its buttons, the
/// close button last, out of the pane.
#[gpui::test]
fn the_preview_header_keeps_its_close_button_in_view(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(
        &directory
            .path()
            .join("a_rather_long_page_name_for_the_events_staging_customer_table_reference.adoc"),
    );
    std::fs::write(&page, "= Page\n\nText.\n").unwrap();
    let (app, _workspace, mut cx) = previewing(vec![page], cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let header = cx
        .debug_bounds("preview-header")
        .expect("the header is drawn");
    let close = cx
        .debug_bounds("preview-close")
        .expect("the close button is drawn");
    assert!(
        close.right() <= header.right(),
        "the close button ends at {:?}, past the header's {:?}",
        close.right(),
        header.right()
    );
    click("preview-close", &mut cx);
    assert!(!cx.update(|_, cx| app.read(cx).engine.preview_layout().visible));
}

/// Issue #502: Fit Width from a menu or the palette reaches the active image, as the other zoom
/// actions do.
#[gpui::test]
fn fit_width_from_the_workspace_reaches_the_image(cx: &mut TestAppContext) {
    let (_directory, images, app, workspace, mut cx) = image_workspace(cx);
    open_path(
        &workspace,
        &images.join("logo.png"),
        adoc_engine::OpenDisposition::Persistent,
        &mut cx,
    );
    image_settled(&app, &workspace, &mut cx);
    let view = cx.update(|_, cx| workspace.read(cx).active_image_view().unwrap().clone());
    // Focus away from the viewer, as a menu or the palette leaves it.
    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(workspace.read(cx), cx);
        window.focus(&focus, cx);
    });
    cx.dispatch_action(crate::image_view::FitWidth);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).zoom()),
        crate::image_view::Zoom::FitWidth
    );
}

/// Issue #502: a sidebar link dropped on a read-only editor, the mirror window's, edits nothing.
#[gpui::test]
fn a_link_dropped_on_a_read_only_editor_edits_nothing(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let page = adoc_index::normalize_path(&directory.path().join("page.adoc"));
    let other = adoc_index::normalize_path(&directory.path().join("other.adoc"));
    std::fs::write(&page, "= Page\n\nText.\n").unwrap();
    std::fs::write(&other, "= Other\n").unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let id = cx.update(|cx| app.update(cx, |app, _| app.engine.open(&page).unwrap()));
    let linkable = cx.update(|cx| app.read(cx).engine.xref_to(id, &other, None).is_some());
    assert!(linkable, "the page can link to the other");
    let mut editor = None;
    let window = cx.open_window(size(px(600.), px(400.)), |window, cx| {
        let view = cx.new(|cx| SourceEditorView::new(app.clone(), id, true, window, cx));
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    let editor = editor.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let link = crate::sidebar::DraggedLink {
        path: other,
        section: None,
        label: "Other".into(),
    };
    cx.update(|window, cx| editor.update(cx, |editor, cx| editor.drop_link(&link, window, cx)));
    cx.run_until_parked();
    assert_eq!(document_text(&app, &mut cx), "= Page\n\nText.\n");
}

/// Issue #502: Cut that the engine refuses, here across a comment, leaves the clipboard as it
/// was.
#[gpui::test]
fn a_refused_cut_leaves_the_clipboard_alone(cx: &mut TestAppContext) {
    let text = "= Page\n\nFirst para\n\n// A note.\n\nSecond para\n";
    let (app, _, visual, id, mut cx) = visual_workspace(text, cx);
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".to_owned())));
    let start = text.find("para").unwrap();
    let end = text.rfind("para").unwrap();
    select_in_visual(&visual, start, end, &mut cx);
    cx.dispatch_action(crate::copying::Cut);
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), text, "refused");
    let clipboard = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(clipboard.as_deref(), Some("kept"));
}

/// Issue #502: clicking read-only text in the visual editor again shows the one notice, not
/// another beside it.
#[gpui::test]
fn clicking_read_only_text_again_shows_one_notice(cx: &mut TestAppContext) {
    let text = "= Page\n\n[subs=none]\nSome *literal stars* here.\n";
    let (_, _, visual, _, mut cx) = visual_workspace(text, cx);
    draw_visual(&visual, &mut cx);
    let notifications = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };
    let before = notifications(&mut cx);
    // The read-only paragraph, the second node, clicked three times.
    for _ in 0..3 {
        cx.update(|window, cx| {
            visual.update(cx, |visual, cx| {
                visual.mouse_down(&[1], gpui::Point::default(), false, 1, window, cx);
            });
        });
        cx.run_until_parked();
    }
    assert_eq!(notifications(&mut cx), before + 1);
}

/// Issue #502: a linked file's row does not offer Open Externally: where it leads is not the
/// system's to open.
#[cfg(unix)]
#[gpui::test]
fn a_linked_file_is_not_offered_to_the_system(cx: &mut TestAppContext) {
    let (_directory, root, app, _workspace, files, mut cx) = files_workspace(cx);
    std::os::unix::fs::symlink(root.join("README.md"), root.join("readme-link.md")).unwrap();
    cx.update(|_, cx| files.update(cx, |files, cx| files.refresh(cx)));
    assert!(drain_until(&app, &mut cx, |cx| {
        files_rows(&files, cx).contains(&"  readme-link.md →".to_owned())
    }));
    crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow_mut().clear());
    let index = files_row(&files, "readme-link.md →", &mut cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let selector: &'static str = Box::leak(format!("files-row-{index}").into_boxed_str());
    click_selector(selector, gpui::MouseButton::Right, &mut cx);
    // The second item: Open Externally for a file, the next one for a link.
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    let opened = crate::files_view::OPENED_EXTERNALLY.with(|opened| opened.borrow().clone());
    assert!(opened.is_empty(), "{opened:?}");
}

/// #600: a folder with Antora components but no playbook says so once it is indexed, and
/// Don't Show Again stops it for that folder.
#[gpui::test]
fn a_workspace_without_a_playbook_says_so_until_dismissed(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("docs"));
    copy_tree(&fixture("ui-macros/bare"), &root);
    // As the app runs it: with sessions, which remember Don't Show Again.
    let mut engine = Engine::new(
        Settings::default()
            .with_git_opt_in()
            .with_state_dir(Some(directory.path().join("state"))),
    );
    engine.enable_sessions();
    let app = app_with(engine, cx);
    let window = cx.open_window(size(px(1200.), px(800.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::new(app.clone(), Some(root.clone()), Vec::new(), window, cx));
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("playbook-notice-dismiss").is_some()
    }));
    click("playbook-notice-dismiss", &mut cx);
    redraw(&app, &mut cx);
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.playbook_notice()),
        None
    );
    // Once it has finished closing.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("playbook-notice-dismiss").is_none());
}

/// The DocBook export PRD, §11 test 21: Export Component as DocBook… and Export Page as
/// DocBook… write, through the save dialog, the documents the engine writes, with their
/// pictures beside them; Export DocBook Profile… exports the profile chosen; each is reported,
/// and no preview is opened nor any application offered.
#[gpui::test]
fn docbook_app_exports_through_engine(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(&directory.path().join("reference"));
    copy_dir(&fixture("docx/reference"), &root);
    std::fs::write(
        root.join(".adocfoundry.toml"),
        "[docbook.profiles.handbook]\ncomponent = \"2.0@manual\"\noutput = \"build/handbook.xml\"\n",
    )
    .unwrap();
    let page = root.join("manual/modules/ROOT/pages/media.adoc");
    let mut settings = Settings::default();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    let events = engine.subscribe();
    let app = app_with(engine, cx);
    let window = cx.open_window(size(px(1400.), px(900.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::new(
                app.clone(),
                Some(root.clone()),
                vec![page.clone()],
                window,
                cx,
            )
        });
        Root::new(view, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            app.read(cx).engine.active().is_some() && !app.read(cx).engine.is_indexing()
        })
    }));
    let tabs = cx.update(|_, cx| app.read(cx).engine.tab_order().len());

    // The component, through the save dialog.
    cx.dispatch_action(crate::editor::bindings::ExportComponentDocBook);
    let output = directory.path().join("manual.xml");
    let summary =
        finish_export(&app, &events, &output, &mut cx).unwrap_or_else(|error| panic!("{error}"));
    let from_app = std::fs::read_to_string(&output).unwrap();
    assert!(from_app.contains("<book "), "{from_app}");
    assert!(directory.path().join("manual_assets").is_dir());
    let message = crate::workspace_view::export_message(&output, &Ok(summary.clone()));
    assert!(
        message.starts_with(&format!(
            "Exported manual.xml ({} AsciiDoc pages)",
            summary.pages
        )),
        "{message}"
    );
    assert_eq!(
        crate::workspace_view::export_message(&output, &Err("no space".to_owned())),
        "DocBook export failed: no space"
    );
    // No application is offered for the document, as one is for a PDF.
    assert!(!crate::workspace_view::opens_after_export(&output));

    // What the engine writes for the same component.
    let from_engine = directory.path().join("engine/manual.xml");
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let (name, version) = ("manual".to_owned(), Some("2.0".to_owned()));
            app.engine
                .export_docbook_blocking(
                    adoc_engine::DocBookExportArgs::new(
                        adoc_engine::ExportTarget::Component { name, version },
                        from_engine.clone(),
                    ),
                    std::time::Duration::from_secs(120),
                )
                .unwrap();
        })
    });
    assert!(
        std::fs::read_to_string(&from_engine).unwrap() == from_app,
        "the app's document differs from the engine's"
    );

    // The active page, through the save dialog, once the engine's own export has reported.
    events.try_iter().for_each(drop);
    cx.dispatch_action(crate::editor::bindings::ExportPageDocBook);
    let output = directory.path().join("media.xml");
    let summary =
        finish_export(&app, &events, &output, &mut cx).unwrap_or_else(|error| panic!("{error}"));
    assert!(std::fs::read_to_string(&output)
        .unwrap()
        .contains("<article "));
    assert!(directory.path().join("media_assets/i1.png").is_file());
    assert_eq!(summary.sources, vec![page.clone()]);

    // The profile, from the picker, to the output it names.
    cx.dispatch_action(crate::editor::bindings::ExportDocBookProfile);
    cx.run_until_parked();
    cx.simulate_input("handbook");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let mut finished = None;
    assert!(drain_until(&app, &mut cx, |_| {
        finished = finished.take().or_else(|| {
            events.try_iter().find_map(|event| match event {
                adoc_engine::EngineEvent::ExportFinished { output, result } => {
                    Some((output, result))
                }
                _ => None,
            })
        });
        finished.is_some()
    }));
    let (output, result) = finished.unwrap();
    assert_eq!(output, root.join("build/handbook.xml"));
    result.unwrap_or_else(|error| panic!("{error}"));
    assert!(root.join("build/handbook_assets").is_dir());

    // No tab or preview opened for any of them.
    assert_eq!(
        cx.update(|_, cx| app.read(cx).engine.tab_order().len()),
        tabs
    );
}

// --- collaboration (COLLAB 6/8) -------------------------------------------------------------

/// Share asks first, showing what it would offer: nothing listens and no session starts until a
/// place to listen is chosen.
#[gpui::test]
fn collab_share_needs_confirmation(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    std::fs::write(root.join("page.adoc"), "= Page\n").unwrap();
    // As the app reads it: from the user settings file, which opening a folder reads again.
    let user = directory.path().join("settings.toml");
    std::fs::write(&user, "[collaboration]\nenabled = true\n").unwrap();
    let settings = Settings::load(Some(&user), None).unwrap().with_git_opt_in();
    let mut engine = Engine::new(settings);
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    redraw(&app, &mut cx);

    cx.dispatch_action(crate::editor::bindings::ShareWorkspace);
    redraw(&app, &mut cx);
    assert!(
        cx.debug_bounds("share-confirm").is_some(),
        "Share asks first"
    );
    assert!(cx.debug_bounds("share-start-0").is_some());
    assert!(cx.update(|_, cx| {
        let app = app.read(cx);
        !app.engine.in_session() && app.collaboration.is_idle()
    }));
    // Closing the dialog shares nothing.
    cx.simulate_keystrokes("escape");
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("share-confirm").is_none());
    assert!(cx.update(|_, cx| !app.read(cx).engine.in_session()));
}

#[gpui::test]
fn the_join_dialog_fills_and_checks_the_address(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    std::fs::write(root.join("page.adoc"), "= Page\n").unwrap();
    let user = directory.path().join("settings.toml");
    std::fs::write(
        &user,
        "[collaboration]\nenabled = true\n\n[comments]\nemail = \"ada@example.org\"\n",
    )
    .unwrap();
    let settings = Settings::load(Some(&user), None).unwrap().with_git_opt_in();
    let mut engine = Engine::new(settings);
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    redraw(&app, &mut cx);

    cx.dispatch_action(crate::editor::bindings::JoinSession);
    redraw(&app, &mut cx);
    let field = cx.debug_bounds("join-email").expect("an address field");
    assert!(cx.debug_bounds("join-email-problem").is_none());
    // Filled with the address: one more letter at its end is still one.
    cx.simulate_click(field.center(), gpui::Modifiers::none());
    cx.simulate_keystrokes("end");
    cx.simulate_input("x");
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("join-email-problem").is_none());
    cx.simulate_input(" not");
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("join-email-problem").is_some());
    // Join waits until it is fixed or emptied.
    cx.simulate_keystrokes("enter");
    redraw(&app, &mut cx);
    assert!(cx.debug_bounds("join-form").is_some());
}

/// The Session panel shows the host the address a knocking guest gives, as the guest's own and
/// unchecked, so a wrong one can be spotted before admitting; a guest who gave none shows none.
#[gpui::test]
fn the_session_panel_shows_a_knocking_guests_address(cx: &mut TestAppContext) {
    use adoc_collab::testing::{HostLink, Net};
    use adoc_engine::{protocol::PeerId, LinkEvent};

    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    std::fs::write(root.join("page.adoc"), "= Page\n").unwrap();
    let net = std::sync::Arc::new(std::sync::Mutex::new(Net::default()));
    let mut host = Engine::new(Settings::default().with_git_opt_in());
    host.host_session(
        Box::new(HostLink(net.clone())),
        &root,
        &["page.adoc".into()],
        "Host",
    )
    .unwrap();
    for (peer, name, email) in [(1, "Ada", Some("ada@example.com")), (2, "Bea", None)] {
        net.lock().unwrap().to_host.push_back(LinkEvent::Knock {
            peer: PeerId(peer),
            name: name.to_owned(),
            email: email.map(str::to_owned),
        });
    }
    host.pump();
    assert_eq!(host.session_knocks().len(), 2);
    let app = app_with(host, cx);
    let (workspace, mut cx) = workspace_window(&app, Vec::new(), cx);
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.show_session_for_test(cx)));
    redraw(&app, &mut cx);

    assert!(cx.debug_bounds("session-admit-1").is_some(), "Ada waits");
    assert!(
        cx.debug_bounds("session-knock-email-1").is_some(),
        "Ada's address is shown"
    );
    assert!(cx.debug_bounds("session-admit-2").is_some(), "Bea waits");
    assert!(
        cx.debug_bounds("session-knock-email-2").is_none(),
        "Bea gave no address"
    );
}

/// A host engine and the app's engine as a guest, over the in-memory link, with the guest let
/// in as a Viewer and the shared page open in a source editor.
struct GuestSetup {
    _directory: tempfile::TempDir,
    net: std::sync::Arc<std::sync::Mutex<adoc_collab::testing::Net>>,
    host: Engine,
    app: Entity<AppState>,
    editor: Entity<SourceEditorView>,
    cx: VisualTestContext,
}

fn pump_both(setup: &mut GuestSetup) {
    for _ in 0..20 {
        setup.host.pump();
        let app = setup.app.clone();
        setup
            .cx
            .update(|_, cx| app.update(cx, |app, cx| app.drain(cx)));
        setup.cx.run_until_parked();
    }
}

fn guest_setup(cx: &mut TestAppContext) -> GuestSetup {
    guest_setup_with(cx, "= Page\n")
}

/// [`guest_setup`] with the shared page's text.
fn guest_setup_with(cx: &mut TestAppContext, page: &str) -> GuestSetup {
    use adoc_collab::testing::{GuestLink, HostLink, Net};
    use adoc_engine::{protocol::PeerId, LinkEvent};

    init(cx);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("page.adoc"), page).unwrap();
    let net = std::sync::Arc::new(std::sync::Mutex::new(Net::default()));
    let mut host = Engine::new(Settings::default().with_git_opt_in());
    host.host_session(
        Box::new(HostLink(net.clone())),
        directory.path(),
        &["page.adoc".into()],
        "Host",
    )
    .unwrap();
    let peer = PeerId(1);
    let mut guest = Engine::new(Settings::default().with_git_opt_in());
    guest
        .join_session(Box::new(GuestLink {
            net: net.clone(),
            me: peer,
        }))
        .unwrap();
    net.lock().unwrap().to_host.push_back(LinkEvent::Knock {
        peer,
        name: "Ada".to_owned(),
        email: None,
    });
    host.pump();
    host.admit_peer(peer).unwrap();
    host.pump();
    for _ in 0..5 {
        guest.pump();
        host.pump();
    }
    guest.open_session_file(1).unwrap();
    for _ in 0..5 {
        guest.pump();
        host.pump();
    }
    let document = guest.session_document(1).expect("the shared page arrived");
    let app = app_with(guest, cx);
    let (editor, window) = editor_window(&app, document, cx);
    let cx = VisualTestContext::from_window(window.into(), cx);
    GuestSetup {
        _directory: directory,
        net,
        host,
        app,
        editor,
        cx,
    }
}

fn guest_text(setup: &mut GuestSetup) -> String {
    let app = setup.app.clone();
    setup.cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        engine
            .document(engine.session_document(1).unwrap())
            .unwrap()
            .text_string()
    })
}

fn host_text(setup: &GuestSetup) -> String {
    let id = setup.host.session_document(1).unwrap();
    setup.host.document(id).unwrap().text_string()
}

/// A Viewer sees the shared page and its changes but cannot change it: typing changes neither
/// the engine nor the widget, and nothing reaches the host. Made an Editor, typing does.
#[gpui::test]
fn collab_viewer_cannot_edit(cx: &mut TestAppContext) {
    let mut setup = guest_setup(cx);
    let editor = setup.editor.clone();
    let app = setup.app.clone();
    setup.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(7, 7), window, cx)
        });
    });
    setup.cx.simulate_keystrokes("x y z");
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(guest_text(&mut setup), "= Page\n");
    assert_eq!(widget_text(&editor, &mut setup.cx), "= Page\n");
    assert_eq!(host_text(&setup), "= Page\n");
    // The page is not this computer's to save, and is never marked unsaved here.
    assert!(setup.cx.update(|_, cx| {
        let engine = &app.read(cx).engine;
        !engine
            .document(engine.session_document(1).unwrap())
            .unwrap()
            .dirty
    }));

    // The host's own edits arrive.
    let id = setup.host.session_document(1).unwrap();
    setup
        .host
        .invoke(
            ids::EDIT_INSERT_TEXT,
            CommandArgs::Text {
                id,
                range: SourceRange::new(0, 0),
                text: "// ".to_owned(),
            },
        )
        .unwrap();
    pump_both(&mut setup);
    assert_eq!(widget_text(&editor, &mut setup.cx), "// = Page\n");

    // Let edit, the guest's typing reaches the host.
    setup
        .host
        .set_peer_role(
            adoc_engine::protocol::PeerId(1),
            adoc_engine::protocol::Role::Editor,
        )
        .unwrap();
    pump_both(&mut setup);
    setup.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(10, 10), window, cx)
        });
    });
    setup.cx.simulate_keystrokes("o k");
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(host_text(&setup), "// = Page\nok");
    assert_eq!(widget_text(&editor, &mut setup.cx), "// = Page\nok");
    assert!(setup.net.lock().unwrap().removed.is_empty());
}

/// The host's caret and selection are drawn in the guest's editor and follow the host's edits
/// (PRD §10 `collab_remote_carets_follow_edits`); the guest's own selection reaches the host.
#[gpui::test]
fn collab_remote_carets_follow_edits(cx: &mut TestAppContext) {
    let mut setup = guest_setup(cx);
    let editor = setup.editor.clone();
    let id = setup.host.session_document(1).unwrap();
    setup.host.share_selection(id, 2, 6);
    pump_both(&mut setup);
    let shown = setup.cx.update(|_, cx| {
        editor
            .read(cx)
            .shown_carets()
            .iter()
            .map(|caret| (caret.name.clone(), caret.anchor, caret.head))
            .collect::<Vec<_>>()
    });
    assert_eq!(shown, [("Host".to_owned(), 2, 6)]);

    // The host types before them: the selection moves with its text.
    setup
        .host
        .invoke(
            ids::EDIT_INSERT_TEXT,
            CommandArgs::Text {
                id,
                range: SourceRange::new(0, 0),
                text: "// ".to_owned(),
            },
        )
        .unwrap();
    pump_both(&mut setup);
    let shown = setup.cx.update(|_, cx| {
        editor
            .read(cx)
            .shown_carets()
            .first()
            .map(|caret| (caret.anchor, caret.head))
    });
    assert_eq!(shown, Some((5, 9)));

    // The guest's own caret reaches the host.
    setup.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.reveal(SourceRange::new(3, 3), window, cx)
        });
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    let carets = setup.host.peer_carets(id);
    assert_eq!(carets.len(), 1);
    assert_eq!((carets[0].name.as_str(), carets[0].head), ("Ada", 3));
}

/// Following the host keeps its caret in view, scrolling once it leaves the view; a click in
/// the editor stops following (#767).
#[gpui::test]
fn following_keeps_the_leaders_caret_in_view_and_a_click_stops_it(cx: &mut TestAppContext) {
    use adoc_engine::protocol::PeerId;
    use gpui_component::input::RopeExt as _;

    let page: String = std::iter::once("= Page\n".to_owned())
        .chain((1..=400).map(|line| format!("Line {line}.\n")))
        .collect();
    let mut setup = guest_setup_with(cx, &page);
    let app = setup.app.clone();
    let shown = setup.cx.update(|_, cx| setup.editor.read(cx).document());
    setup.cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            // The page is shown, as its tab is in the app.
            app.engine.set_active(shown);
            app.invoke(
                ids::COLLAB_FOLLOW,
                CommandArgs::Custom(serde_json::json!({ "peer": 0 })),
                cx,
            )
            .unwrap();
        });
    });
    pump_both(&mut setup);
    let following = |setup: &mut GuestSetup| {
        let app = setup.app.clone();
        setup.cx.update(|_, cx| app.read(cx).engine.following())
    };
    assert_eq!(following(&mut setup), Some(PeerId::HOST));

    // The host's caret near the end: the guest's editor brings it into view.
    let id = setup.host.session_document(1).unwrap();
    let far = page.find("Line 380.").unwrap();
    setup.host.share_selection(id, far, far);
    pump_both(&mut setup);
    let editor = setup.editor.clone();
    let rows = setup.cx.update(|_, cx| {
        let state = editor.read(cx).state_for_test().read(cx);
        let line = state.text().offset_to_position(far).line as usize;
        let row = state.display_map().buffer_line_to_display_row(line);
        (state.visible_row_range(), row)
    });
    let (visible, row) = rows;
    assert!(
        visible.as_ref().is_some_and(|rows| rows.contains(&row)),
        "row {row} not in {visible:?}"
    );

    // A click in the editor takes over.
    let centre = setup.cx.update(|window, _| window.bounds().center());
    setup
        .cx
        .simulate_mouse_down(centre, gpui::MouseButton::Left, gpui::Modifiers::none());
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(following(&mut setup), None);

    // Following again, a turn of the scroll wheel takes over too.
    setup.cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COLLAB_FOLLOW,
                CommandArgs::Custom(serde_json::json!({ "peer": 0 })),
                cx,
            )
            .unwrap();
        });
    });
    pump_both(&mut setup);
    assert_eq!(following(&mut setup), Some(PeerId::HOST));
    setup.cx.simulate_event(gpui::ScrollEvent {
        position: centre,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., 3.)),
        ..Default::default()
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(following(&mut setup), None);
}

/// An input method's composition goes on through another participant's edit before it, marked
/// again where the edit moved it, and commits to the right place for both.
#[gpui::test]
fn a_composition_survives_a_remote_edit_before_it(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    let mut setup = guest_setup(cx);
    setup
        .host
        .set_peer_role(
            adoc_engine::protocol::PeerId(1),
            adoc_engine::protocol::Role::Editor,
        )
        .unwrap();
    pump_both(&mut setup);
    let editor = setup.editor.clone();
    let state = setup
        .cx
        .update(|_, cx| editor.read(cx).state_for_test().clone());
    // Ada starts composing at the end of the page.
    setup.cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            state.set_selected_range(7..7, cx);
            for stage in ["に", "にほ"] {
                let marked = state.marked_text_range(window, cx);
                state.replace_and_mark_text_in_range(marked, stage, None, window, cx);
            }
        });
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);

    // The host types at the start meanwhile.
    let id = setup.host.session_document(1).unwrap();
    setup
        .host
        .invoke(
            ids::EDIT_INSERT_TEXT,
            CommandArgs::Text {
                id,
                range: SourceRange::new(0, 0),
                text: "// ".to_owned(),
            },
        )
        .unwrap();
    pump_both(&mut setup);
    assert_eq!(widget_text(&editor, &mut setup.cx), "// = Page\nにほ");
    let marked = setup
        .cx
        .update(|window, cx| state.update(cx, |state, cx| state.marked_text_range(window, cx)));
    assert_eq!(
        marked,
        Some(10..12),
        "still composing, moved by the host's edit"
    );

    // Committed, the composition lands where it is, for both.
    setup.cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            let marked = state.marked_text_range(window, cx);
            state.replace_text_in_range(marked, "日本", window, cx);
        });
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(widget_text(&editor, &mut setup.cx), "// = Page\n日本");
    assert_eq!(guest_text(&mut setup), "// = Page\n日本");
    assert_eq!(host_text(&setup), "// = Page\n日本");
}

/// A composition goes on through two edits by another participant, each marking it again:
/// ending it the second time reports nothing new, and neither end reaches the engine.
#[gpui::test]
fn a_composition_survives_two_remote_edits_before_it(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    let mut setup = guest_setup(cx);
    setup
        .host
        .set_peer_role(
            adoc_engine::protocol::PeerId(1),
            adoc_engine::protocol::Role::Editor,
        )
        .unwrap();
    pump_both(&mut setup);
    let editor = setup.editor.clone();
    let state = setup
        .cx
        .update(|_, cx| editor.read(cx).state_for_test().clone());
    setup.cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            state.set_selected_range(7..7, cx);
            for stage in ["に", "にほ"] {
                let marked = state.marked_text_range(window, cx);
                state.replace_and_mark_text_in_range(marked, stage, None, window, cx);
            }
        });
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);

    let id = setup.host.session_document(1).unwrap();
    for text in ["// ", "x"] {
        setup
            .host
            .invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(0, 0),
                    text: text.to_owned(),
                },
            )
            .unwrap();
        pump_both(&mut setup);
    }
    assert_eq!(widget_text(&editor, &mut setup.cx), "x// = Page\nにほ");
    assert_eq!(guest_text(&mut setup), "x// = Page\n");
    let marked = setup
        .cx
        .update(|window, cx| state.update(cx, |state, cx| state.marked_text_range(window, cx)));
    assert_eq!(marked, Some(11..13), "still composing, moved by both edits");

    setup.cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            let marked = state.marked_text_range(window, cx);
            state.replace_text_in_range(marked, "日本", window, cx);
        });
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(widget_text(&editor, &mut setup.cx), "x// = Page\n日本");
    assert_eq!(guest_text(&mut setup), "x// = Page\n日本");
    assert_eq!(host_text(&setup), "x// = Page\n日本");
}

/// Another participant's change across the place of a composition ends it: the engine's text
/// wins, and the provisional text reaches neither the engine nor the host.
#[gpui::test]
fn a_remote_edit_across_a_composition_ends_it(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    let mut setup = guest_setup(cx);
    setup
        .host
        .set_peer_role(
            adoc_engine::protocol::PeerId(1),
            adoc_engine::protocol::Role::Editor,
        )
        .unwrap();
    pump_both(&mut setup);
    let editor = setup.editor.clone();
    let state = setup
        .cx
        .update(|_, cx| editor.read(cx).state_for_test().clone());
    // Composing inside the word the host is about to replace.
    setup.cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            state.set_selected_range(4..4, cx);
            for stage in ["に", "にほ"] {
                let marked = state.marked_text_range(window, cx);
                state.replace_and_mark_text_in_range(marked, stage, None, window, cx);
            }
        });
    });
    setup.cx.run_until_parked();
    pump_both(&mut setup);

    // The host replaces the whole page meanwhile.
    let id = setup.host.session_document(1).unwrap();
    setup
        .host
        .invoke(
            ids::EDIT_REPLACE_RANGE,
            CommandArgs::Text {
                id,
                range: SourceRange::new(0, 7),
                text: "= Other\n".to_owned(),
            },
        )
        .unwrap();
    pump_both(&mut setup);
    setup.cx.run_until_parked();
    pump_both(&mut setup);
    assert_eq!(widget_text(&editor, &mut setup.cx), "= Other\n");
    assert_eq!(guest_text(&mut setup), "= Other\n");
    assert_eq!(host_text(&setup), "= Other\n");
}

/// Comments (#762, COMMENTS 3/4): Add Comment on the selection opens a box in the Comments
/// panel, the comment is marked in the editor and named in the status bar, and Next Comment
/// selects it.
#[gpui::test]
fn a_comment_is_added_from_the_selection_and_shown(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let start = text.find("words").unwrap();
    let end = start + "words".len();
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start..end, cx);
            });
    });

    cx.dispatch_action(crate::editor::bindings::AddComment);
    cx.run_until_parked();
    assert!(cx.debug_bounds("comments-panel").is_some());
    assert!(cx.debug_bounds("comment-box").is_some());
    cx.simulate_keystrokes("W h y ?");
    click("comment-submit", &mut cx);
    cx.run_until_parked();

    let id = cx.update(|_, cx| editor.read(cx).document());
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].text, "Why?");
    assert_eq!(comments[0].quote, "words");
    assert!(
        cx.debug_bounds("comment-box").is_none(),
        "the box is put away"
    );
    let marked = cx.update(|_, cx| editor.read(cx).shown_comments().to_vec());
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0], start..end);

    // The caret inside it: the status bar names it.
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start + 2..start + 2, cx);
            });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("status-comment").is_some());

    // Next Comment from the top of the page (the editor has the focus back) selects it.
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(0..0, cx);
            });
    });
    cx.dispatch_action(crate::editor::bindings::NextComment);
    cx.run_until_parked();
    let selected = cx.update(|_, cx| editor.read(cx).selection(cx));
    assert_eq!(selected, start..end);

    // Resolving it takes its mark away and folds it under Resolved.
    click_dynamic(&format!("comment-resolve-{}", comments[0].id), &mut cx);
    cx.run_until_parked();
    assert!(cx.update(|_, cx| editor.read(cx).shown_comments().is_empty()));
    assert!(cx.debug_bounds("comments-resolved").is_some());
}

/// Suggested changes (#763, SUGGEST 3/4): Suggest Change on the selection opens a box with the
/// selected text to change, the card offers Accept and Reject and says the change in words, and
/// accepting edits the page, folds the card as accepted and is undone with the page's Undo.
#[gpui::test]
fn a_suggestion_is_made_accepted_and_shown(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let start = text.find("words").unwrap();
    let end = start + "words".len();
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start..end, cx);
            });
    });

    cx.dispatch_action(crate::editor::bindings::SuggestChange);
    cx.run_until_parked();
    assert!(cx.debug_bounds("comments-panel").is_some());
    assert!(cx.debug_bounds("suggestion-replacement").is_some());
    assert!(cx.debug_bounds("comment-box").is_some(), "the note");
    // The selected text is the replacement's start, all selected: typing replaces it.
    cx.simulate_keystrokes("t e r m s");
    click("comment-submit", &mut cx);
    cx.run_until_parked();

    let id = cx.update(|_, cx| editor.read(cx).document());
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(comments.len(), 1);
    let suggestion = comments[0].suggestion.clone().expect("a suggestion");
    assert_eq!(suggestion.original, "words");
    assert_eq!(suggestion.replacement, "terms");
    assert_eq!(comments[0].text, "");
    assert!(cx.debug_bounds("suggestion-replacement").is_none());
    let key = comments[0].id;
    assert!(cx
        .debug_bounds(Box::leak(format!("comment-accept-{key}").into_boxed_str()))
        .is_some());
    assert!(cx
        .debug_bounds(Box::leak(format!("comment-reject-{key}").into_boxed_str()))
        .is_some());
    // Read aloud as the change it makes, the common ending left out.
    let label = format!(
        "Suggestion by {}: replace \u{2018}word\u{2019} with \u{2018}term\u{2019}",
        comments[0].author.name
    );
    assert!(
        cx.debug_bounds(Box::leak(label.clone().into_boxed_str()))
            .is_some(),
        "{label}"
    );

    click_dynamic(&format!("comment-accept-{key}"), &mut cx);
    cx.run_until_parked();
    let accepted = "= Page\n\nSome terms to comment on.\n";
    assert_eq!(document_text(&app, &mut cx), accepted);
    assert_eq!(widget_text(&editor, &mut cx), accepted);
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(
        comments[0].suggestion.as_ref().unwrap().state,
        adoc_engine::SuggestionState::Accepted
    );
    assert!(cx.debug_bounds("comments-resolved").is_some(), "folded");
    assert!(cx
        .debug_bounds(Box::leak(format!("comment-accept-{key}").into_boxed_str()))
        .is_none());

    // Undo puts the text back; the suggestion stays accepted until reopened.
    let focus = cx.update(|_, cx| gpui::Focusable::focus_handle(editor.read(cx), cx));
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.dispatch_action(crate::editor::bindings::Undo);
    cx.run_until_parked();
    assert_eq!(document_text(&app, &mut cx), text);
    assert_eq!(widget_text(&editor, &mut cx), text);
}

/// Opens Suggest Change on "words" of a new page, types "terms" as the replacement, and inserts
/// `typed` at `at` bytes into "words" (negative: before it) while the box is open, as someone
/// else's edit would.
fn suggest_while_the_page_changes(
    at: isize,
    typed: &str,
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    Entity<WorkspaceView>,
    adoc_engine::DocumentId,
    VisualTestContext,
    tempfile::TempDir,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let start = text.find("words").unwrap();
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start..start + "words".len(), cx);
            });
    });
    cx.dispatch_action(crate::editor::bindings::SuggestChange);
    cx.run_until_parked();
    cx.simulate_keystrokes("t e r m s");

    let id = cx.update(|_, cx| editor.read(cx).document());
    let at = start.checked_add_signed(at).unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: adoc_core::SourceRange::new(at, at),
                    text: typed.to_owned(),
                },
                cx,
            )
            .unwrap();
        })
    });
    cx.run_until_parked();
    click("comment-submit", &mut cx);
    cx.run_until_parked();
    (app, workspace, id, cx, directory)
}

/// Selects "words", opens Add Comment and types a note, then replaces the text at `at..to` of
/// the page (offsets from the start of "words") with `typed` and sends the comment.
fn comment_while_the_page_changes(
    at: isize,
    to: isize,
    typed: &str,
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    adoc_engine::DocumentId,
    VisualTestContext,
    tempfile::TempDir,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let start = text.find("words").unwrap();
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start..start + "words".len(), cx);
            });
    });
    cx.dispatch_action(crate::editor::bindings::AddComment);
    cx.run_until_parked();
    cx.simulate_keystrokes("W h y ?");

    let id = cx.update(|_, cx| editor.read(cx).document());
    let range = SourceRange::new(
        start.checked_add_signed(at).unwrap(),
        start.checked_add_signed(to).unwrap(),
    );
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range,
                    text: typed.to_owned(),
                },
                cx,
            )
            .unwrap();
        })
    });
    cx.run_until_parked();
    click("comment-submit", &mut cx);
    cx.run_until_parked();
    (app, id, cx, directory)
}

/// Comments (#785): the Add Comment box's range follows the text while it is open, so text
/// typed before the selected word moves the comment with it rather than onto other text.
#[gpui::test]
fn a_comment_box_follows_its_text_as_the_page_changes(cx: &mut TestAppContext) {
    let before = -("Some ".len() as isize);
    let (app, id, mut cx, _directory) = comment_while_the_page_changes(before, before, "Now ", cx);
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(comments.len(), 1, "{comments:?}");
    assert_eq!(comments[0].text, "Why?");
    assert_eq!(comments[0].quote, "words");
    assert!(cx.debug_bounds("comment-box").is_none(), "the box closed");
}

/// Comments (#785): the selected word deleted while the Add Comment box is open leaves it no
/// text, and the comment is refused rather than put on the text beside it.
#[gpui::test]
fn a_comment_box_whose_text_is_deleted_adds_nothing(cx: &mut TestAppContext) {
    let (app, id, mut cx, _directory) =
        comment_while_the_page_changes(0, "words".len() as isize, "", cx);
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert!(comments.is_empty(), "{comments:?}");
}

/// Suggested changes (#763): the box's range follows the text while it is open, so text typed
/// before the selected words moves the suggestion with them rather than refusing it.
#[gpui::test]
fn a_suggestion_box_follows_its_text_as_the_page_changes(cx: &mut TestAppContext) {
    let (app, _workspace, id, mut cx, _directory) =
        suggest_while_the_page_changes(-("Some ".len() as isize), "Now ", cx);
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(comments.len(), 1, "{comments:?}");
    let text = cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().text.to_string());
    let start = text.find("words").unwrap();
    assert_eq!(
        comments[0].range,
        SourceRange::new(start, start + "words".len())
    );
    let suggestion = comments[0].suggestion.as_ref().unwrap();
    assert_eq!(suggestion.original, "words");
    assert_eq!(suggestion.replacement, "terms");
    assert!(
        cx.debug_bounds("suggestion-replacement").is_none(),
        "the box closed"
    );
}

/// Suggested changes (#763, SUGGEST 3/4): text typed inside the selected words while the box is
/// open changes what the suggestion was begun on, so the engine refuses it, and the box stays
/// open with the replacement typed.
#[gpui::test]
fn a_suggestion_box_refuses_text_changed_while_open(cx: &mut TestAppContext) {
    let (app, workspace, id, mut cx, _directory) = suggest_while_the_page_changes(2, "r", cx);
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert!(comments.is_empty(), "{comments:?}");
    assert!(
        cx.debug_bounds("suggestion-replacement").is_some(),
        "still open"
    );
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).suggestion_replacement_for_test(cx)),
        Some("terms".to_owned())
    );
}

/// Suggested changes (#763, SUGGEST 3/4): the source editor frames an undecided suggestion's
/// range, strikes through the part accepting would remove while it can be accepted, and marks
/// its line in the gutter, with no comment fill; the status bar names it with the caret inside;
/// once accepted it is not marked at all.
#[gpui::test]
fn a_suggestion_is_marked_in_the_source_editor(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());
    let id = cx.update(|_, cx| editor.read(cx).document());
    let suggest = |start: usize, original: &str, replacement: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.invoke(
                    ids::COMMENTS_SUGGEST,
                    CommandArgs::Comment(adoc_engine::CommentRequest::Suggest {
                        id,
                        range: SourceRange::new(start, start + original.len()),
                        original: Some(original.to_owned()),
                        replacement: replacement.to_owned(),
                        text: String::new(),
                    }),
                    cx,
                )
                .unwrap();
            })
        });
        cx.run_until_parked();
    };
    let start = text.find("words").unwrap();
    let end = start + "words".len();
    suggest(start, "words", "terms", &mut cx);

    let shown = cx.update(|_, cx| editor.read(cx).shown_suggestions().clone());
    assert_eq!(shown.frames.len(), 1, "{shown:?}");
    assert_eq!(shown.frames[0].range(), &(start..end));
    assert_eq!(
        shown.frames[0].style(),
        gpui_component::input::RangeDecorationStyle::Frame
    );
    // Accepting would replace "word" with "term": the common "s" is not struck.
    assert_eq!(shown.struck.len(), 1, "{shown:?}");
    assert_eq!(shown.struck[0].range, start..start + "word".len());
    assert!(shown.struck[0].style.strikethrough.is_some());
    assert_eq!(shown.gutter, vec![start..end]);
    assert!(
        cx.update(|_, cx| editor.read(cx).shown_comments().is_empty()),
        "a suggestion is not filled as a comment is"
    );

    // The caret inside it: the status bar names it, as a suggestion and not a comment.
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start + 2..start + 2, cx);
            });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("status-suggestion").is_some());
    assert!(cx.debug_bounds("status-comment").is_none());
    let author = cx.update(|_, cx| app.read(cx).engine.comments(id)[0].author.name.clone());
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).status_comment_for_test(cx)),
        Some(format!(
            "Suggestion by {author}: replace \u{2018}word\u{2019} with \u{2018}term\u{2019}"
        ))
    );

    // Accepted, it is marked no more, and the caret inside its text names nothing.
    let comment = cx.update(|_, cx| app.read(cx).engine.comments(id)[0].id);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COMMENTS_ACCEPT,
                CommandArgs::Comment(adoc_engine::CommentRequest::Accept {
                    id,
                    comment,
                    seen: None,
                }),
                cx,
            )
            .unwrap();
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        editor
            .read(cx)
            .state_for_test()
            .clone()
            .update(cx, |state, cx| {
                state.set_selected_range(start + 2..start + 2, cx);
            });
    });
    cx.run_until_parked();
    let shown = cx.update(|_, cx| editor.read(cx).shown_suggestions().clone());
    assert!(shown.frames.is_empty(), "{shown:?}");
    assert!(shown.struck.is_empty(), "{shown:?}");
    assert!(shown.gutter.is_empty(), "{shown:?}");
    assert!(cx.debug_bounds("status-suggestion").is_none());
    assert!(cx.debug_bounds("status-comment").is_none());

    // An outdated suggestion is framed but not struck: accepting it would do nothing.
    let at = text.find("comment").unwrap();
    suggest(at, "comment", "remark", &mut cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(at + 3, at + 3),
                    text: "x".to_owned(),
                },
                cx,
            )
            .unwrap();
        })
    });
    cx.run_until_parked();
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    let outdated = comments
        .iter()
        .find(|comment| {
            comment
                .suggestion
                .as_ref()
                .is_some_and(|suggestion| suggestion.original == "comment")
        })
        .expect("the second suggestion");
    assert_eq!(
        outdated.suggestion.as_ref().unwrap().state,
        adoc_engine::SuggestionState::Outdated
    );
    let shown = cx.update(|_, cx| editor.read(cx).shown_suggestions().clone());
    assert_eq!(shown.frames.len(), 1, "{shown:?}");
    assert_eq!(
        shown.frames[0].range(),
        &(outdated.range.start..outdated.range.end)
    );
    assert!(shown.struck.is_empty(), "{shown:?}");
    assert_eq!(shown.gutter.len(), 1);
}

fn click_dynamic(selector: &str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is not drawn"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
}

/// Comments (#762, COMMENTS 4/4): the visual editor fills a page's open comments, as the source
/// editor marks them, and stops once one is resolved.
#[gpui::test]
fn the_visual_editor_marks_a_pages_comments(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.simulate_keystrokes("secondary-k w");
    settle_engine(&app, &mut cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    let start = text.find("words").unwrap();
    let range = adoc_core::SourceRange::new(start, start + "words".len());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COMMENTS_ADD,
                CommandArgs::Comment(adoc_engine::CommentRequest::Add {
                    id,
                    range,
                    text: "Which words?".to_owned(),
                }),
                cx,
            )
            .unwrap();
        });
    });
    settle_engine(&app, &mut cx);
    let commented = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = visual.read(cx);
            let shown = view.shown().cloned().unwrap();
            view.commented(&shown, cx)
        })
    };
    assert_eq!(commented(&mut cx), vec![range]);

    let comment = cx.update(|_, cx| app.read(cx).engine.comments(id)[0].id);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COMMENTS_RESOLVE,
                CommandArgs::Comment(adoc_engine::CommentRequest::Resolve {
                    id,
                    comment,
                    resolved: true,
                }),
                cx,
            )
            .unwrap();
        });
    });
    settle_engine(&app, &mut cx);
    assert!(commented(&mut cx).is_empty());
}

/// Suggested changes (#763, SUGGEST 4/4): the visual editor shows what a pending suggestion
/// would insert after the part it would remove, as text the page does not hold: typing at the
/// caret beside it edits only the page, and once accepted it is shown no more.
#[gpui::test]
fn the_visual_editor_shows_a_suggestion_inline(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Page\n\nSome words to comment on.\n";
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.simulate_keystrokes("secondary-k w");
    settle_engine(&app, &mut cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    let start = text.find("words").unwrap();
    let end = start + "words".len();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COMMENTS_SUGGEST,
                CommandArgs::Comment(adoc_engine::CommentRequest::Suggest {
                    id,
                    range: SourceRange::new(start, end),
                    original: Some("words".to_owned()),
                    replacement: "text".to_owned(),
                    text: String::new(),
                }),
                cx,
            )
            .unwrap();
        })
    });
    settle_engine(&app, &mut cx);
    draw_visual(&visual, &mut cx);
    let suggested = cx.update(|_, cx| {
        let view = visual.read(cx);
        let shown = view.shown().cloned().unwrap();
        (view.suggested(&shown, cx), view.commented(&shown, cx))
    });
    assert_eq!(
        suggested.0,
        vec![(SourceRange::new(start, end), end, "text".to_owned(), false)]
    );
    assert!(
        suggested.1.is_empty(),
        "a suggestion is not filled as a comment is"
    );
    let shown_at = |offset: usize, cx: &mut VisualTestContext| {
        cx.update(|_, cx| visual.read(cx).shown_text_for_test(offset).unwrap())
    };
    // `Some words` is struck, then `text` shown after it; the display text is the page's.
    let shown = shown_at(start, &mut cx);
    assert_eq!(shown.text, "Some wordstext to comment on.");
    assert_eq!(shown.insertions.len(), 1);
    assert_eq!(
        (shown.insertions[0].at, shown.insertions[0].shown.clone()),
        (10, 10..14)
    );
    assert_eq!(shown.span(5..10), 5..10, "the strike stops before it");
    assert_eq!(shown.display_len, "Some words to comment on.".len());

    // Typed at the caret after `words`, the text goes into the page only, after what is shown.
    place_caret(&visual, end, &mut cx);
    cx.simulate_keystrokes("x");
    settle_engine(&app, &mut cx);
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome wordsx to comment on.\n"
    );
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    let suggestion = comments[0].suggestion.clone().unwrap();
    assert_eq!(suggestion.state, adoc_engine::SuggestionState::Pending);
    draw_visual(&visual, &mut cx);
    assert_eq!(
        shown_at(start, &mut cx).text,
        "Some wordstextx to comment on."
    );
    assert_eq!(
        cx.update(|_, cx| visual.read(cx).selection().head),
        end + 1,
        "the caret is in the page's text"
    );

    // Accepted, it is in the page and shown no more.
    let comment = comments[0].id;
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COMMENTS_ACCEPT,
                CommandArgs::Comment(adoc_engine::CommentRequest::Accept {
                    id,
                    comment,
                    seen: None,
                }),
                cx,
            )
            .unwrap();
        })
    });
    settle_engine(&app, &mut cx);
    draw_visual(&visual, &mut cx);
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome textx to comment on.\n"
    );
    let shown = shown_at(start, &mut cx);
    assert_eq!(shown.text, "Some textx to comment on.");
    assert!(shown.insertions.is_empty());
}

/// A page in a workspace, so it takes comments, shown in the visual editor.
fn suggestion_workspace(
    text: &str,
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    Entity<crate::visual::VisualView>,
    adoc_engine::DocumentId,
    VisualTestContext,
) {
    init(cx);
    let directory = tempfile::tempdir().unwrap().keep();
    let root = adoc_index::normalize_path(&directory);
    let page = root.join("page.adoc");
    std::fs::write(&page, text).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.simulate_keystrokes("secondary-k w");
    settle_engine(&app, &mut cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .expect("a visual editor");
    (app, visual, id, cx)
}

/// Suggests `replacement` for `original` at `start` of the page.
fn suggest_at(
    app: &Entity<AppState>,
    id: adoc_engine::DocumentId,
    start: usize,
    original: &str,
    replacement: &str,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::COMMENTS_SUGGEST,
                CommandArgs::Comment(adoc_engine::CommentRequest::Suggest {
                    id,
                    range: SourceRange::new(start, start + original.len()),
                    original: Some(original.to_owned()),
                    replacement: replacement.to_owned(),
                    text: String::new(),
                }),
                cx,
            )
            .unwrap();
        })
    });
    settle_engine(app, cx);
}

/// Suggested changes (#763, SUGGEST 4/4): a suggestion that only adds text before its range
/// (`words` to `the words`) shows it where typed text does not go, so the caret is drawn before
/// it, and what is typed there appears beside the caret, before the suggested text.
#[gpui::test]
fn the_caret_is_drawn_where_typed_text_goes_beside_a_suggestion(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome words to comment on.\n";
    let (app, visual, id, mut cx) = suggestion_workspace(text, cx);
    let start = text.find("words").unwrap();
    suggest_at(&app, id, start, "words", "the words", &mut cx);
    draw_visual(&visual, &mut cx);
    let caret = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| visual.read(cx).caret_shown_for_test().unwrap())
    };

    place_caret(&visual, start, &mut cx);
    draw_visual(&visual, &mut cx);
    let (shown, index) = caret(&mut cx);
    assert_eq!(shown.text, "Some the words to comment on.");
    assert_eq!(shown.insertions[0].shown, 5..9);
    assert_eq!(index, 5, "the caret is drawn before `the `");

    cx.simulate_keystrokes("x");
    settle_engine(&app, &mut cx);
    draw_visual(&visual, &mut cx);
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome xwords to comment on.\n"
    );
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(
        comments[0].suggestion.as_ref().unwrap().state,
        adoc_engine::SuggestionState::Pending
    );
    let (shown, index) = caret(&mut cx);
    assert_eq!(shown.text, "Some xthe words to comment on.");
    assert_eq!(
        index, 6,
        "the caret follows the `x` typed, still before `the `"
    );
}

/// Suggested changes (#763, SUGGEST 4/4): the input method is given the page's text, never
/// what a suggestion would insert, so it can neither read nor convert it.
#[gpui::test]
fn the_input_method_never_sees_suggested_text(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    let text = "= Page\n\nSome words to comment on.\n";
    let (app, visual, id, mut cx) = suggestion_workspace(text, cx);
    let start = text.find("words").unwrap();
    let end = start + "words".len();
    suggest_at(&app, id, start, "words", "text", &mut cx);
    draw_visual(&visual, &mut cx);
    place_caret(&visual, start, &mut cx);
    cx.update(|_, cx| visual.update(cx, |visual, cx| visual.select(start, end, cx)));
    draw_visual(&visual, &mut cx);
    let (whole, selected) = cx.update(|window, cx| {
        visual.update(cx, |visual, cx| {
            let mut adjusted = None;
            (
                visual.text_for_range(0..1000, &mut adjusted, window, cx),
                visual.selected_text_range(false, window, cx),
            )
        })
    });
    assert_eq!(whole.as_deref(), Some("Some words to comment on."));
    assert_eq!(selected.unwrap().range, 5..10, "`words`, without `text`");

    // Replacing the selection as reported replaces only the page's `words`.
    cx.update(|window, cx| {
        visual.update(cx, |visual, cx| {
            visual.replace_text_in_range(Some(5..10), "terms", window, cx);
        })
    });
    settle_engine(&app, &mut cx);
    assert_eq!(
        text_of(&app, id, &mut cx),
        "= Page\n\nSome terms to comment on.\n"
    );
}

/// Suggested changes (#763, SUGGEST 4/4): a pending suggestion is marked as a suggestion, not
/// filled as a comment is; one outdated, which shows nothing to insert, keeps the comment fill.
#[gpui::test]
fn an_outdated_suggestion_keeps_the_comment_fill(cx: &mut TestAppContext) {
    let text = "= Page\n\nSome words to comment on.\n";
    let (app, visual, id, mut cx) = suggestion_workspace(text, cx);
    let start = text.find("words").unwrap();
    suggest_at(&app, id, start, "words", "terms", &mut cx);
    let marks = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = visual.read(cx);
            let shown = view.shown().cloned().unwrap();
            (view.commented(&shown, cx), view.suggested(&shown, cx).len())
        })
    };
    assert_eq!(marks(&mut cx), (Vec::new(), 1));

    // Typed inside it, it is outdated.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(start + 2, start + 2),
                    text: "x".to_owned(),
                },
                cx,
            )
            .unwrap();
        })
    });
    settle_engine(&app, &mut cx);
    let comments = cx.update(|_, cx| app.read(cx).engine.comments(id));
    assert_eq!(
        comments[0].suggestion.as_ref().unwrap().state,
        adoc_engine::SuggestionState::Outdated
    );
    assert_eq!(marks(&mut cx), (vec![comments[0].range], 0));
}

// --- selecting and copying rendered text (#794) ------------------------------------------------

/// A page shown visually beside the files given, drawn.
fn copy_workspace(
    text: &str,
    files: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    Entity<WorkspaceView>,
    Entity<crate::visual::VisualView>,
    adoc_engine::DocumentId,
    VisualTestContext,
) {
    init(cx);
    let directory = adoc_index::normalize_path(&tempfile::tempdir().unwrap().keep());
    for (name, text) in files {
        std::fs::write(directory.join(name), text).unwrap();
    }
    let page = directory.join("page.adoc");
    std::fs::write(&page, text).unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.simulate_keystrokes("secondary-k w");
    cx.run_until_parked();
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    let visual = cx
        .update(|_, cx| workspace.read(cx).visual_for_test(id).cloned())
        .unwrap();
    draw_visual(&visual, &mut cx);
    (app, workspace, visual, id, cx)
}

/// Where byte `offset` of the drawn text holding `needle` is on screen, in the visual editor.
fn drawn_point(
    visual: &Entity<crate::visual::VisualView>,
    needle: &str,
    end: bool,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    cx.update(|_, cx| visual.read(cx).drawn_point_for_test(needle, end))
        .unwrap_or_else(|| panic!("{needle:?} is not drawn"))
}

/// Drags the pointer from `from` to `to`.
fn drag_pointer(
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    cx: &mut VisualTestContext,
) {
    let button = gpui::MouseButton::Left;
    cx.simulate_event(gpui::MouseDownEvent {
        button,
        position: from,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    for position in [gpui::point((from.x + to.x) / 2., (from.y + to.y) / 2.), to] {
        cx.simulate_event(gpui::MouseMoveEvent {
            position,
            pressed_button: Some(button),
            modifiers: gpui::Modifiers::none(),
        });
    }
    cx.simulate_event(gpui::MouseUpEvent {
        button,
        position: to,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
    });
    cx.run_until_parked();
}

fn press_pointer(position: gpui::Point<gpui::Pixels>, clicks: usize, cx: &mut VisualTestContext) {
    let button = gpui::MouseButton::Left;
    cx.simulate_event(gpui::MouseDownEvent {
        button,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: clicks,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: clicks,
    });
    cx.run_until_parked();
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn set_clipboard(text: &str, cx: &mut VisualTestContext) {
    let item = gpui::ClipboardItem::new_string(text.to_owned());
    cx.update(|_, cx| cx.write_to_clipboard(item));
}

const COPY_PAGE: &str = "= Page\n\nBefore.\n\n[source,sql]\n----\ninclude::query.sql[]\n----\n\n\
                         include::part.adoc[]\n\n[source,sql]\n----\nSELECT a; -- <1>\n----\n\
                         <1> The callout text.\n\nAfter.\n";
const COPY_FILES: &[(&str, &str)] = &[
    ("query.sql", "SELECT 1;\nSELECT 2;\nSELECT 3;\n"),
    ("part.adoc", "Included words here.\n"),
];

#[gpui::test]
fn read_only_text_is_selected_by_dragging_and_copied(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    // Lines of code from an include.
    let from = drawn_point(&visual, "SELECT 2;", false, &mut cx);
    let to = drawn_point(&visual, "SELECT 3;", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("SELECT 2;\nSELECT 3;"));
    // Part of an included paragraph.
    let from = drawn_point(&visual, "words", false, &mut cx);
    let to = drawn_point(&visual, "words", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("words"));
    // A callout's text, which is the whole of it, with its number.
    let from = drawn_point(&visual, "The callout", false, &mut cx);
    let to = drawn_point(&visual, "callout text.", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("<1> The callout text."));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let mode = cx.update(|_, cx| app.read(cx).engine.editor_mode(id));
    assert_eq!(
        mode,
        adoc_engine::EditorMode::Visual,
        "a drag is not a click"
    );
    assert_eq!(text_of(&app, id, &mut cx), COPY_PAGE);
}

#[gpui::test]
fn a_drag_goes_from_editable_text_through_an_include(cx: &mut TestAppContext) {
    let (_, _, visual, _, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let from = drawn_point(&visual, "fore.", false, &mut cx);
    let to = drawn_point(&visual, "Included", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    assert!(cx.update(|_, cx| visual.read(cx).reading().is_some()));
    cx.simulate_keystrokes("secondary-c");
    let copied = "fore.\n\nSELECT 1;\nSELECT 2;\nSELECT 3;\n\nIncluded";
    assert_eq!(clipboard(&mut cx).as_deref(), Some(copied));
    // The other way round.
    drag_pointer(to, from, &mut cx);
    set_clipboard("", &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some(copied));
    // Back into editable text, it is an ordinary selection again.
    let to = drawn_point(&visual, "Before.", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    assert!(cx.update(|_, cx| visual.read(cx).reading().is_none()));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("fore."));
}

#[gpui::test]
fn an_edit_of_a_selection_in_read_only_text_is_refused(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let from = drawn_point(&visual, "fore.", false, &mut cx);
    let to = drawn_point(&visual, "SELECT 2;", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    set_clipboard("kept", &mut cx);
    let notifications = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };
    let before = notifications(&mut cx);
    for keys in [
        "secondary-x",
        "backspace",
        "delete",
        "secondary-v",
        "enter",
        "secondary-b",
    ] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }
    cx.simulate_input("typed");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), COPY_PAGE, "refused");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("kept"));
    assert_eq!(notifications(&mut cx), before + 1, "said once");
    assert!(
        cx.update(|_, cx| visual.read(cx).reading().is_some()),
        "still selected"
    );
}

#[gpui::test]
fn clicks_on_read_only_text_select_words_or_show_its_source(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let at = drawn_point(&visual, "words", false, &mut cx);
    let at = gpui::point(at.x + px(3.), at.y);
    press_pointer(at, 1, &mut cx);
    press_pointer(at, 2, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("words"));
    press_pointer(at, 3, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("Included words here."));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let mode = |cx: &mut VisualTestContext| cx.update(|_, cx| app.read(cx).engine.editor_mode(id));
    assert_eq!(mode(&mut cx), adoc_engine::EditorMode::Visual);
    // One click alone shows its source.
    press_pointer(at, 1, &mut cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(mode(&mut cx), adoc_engine::EditorMode::Split);
}

#[gpui::test]
fn select_all_copies_the_whole_page(cx: &mut TestAppContext) {
    // Longer than the window, ending in an include.
    let mut text = String::from("= Page\n");
    for number in 1..=120 {
        text.push_str(&format!("\nParagraph {number}.\n"));
    }
    text.push_str("\ninclude::part.adoc[]\n");
    let (app, _, visual, id, mut cx) = copy_workspace(&text, COPY_FILES, cx);
    place_caret(&visual, text.find("Paragraph 1.").unwrap(), &mut cx);
    cx.simulate_keystrokes("secondary-a secondary-c");
    let copied = clipboard(&mut cx).unwrap();
    assert!(copied.starts_with("Page\n\nParagraph 1.\n\n"), "{copied}");
    assert!(copied.contains("\n\nParagraph 60.\n\n"), "{copied}");
    assert!(
        copied.ends_with("Paragraph 120.\n\nIncluded words here."),
        "{copied}"
    );
    assert_eq!(text_of(&app, id, &mut cx), text);
    assert!(!cx.update(|_, cx| app.read(cx).engine.document(id).unwrap().dirty));
}

#[gpui::test]
fn shift_and_the_arrow_keys_extend_into_read_only_text(cx: &mut TestAppContext) {
    let (_, _, visual, _, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let end = COPY_PAGE.find("Before.").unwrap() + "Before".len();
    place_caret(&visual, end, &mut cx);
    // The full stop, into the code, and its first two letters.
    cx.simulate_keystrokes("shift-right shift-right shift-right shift-right secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some(".\n\nSE"));
    cx.simulate_keystrokes("shift-end secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some(".\n\nSELECT 1;"));
    cx.simulate_keystrokes("shift-down secondary-c");
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some(".\n\nSELECT 1;\nSELECT 2;")
    );
    cx.simulate_keystrokes("shift-up shift-home shift-left secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("."));
    assert!(cx.update(|_, cx| visual.read(cx).reading().is_none()));
}

#[gpui::test]
fn the_copy_button_copies_code_without_its_callouts(cx: &mut TestAppContext) {
    let (app, _, _, id, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    click_selector("copy-code-3", gpui::MouseButton::Left, &mut cx);
    assert_eq!(clipboard(&mut cx).as_deref(), Some("SELECT a;"));
    click_selector("copy-code-1", gpui::MouseButton::Left, &mut cx);
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some("SELECT 1;\nSELECT 2;\nSELECT 3;")
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let mode = cx.update(|_, cx| app.read(cx).engine.editor_mode(id));
    assert_eq!(
        mode,
        adoc_engine::EditorMode::Visual,
        "not a click on the block"
    );
}

#[gpui::test]
fn the_copy_as_actions_copy_the_selection(cx: &mut TestAppContext) {
    let (_, _, visual, _, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let from = drawn_point(&visual, "Before.", false, &mut cx);
    let to = drawn_point(&visual, "here.", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.dispatch_action(crate::copying::CopyAsMarkdown);
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some("Before.\n\n```sql\nSELECT 1;\nSELECT 2;\nSELECT 3;\n```\n\nIncluded words here.")
    );
    cx.dispatch_action(crate::copying::CopyAsAsciiDoc);
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some(
            "Before.\n\n[source,sql]\n----\nSELECT 1;\nSELECT 2;\nSELECT 3;\n----\n\n\
             Included words here."
        )
    );
}

#[gpui::test]
fn formatted_text_is_html_with_plain_text_beside_it(cx: &mut TestAppContext) {
    let (_, _, visual, _, mut cx) = copy_workspace("Some *bold* words.\n\n* one\n* two\n", &[], cx);
    let from = drawn_point(&visual, "Some", false, &mut cx);
    let to = drawn_point(&visual, "two", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.dispatch_action(crate::copying::CopyAsFormatted);
    let written = crate::rich_clipboard::WRITTEN.with(|written| written.borrow_mut().take());
    assert_eq!(
        written,
        Some((
            "<p>Some <strong>bold</strong> words.</p><ul><li>one</li><li>two</li></ul>".to_owned(),
            "Some bold words.\n\n* one\n* two".to_owned()
        ))
    );
}

#[gpui::test]
fn copy_puts_plain_text_alone_on_the_clipboard(cx: &mut TestAppContext) {
    let text = "Some *bold* words.\n\n* one\n* two\n";
    let expected = "Some bold words.\n\n* one\n* two";
    // Nothing is written as HTML, and the clipboard holds one piece of text.
    let alone = |cx: &mut VisualTestContext| {
        let html = crate::rich_clipboard::WRITTEN.with(|written| written.borrow_mut().take());
        assert_eq!(html, None);
        let item = cx
            .update(|_, cx| cx.read_from_clipboard())
            .expect("something copied");
        match item.entries() {
            [gpui::ClipboardEntry::String(text)] => assert_eq!(text.text(), expected),
            other => panic!("{other:?}"),
        }
        set_clipboard("", cx);
    };
    crate::rich_clipboard::WRITTEN.with(|written| written.borrow_mut().take());
    {
        let (_, _, visual, _, mut cx) = copy_workspace(text, &[], cx);
        let from = drawn_point(&visual, "Some", false, &mut cx);
        let to = drawn_point(&visual, "two", true, &mut cx);
        drag_pointer(from, to, &mut cx);
        cx.simulate_keystrokes("secondary-c");
        alone(&mut cx);
        cx.dispatch_action(crate::copying::CopyAsPlain);
        alone(&mut cx);
    }
    let (_, preview, _, mut cx) = copy_preview(text, &[], cx);
    let from = preview_point(&preview, "Some", false, &mut cx);
    let to = preview_point(&preview, "two", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    alone(&mut cx);
}

#[gpui::test]
fn right_click_offers_the_copy_commands_everywhere(cx: &mut TestAppContext) {
    let (_, _, visual, _, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let from = drawn_point(&visual, "Included", false, &mut cx);
    let to = drawn_point(&visual, "words", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: from,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| visual.read(cx).menu_open_for_test()));
    assert!(
        cx.update(|_, cx| visual.read(cx).reading().is_some()),
        "the selection stays"
    );
    // Cut is disabled, so the first item chosen is Copy.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(clipboard(&mut cx).as_deref(), Some("Included words"));
    assert!(!cx.update(|_, cx| visual.read(cx).menu_open_for_test()));
}

#[gpui::test]
fn a_selection_is_let_go_when_its_read_only_text_changes(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) = copy_workspace(COPY_PAGE, COPY_FILES, cx);
    let from = drawn_point(&visual, "callout", false, &mut cx);
    let to = drawn_point(&visual, "callout", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    let change = |needle: &str, text: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                let at = app
                    .engine
                    .document(id)
                    .unwrap()
                    .text_string()
                    .find(needle)
                    .unwrap();
                app.invoke(
                    ids::EDIT_REPLACE_RANGE,
                    CommandArgs::Text {
                        id,
                        range: SourceRange::new(at, at + needle.len()),
                        text: text.to_owned(),
                    },
                    cx,
                )
                .unwrap();
                app.engine.refresh_visual(id);
                app.drain(cx);
            });
        });
        cx.run_until_parked();
    };
    // A change elsewhere leaves it.
    change("After.", "Afterwards.", &mut cx);
    assert!(cx.update(|_, cx| visual.read(cx).reading().is_some()));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("callout"));
    // A change to the text it is in lets it go.
    change("The callout", "Another", &mut cx);
    assert!(cx.update(|_, cx| visual.read(cx).reading().is_none()));
}

/// A press of the right button at `position`.
fn right_click(position: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();
}

#[gpui::test]
fn right_click_on_editable_text_offers_the_editing_commands(cx: &mut TestAppContext) {
    let (app, _, visual, id, mut cx) = copy_workspace("One two three.\n", &[], cx);
    let from = drawn_point(&visual, "two ", false, &mut cx);
    let to = drawn_point(&visual, "two ", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    right_click(from, &mut cx);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(clipboard(&mut cx).as_deref(), Some("two "), "Cut");
    assert_eq!(text_of(&app, id, &mut cx), "One three.\n");
    // With nothing selected, the caret goes where the click was, and Paste is the first item.
    let at = drawn_point(&visual, "One ", true, &mut cx);
    right_click(at, &mut cx);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(text_of(&app, id, &mut cx), "One two three.\n");
}

/// The preview of a page, docked, and drawn.
fn copy_preview(
    text: &str,
    files: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> (
    Entity<AppState>,
    Entity<crate::preview::PreviewView>,
    adoc_engine::DocumentId,
    VisualTestContext,
) {
    init(cx);
    let directory = adoc_index::normalize_path(&tempfile::tempdir().unwrap().keep());
    for (name, text) in files {
        std::fs::write(directory.join(name), text).unwrap();
    }
    let page = directory.join("page.adoc");
    std::fs::write(&page, text).unwrap();
    let app = app_with(Engine::new(Settings::default().with_git_opt_in()), cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page], cx);
    let id = cx.update(|_, cx| app.read(cx).engine.active().unwrap());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.invoke(ids::VIEW_TOGGLE_PREVIEW, CommandArgs::None, cx)
        })
        .unwrap();
    });
    let preview = cx.update(|_, cx| workspace.read(cx).preview().clone());
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| preview.read(cx).shown().is_some())
    }));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    (app, preview, id, cx)
}

fn preview_point(
    preview: &Entity<crate::preview::PreviewView>,
    needle: &str,
    end: bool,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    cx.update(|_, cx| preview.update(cx, |preview, _| preview.drawn_point_for_test(needle, end)))
        .unwrap_or_else(|| panic!("{needle:?} is not drawn"))
}

#[gpui::test]
fn the_preview_s_text_is_selected_and_copied(cx: &mut TestAppContext) {
    let (app, preview, id, mut cx) = copy_preview(COPY_PAGE, COPY_FILES, cx);
    let caret = cx.update(|_, cx| app.read(cx).engine.active());
    let from = preview_point(&preview, "fore.", false, &mut cx);
    let to = preview_point(&preview, "SELECT 2;", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some("fore.\n\nSELECT 1;\nSELECT 2;")
    );
    cx.dispatch_action(crate::copying::CopyAsMarkdown);
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some("fore.\n\n```sql\nSELECT 1;\nSELECT 2;\n```")
    );
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some(
            "Page\n\nBefore.\n\nSELECT 1;\nSELECT 2;\nSELECT 3;\n\nIncluded words here.\n\n\
             SELECT a; <1>\n\n<1> The callout text.\n\nAfter."
        )
    );
    // Shift and a click extend it, and a double click takes a word.
    let at = preview_point(&preview, "words", false, &mut cx);
    let at = gpui::point(at.x + px(3.), at.y);
    press_pointer(at, 1, &mut cx);
    press_pointer(at, 2, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("words"));
    // Right click, then Copy.
    set_clipboard("", &mut cx);
    let at = preview_point(&preview, "words", false, &mut cx);
    right_click(at, &mut cx);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(clipboard(&mut cx).as_deref(), Some("words"));
    // Nothing was edited or opened.
    assert_eq!(cx.update(|_, cx| app.read(cx).engine.active()), caret);
    assert_eq!(text_of(&app, id, &mut cx), COPY_PAGE);
}

#[gpui::test]
fn the_preview_s_copy_button_copies_code_without_its_callouts(cx: &mut TestAppContext) {
    let page = "= Page\n\n[source,sql]\n----\nSELECT a; -- <1>\n----\n<1> Here.\n\n\
                [source,sql]\n----\ninclude::marked.sql[]\n----\n<1> There.\n\n\
                [source,xml]\n----\n<a/> <!--1-->\n----\n<1> Everywhere.\n";
    let files = &[("marked.sql", "SELECT 1; -- <1>\n  SELECT 2;\n")];
    let (app, preview, id, mut cx) = copy_preview(page, files, cx);
    let code: Vec<String> = cx.update(|_, cx| {
        let shown = preview.read(cx).shown().cloned().unwrap();
        (0..shown.view.blocks.len())
            .filter(|index| {
                let kind = &shown.view.blocks[*index].kind;
                matches!(kind, adoc_render::ViewKind::Code { .. })
            })
            .map(|index| format!("copy-code-{index}"))
            .collect()
    });
    assert_eq!(code.len(), 3);
    for (selector, expected) in
        code.into_iter()
            .zip(["SELECT a;", "SELECT 1;\n  SELECT 2;", "<a/>"])
    {
        set_clipboard("", &mut cx);
        click_drawn(selector, &mut cx);
        assert_eq!(clipboard(&mut cx).as_deref(), Some(expected));
        set_clipboard("", &mut cx);
    }
    assert_eq!(text_of(&app, id, &mut cx), page);
}

#[gpui::test]
fn a_typeset_formula_is_copied_as_its_source(cx: &mut TestAppContext) {
    let text = "Above.\n\n[stem]\n++++\nsqrt(4) = 2\n++++\n\nBelow.\n";
    let expected = "Above.\n\nsqrt(4) = 2\n\nBelow.";
    let typeset = |view: &adoc_render::ViewTree| {
        view.blocks.iter().any(|block| {
            matches!(
                &block.kind,
                adoc_render::ViewKind::Stem {
                    rendered: adoc_render::DiagramView::Svg(_),
                    ..
                }
            )
        })
    };
    {
        let (app, _, visual, _, mut cx) = copy_workspace(text, &[], cx);
        assert!(drain_until(&app, &mut cx, |cx| {
            cx.update(|_, cx| {
                visual
                    .read(cx)
                    .shown()
                    .is_some_and(|shown| typeset(&shown.view))
            })
        }));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let from = drawn_point(&visual, "Above.", false, &mut cx);
        let to = drawn_point(&visual, "Below.", true, &mut cx);
        drag_pointer(from, to, &mut cx);
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(clipboard(&mut cx).as_deref(), Some(expected));
        set_clipboard("", &mut cx);
    }
    let (app, preview, _, mut cx) = copy_preview(text, &[], cx);
    assert!(drain_until(&app, &mut cx, |cx| {
        cx.update(|_, cx| {
            preview
                .read(cx)
                .shown()
                .is_some_and(|shown| typeset(&shown.view))
        })
    }));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let from = preview_point(&preview, "Above.", false, &mut cx);
    let to = preview_point(&preview, "Below.", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some(expected));
}

#[gpui::test]
fn a_drag_over_a_link_in_the_preview_does_not_follow_it(cx: &mut TestAppContext) {
    let (app, preview, _, mut cx) = copy_preview(
        "See xref:part.adoc[the other page] now.\n",
        &[("part.adoc", "= Part\n")],
        cx,
    );
    let active = cx.update(|_, cx| app.read(cx).engine.active());
    let from = preview_point(&preview, "the other", false, &mut cx);
    let to = preview_point(&preview, "the other", true, &mut cx);
    drag_pointer(from, to, &mut cx);
    assert_eq!(cx.update(|_, cx| app.read(cx).engine.active()), active);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("the other"));
    // A click does.
    press_pointer(from, 1, &mut cx);
    assert_ne!(cx.update(|_, cx| app.read(cx).engine.active()), active);
}

#[gpui::test]
fn copy_as_says_when_nothing_is_selected(cx: &mut TestAppContext) {
    let (_, workspace, visual, _, mut cx) = copy_workspace("Some words.\n", &[], cx);
    let notifications = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };
    set_clipboard("kept", &mut cx);
    let before = notifications(&mut cx);
    place_caret(&visual, 2, &mut cx);
    cx.dispatch_action(crate::copying::CopyAsMarkdown);
    assert_eq!(notifications(&mut cx), before + 1);
    // In the source editor, whose text Copy copies as it is.
    cx.simulate_keystrokes("secondary-k s");
    cx.run_until_parked();
    cx.update(|window, cx| {
        let focus = workspace.read(cx).active_editor_for_test().unwrap().clone();
        let focus = gpui::Focusable::focus_handle(focus.read(cx), cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    cx.dispatch_action(crate::copying::CopyAsMarkdown);
    assert_eq!(notifications(&mut cx), before + 2);
    assert_eq!(clipboard(&mut cx).as_deref(), Some("kept"));
}

#[gpui::test]
fn an_empty_cell_neither_stops_a_selection_nor_a_copy(cx: &mut TestAppContext) {
    let text = "One.\n\n|===\n|a |\n\n| |d\n|===\n\nTwo.\n";
    let (_, _, visual, _, mut cx) = copy_workspace(text, &[], cx);
    // The empty cell beside `a`.
    let empty = cx.update(|_, cx| {
        let shown = visual.read(cx).shown().cloned().unwrap();
        let found = shown
            .model
            .text_blocks()
            .find(|(_, _, text)| text.display.is_empty())
            .map(|(_, _, text)| text.range.start);
        found.expect("an empty cell")
    });
    place_caret(&visual, empty, &mut cx);
    cx.simulate_keystrokes("shift-right secondary-c");
    let after = cx.update(|_, cx| visual.read(cx).has_selection());
    assert!(after, "the selection leaves the cell");
    // Through the next empty cell, to the text after it.
    cx.simulate_keystrokes("shift-right shift-right secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("d"));
    // A selection that starts in it.
    select_in_visual(&visual, empty, text.find("Two.").unwrap() + 3, &mut cx);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("d\n\nTwo"));
}

const EVERY_KIND: &str =
    "= Page\n:toc: macro\n\ntoc::[]\n\n== Section\n\n.Block title\nParagraph.\n\n\
                [source,sql]\n----\nSELECT a; -- <1>\n----\n<1> Callout.\n\n\
                [source,sql]\n----\ninclude::query.sql[]\n----\n\ninclude::part.adoc[]\n\n\
                [source,subs=attributes]\n----\nsubs {doctitle}\n----\n\n\
                [source]\nundelimited\n\n```sql\nSELECT fenced;\n```\n\n\
                ....\nliteral\n....\n\n indented\n\n\
                [verse,Poet,Work]\n____\nVerse.\n____\n\n[quote,Someone,Somewhere]\n____\nQuoted.\n____\n\n\
                NOTE: Noted.\n\n====\nExample.\n====\n\n****\nSidebar.\n****\n\n\
                . one\n. two\n\n* [x] done\n\nterm:: description\n\n\
                |===\n|cell |other\n|===\n\n[cols=\"1,1a\"]\n|===\n|plain\n|* inside\n|===\n\n\
                ,===\ng,h\n,===\n\n++++\n<b>raw</b>\n++++\n\n\
                [latexmath]\n++++\n\\notacommand{x}\n++++\n\n\
                [subs=none]\nSome *stars*.\n\n[discrete]\n=== Discrete\n";

/// Every text the page shows, whatever kind of block it is in, can be found by the pointer, in
/// both the visual editor and the preview.
#[gpui::test]
fn every_kind_of_text_can_be_selected(cx: &mut TestAppContext) {
    let (_, _, visual, _, mut cx) = copy_workspace(EVERY_KIND, COPY_FILES, cx);
    let texts = cx.update(|_, cx| visual.read(cx).texts_for_test());
    assert!(texts.len() > 36, "{}", texts.len());
    assert!(texts.iter().any(|leaf| leaf.text == "\\notacommand{x}"));
    for (leaf, text) in texts.iter().enumerate() {
        let shown = cx.update(|window, cx| {
            visual.update(cx, |visual, cx| visual.reveal_leaf_for_test(leaf, cx));
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            visual.read(cx).leaf_drawn_for_test(leaf)
        });
        assert!(shown, "{text:?} in the visual editor");
    }
}

#[gpui::test]
fn every_kind_of_text_can_be_selected_in_the_preview(cx: &mut TestAppContext) {
    let (_, preview, _, mut cx) = copy_preview(EVERY_KIND, COPY_FILES, cx);
    let texts = cx.update(|_, cx| preview.update(cx, |preview, _| preview.texts_for_test()));
    let count = texts.len();
    assert!(count > 36, "{count}");
    assert!(texts.iter().any(|leaf| leaf.text == "\\notacommand{x}"));
    for leaf in 0..count {
        let missing = cx.update(|window, cx| {
            preview.update(cx, |preview, cx| preview.reveal_leaf_for_test(leaf, cx));
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            preview.update(cx, |preview, _| {
                let text = preview.texts_for_test()[leaf].clone();
                (!preview.leaf_drawn_for_test(leaf)).then_some(text)
            })
        });
        assert!(missing.is_none(), "{missing:?} in the preview");
    }
}

// --- custom key bindings (#79) ----------------------------------------------------------------

/// A workspace window on `page.adoc`, holding `= A Page`, whose user settings file holds
/// `settings`.
struct Rebound {
    _config: tempfile::TempDir,
    user: PathBuf,
    page: PathBuf,
    app: Entity<AppState>,
    workspace: Entity<WorkspaceView>,
    cx: VisualTestContext,
}

fn rebound(settings: &str, cx: &mut TestAppContext) -> Rebound {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    let user = config.path().join("adocfoundry.toml");
    std::fs::write(&user, settings).unwrap();
    let page = config.path().join("page.adoc");
    std::fs::write(&page, "= A Page\n").unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    let (workspace, cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    Rebound {
        _config: config,
        user,
        page,
        app,
        workspace,
        cx,
    }
}

impl Rebound {
    fn settings(&mut self, text: &str) {
        std::fs::write(&self.user, text).unwrap();
        self.app.update(&mut self.cx, |app, cx| {
            app.invoke(ids::SETTINGS_RELOAD, CommandArgs::None, cx)
                .unwrap();
        });
        self.cx.run_until_parked();
    }

    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn dirty(&mut self) -> bool {
        self.cx.update(|_, cx| {
            let engine = &self.app.read(cx).engine;
            engine.document(engine.active().unwrap()).unwrap().dirty
        })
    }

    fn type_x(&mut self) {
        self.cx.simulate_input("x");
        self.cx.run_until_parked();
        assert!(self.dirty());
    }

    fn text(&mut self) -> String {
        document_text(&self.app, &mut self.cx)
    }

    fn bindings(&mut self) -> usize {
        self.cx
            .update(|_, cx| cx.key_bindings().borrow().bindings().count())
    }
}

/// Saving the settings file rebinds a command with no restart, and taking the line out again
/// gives it its own key back.
#[gpui::test]
fn a_command_is_rebound_without_a_restart(cx: &mut TestAppContext) {
    let mut setup = rebound("", cx);
    let bindings = setup.bindings();
    setup.type_x();
    setup.settings("[keymap]\n\"document.save\" = \"cmd-j\"\n");
    setup.press("secondary-s");
    assert!(setup.dirty(), "Save no longer has its own key");
    setup.press("secondary-j");
    assert!(!setup.dirty(), "Save has its new one");

    setup.settings("");
    setup.type_x();
    setup.press("secondary-j");
    assert!(setup.dirty());
    setup.press("secondary-s");
    assert!(!setup.dirty());
    assert_eq!(setup.bindings(), bindings, "nothing is left behind");
}

/// The same from the app's start, saving the file itself in a tab.
#[gpui::test]
fn saving_the_settings_file_in_a_tab_rebinds(cx: &mut TestAppContext) {
    let mut setup = rebound("[keymap]\n\"document.save\" = \"cmd-j\"\n", cx);
    setup.type_x();
    setup.press("secondary-j");
    assert!(!setup.dirty());
    let user = setup.user.clone();
    open_path(
        &setup.workspace,
        &user,
        adoc_engine::OpenDisposition::Persistent,
        &mut setup.cx,
    );
    let end = setup.text().len();
    setup.app.update(&mut setup.cx, |app, cx| {
        let id = app.engine.active().unwrap();
        let args = CommandArgs::Text {
            id,
            range: adoc_core::SourceRange::new(0, end),
            text: "[keymap]\n\"document.save\" = \"cmd-alt-j\"\n".to_owned(),
        };
        app.invoke(ids::EDIT_REPLACE_RANGE, args, cx).unwrap();
        app.invoke(ids::DOCUMENT_SAVE, CommandArgs::Document(id), cx)
            .unwrap();
    });
    setup.cx.run_until_parked();
    let page = setup.page.clone();
    open_path(
        &setup.workspace,
        &page,
        adoc_engine::OpenDisposition::Persistent,
        &mut setup.cx,
    );
    setup.type_x();
    setup.press("secondary-j");
    assert!(setup.dirty());
    setup.press("secondary-alt-j");
    assert!(!setup.dirty());
}

/// The editor widget has an undo of its own on Cmd-Z, with a history of its own: it must not
/// come back when the engine's Undo moves to other keys.
#[gpui::test]
fn moving_undo_does_not_bring_back_the_widgets_own(cx: &mut TestAppContext) {
    let mut setup = rebound("[keymap]\n\"edit.undo\" = \"cmd-j\"\n", cx);
    setup.type_x();
    let typed = setup.text();
    setup.press("secondary-z");
    assert_eq!(setup.text(), typed);
    setup.press("secondary-j");
    assert_eq!(setup.text(), "= A Page\n");
    // And in the visual editor.
    setup.press("secondary-k w");
    setup.type_x();
    let typed = setup.text();
    setup.press("secondary-z");
    assert_eq!(setup.text(), typed);
    setup.press("secondary-j");
    assert_eq!(setup.text(), "= A Page\n");
}

/// Another command given Cmd-Z has it, in the editor too.
#[gpui::test]
fn a_key_taken_from_the_editor_runs_the_command_it_is_given_to(cx: &mut TestAppContext) {
    // Cmd-Z is the engine's Undo, Cmd-F the widget's find.
    for key in ["z", "f"] {
        let mut setup = rebound(
            &format!("[keymap]\n\"document.save\" = \"cmd-{key}\"\n"),
            cx,
        );
        setup.type_x();
        let typed = setup.text();
        setup.press(&format!("secondary-{key}"));
        assert!(!setup.dirty(), "cmd-{key}");
        assert_eq!(setup.text(), typed);
    }
}

/// A command with no key of its own can be given one, in either editor.
#[gpui::test]
fn a_command_without_a_key_is_given_one(cx: &mut TestAppContext) {
    let mut setup = rebound("[keymap]\n\"edit.copy_plain\" = \"cmd-alt-c\"\n", cx);
    setup.press("secondary-k w");
    setup.press("secondary-a");
    setup.press("secondary-alt-c");
    assert_eq!(clipboard(&mut setup.cx).as_deref(), Some("A Page"));
}

#[gpui::test]
fn the_palette_shows_the_keys_commands_have(cx: &mut TestAppContext) {
    let mut setup = rebound("[keymap]\n\"document.save\" = \"cmd-k j\"\n", cx);
    let mut shown = |query: &str, selector: &'static str| {
        setup.press("secondary-shift-p");
        setup.cx.simulate_input(query);
        setup.cx.run_until_parked();
        setup.cx.update(|window, cx| window.draw(cx).clear(cx));
        let shown = setup.cx.debug_bounds(selector).is_some();
        setup.press("escape");
        shown
    };
    assert!(shown("document.save", "palette-keys-document.save-cmd-k j"));
    assert!(!shown("document.save", "palette-keys-document.save-cmd-s"));
    assert!(shown("document.close", "palette-keys-document.close-cmd-w"));
}

/// What a keymap cannot do is said, once for each.
#[gpui::test]
fn a_keymaps_problems_are_shown(cx: &mut TestAppContext) {
    let mut setup = rebound(
        "[keymap]\n\"no.such\" = \"cmd-j\"\n\"edit.insert_text\" = \"cmd-alt-j\"\n\
         \"document.save\" = \"hyper-s\"\n",
        cx,
    );
    let problems = setup
        .cx
        .update(|_, cx| crate::editor::bindings::settings_warnings(&setup.app.read(cx).engine));
    for name in ["no.such", "edit.insert_text", "document.save"] {
        assert_eq!(
            problems
                .iter()
                .filter(|problem| problem.contains(&format!("`keymap.{name}`")))
                .count(),
            1,
            "{name}: {problems:?}"
        );
    }
    assert_eq!(problems.len(), 3);
}

/// The window opens, and says so, when the settings file has something it cannot follow.
#[gpui::test]
fn a_settings_warning_at_startup_is_shown(cx: &mut TestAppContext) {
    init(cx);
    let config = tempfile::tempdir().unwrap();
    std::fs::write(
        config.path().join("adocfoundry.toml"),
        "[editor]\nno_such = 1\n",
    )
    .unwrap();
    let app = app_with(Engine::new(settings_in(config.path())), cx);
    cx.update(|cx| crate::app::open_main_window(app.clone(), None, Vec::new(), cx));
    cx.run_until_parked();
    let window = app.read_with(cx, |app, _| app.main.as_ref().unwrap().0);
    let shown = cx
        .update_window(window, |_, window, cx| {
            gpui_component::WindowExt::notifications(window, cx).len()
        })
        .unwrap();
    assert_eq!(shown, 1);
}

// --- the settings window (#80) ----------------------------------------------------------------

/// A workspace window and the settings window its Open Settings opened.
struct SettingsWindow {
    setup: Rebound,
    cx: VisualTestContext,
}

fn settings_window(settings: &str, cx: &mut TestAppContext) -> SettingsWindow {
    let mut setup = rebound(settings, cx);
    setup.press("secondary-,");
    let handle = setup
        .workspace
        .read_with(&setup.cx, |workspace, _| {
            workspace.settings_window_for_test()
        })
        .expect("Open Settings opens the window");
    let mut cx = VisualTestContext::from_window(handle.into(), cx);
    cx.simulate_resize(size(px(1000.), px(1400.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    SettingsWindow { setup, cx }
}

impl SettingsWindow {
    fn click(&mut self, selector: &'static str) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        // At its left: a number's buttons are at either end, its text in the middle.
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        let at = bounds.center();
        self.cx.simulate_click(at, gpui::Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Replaces what the field `selector` holds with `text`.
    fn type_in(&mut self, selector: &'static str, text: &str) {
        self.click(selector);
        self.cx.simulate_keystrokes("secondary-a");
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn pause(&mut self) {
        self.cx
            .executor()
            .advance_clock(crate::settings_view::COMMIT_DELAY * 2);
        self.cx.run_until_parked();
    }

    fn file(&self) -> String {
        std::fs::read_to_string(&self.setup.user).unwrap()
    }

    fn engine_font_size(&mut self) -> u32 {
        let app = self.setup.app.clone();
        self.cx
            .update(|_, cx| app.read(cx).engine.settings().editor.font_size)
    }

    fn editor_size(&mut self) -> u32 {
        let app = self.setup.app.clone();
        self.cx
            .update(|_, cx| crate::fonts::source(app.read(cx).engine.settings(), cx).1)
    }
}

/// Changing the font size in the window updates the editor at once and the change is in the file,
/// its comments kept.
#[gpui::test]
fn changing_the_font_size_in_the_settings_window_changes_the_editor(cx: &mut TestAppContext) {
    let mut window = settings_window("# mine\n[editor]\nfont_size = 13 # points\n", cx);
    assert_eq!(window.editor_size(), 13);
    window.type_in("setting-editor.font_size", "20");
    assert_eq!(window.engine_font_size(), 13, "not at each keystroke");
    window.pause();
    assert_eq!(window.editor_size(), 20);
    assert_eq!(window.file(), "# mine\n[editor]\nfont_size = 20 # points\n");
}

#[gpui::test]
fn enter_saves_what_a_settings_field_holds(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    window.type_in("setting-editor.tab_width", "4");
    window.cx.simulate_keystrokes("enter");
    window.cx.run_until_parked();
    assert_eq!(window.file(), "[editor]\ntab_width = 4\n");
}

/// A number out of range, or no number, is not saved.
#[gpui::test]
fn a_settings_field_saves_only_what_it_may_be(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    for text in ["0", "x", "99", "2.5"] {
        window.type_in("setting-editor.tab_width", text);
        window.pause();
        assert_eq!(window.file(), "", "{text}");
    }
    // Leaving the field shows what holds, and a number it may be is still taken.
    window.type_in("setting-editor.tab_width", "x");
    window.click("setting-editor.font_size");
    window.pause();
    assert_eq!(window.file(), "");
    window.type_in("setting-editor.tab_width", "8");
    window.pause();
    assert_eq!(window.file(), "[editor]\ntab_width = 8\n");
}

#[gpui::test]
fn a_settings_switch_and_a_choice_are_saved_at_once(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    window.click("setting-editor.soft_wrap");
    assert_eq!(window.file(), "[editor]\nsoft_wrap = false\n");
    window.click("setting-editor.auto_save");
    window.cx.simulate_keystrokes("down down down enter");
    window.cx.run_until_parked();
    assert_eq!(
        window.file(),
        "[editor]\nsoft_wrap = false\nauto_save = \"after_delay\"\n"
    );
}

/// A setting of the user's goes back to its default, alone, with its own button; one that is at
/// its default, and a page as a whole, have none.
#[gpui::test]
fn a_setting_is_reset_on_its_own(cx: &mut TestAppContext) {
    let mut window = settings_window("[editor]\nfont_size = 30\n# wide\ntab_width = 8\n", cx);
    window.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(window.cx.debug_bounds("reset-editor.soft_wrap").is_none());
    window.click("reset-editor.font_size");
    assert_eq!(window.file(), "[editor]\n# wide\ntab_width = 8\n");
    assert_eq!(window.engine_font_size(), 13);
    window.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(window.cx.debug_bounds("reset-editor.font_size").is_none());
}

/// The window follows the file.
#[gpui::test]
fn the_settings_window_shows_a_change_made_in_the_file(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    window.setup.settings("[editor]\nfont_size = 30\n");
    window.click("setting-editor.font_size");
    window.cx.simulate_keystrokes("up");
    window.pause();
    assert_eq!(window.file(), "[editor]\nfont_size = 31\n");
}

/// What the workspace's file gives is shown and not changed.
#[gpui::test]
fn a_setting_the_workspace_gives_cannot_be_changed_in_the_window(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join(".adocfoundry.toml"),
        "[editor]\nsoft_wrap = false\n",
    )
    .unwrap();
    let app = window.setup.app.clone();
    app.update(&mut window.cx, |app, cx| {
        let path = folder.path().to_path_buf();
        app.invoke(ids::WORKSPACE_OPEN_FOLDER, CommandArgs::Path(path), cx)
            .unwrap();
    });
    window.cx.run_until_parked();
    window.click("setting-editor.soft_wrap");
    assert_eq!(window.file(), "");
    window.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        window.cx.debug_bounds("settings-problem").is_none(),
        "the switch takes no click"
    );
    // Others can be.
    window.click("setting-editor.preview_tabs");
    assert_eq!(window.file(), "[editor]\npreview_tabs = false\n");
}

/// A change that cannot be saved says why, and the window shows what still holds.
#[gpui::test]
fn the_settings_window_says_why_a_change_was_not_saved(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    std::fs::write(&window.setup.user, "[editor\n").unwrap();
    assert!(window.cx.debug_bounds("settings-problem").is_none());
    window.click("setting-editor.soft_wrap");
    window.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(window.cx.debug_bounds("settings-problem").is_some());
    assert_eq!(window.file(), "[editor\n");
}

/// What was typed last is saved though the window closes before the pause.
#[gpui::test]
fn closing_the_settings_window_saves_what_was_typed(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    window.type_in("setting-editor.font_size", "21");
    assert_eq!(window.file(), "");
    assert!(window.cx.simulate_close());
    assert_eq!(window.file(), "[editor]\nfont_size = 21\n");
}

/// Open Settings brings the window it opened to the front; Open File opens the file itself.
#[gpui::test]
fn there_is_one_settings_window_and_it_opens_the_file(cx: &mut TestAppContext) {
    let mut window = settings_window("", cx);
    let windows = window.cx.update(|_, cx| cx.windows().len());
    window.setup.press("secondary-,");
    assert_eq!(window.cx.update(|_, cx| cx.windows().len()), windows);
    let workspace = window.setup.workspace.downgrade();
    let handle = window.setup.cx.update(|window, _| window.window_handle());
    let app = window.setup.app.clone();
    app.update(&mut window.cx, |app, _| {
        app.main = Some((handle, workspace))
    });
    window.click("open-settings-file");
    assert_eq!(
        active_path(&app, &mut window.setup.cx),
        Some(window.setup.user.clone())
    );
}

/// What the settings file has wrong is said once, not again at each change in the window, and
/// once more if it is put right and comes back.
#[gpui::test]
fn a_settings_warning_is_said_once(cx: &mut TestAppContext) {
    let wrong = "[keymap]\n\"no.such\" = \"cmd-j\"\n";
    let mut window = settings_window(wrong, cx);
    let said = |window: &mut SettingsWindow| {
        window
            .setup
            .cx
            .update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    };
    assert_eq!(said(&mut window), 1);
    window.click("setting-editor.soft_wrap");
    window.click("setting-editor.preview_tabs");
    assert_eq!(said(&mut window), 1);
    window.setup.settings("");
    window.setup.settings(wrong);
    assert_eq!(said(&mut window), 2);
}

/// Issue #87: with `[editor] attribute_values` on, each line referencing attributes has their
/// values drawn after it, and turning it off takes them away.
#[gpui::test]
fn the_source_editor_shows_attribute_values_at_the_ends_of_lines(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    let page = root.join("page.adoc");
    let text = "= Guide\n:product: Foundry\n:version: 2.0\n\n\
                Install {product} {version}.\n\n----\n{product}\n----\n\nNot {unknown}.\n";
    std::fs::write(&page, text).unwrap();
    let user = root.join("settings.toml");
    std::fs::write(&user, "[editor]\nattribute_values = true\n").unwrap();
    let settings = Settings::load(Some(&user), None).unwrap().with_git_opt_in();
    let mut engine = Engine::new(settings);
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (workspace, mut cx) = workspace_window(&app, vec![page.clone()], cx);
    cx.run_until_parked();
    let editor = cx.update(|_, cx| workspace.read(cx).active_editor_for_test().unwrap().clone());

    let shown = cx.update(|_, cx| editor.read(cx).shown_attribute_values());
    let lines: Vec<(usize, &str)> = shown
        .iter()
        .map(|values| (values.line, values.text.as_str()))
        .collect();
    // A listing block and an unknown attribute show nothing.
    assert_eq!(lines, [(4, "product = Foundry  ·  version = 2.0")]);

    std::fs::write(&user, "[editor]\nattribute_values = false\n").unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.engine.reload_settings().unwrap();
            app.drain(cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| editor.read(cx).shown_attribute_values().is_empty()));
}

/// Issue #102: Select Authoring Profile… lists None and the settings' profiles, and confirming
/// one chooses it for the preview, the visual editor and exports.
#[gpui::test]
fn the_authoring_profile_picker_chooses_a_profile(cx: &mut TestAppContext) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_index::normalize_path(directory.path());
    std::fs::write(
        root.join(".adocfoundry.toml"),
        "[authoring.profiles.cloud]\nattributes = { cloud = true }\n\n\
         [authoring.profiles.student]\nattributes = { audience = \"student\" }\n",
    )
    .unwrap();
    let page = root.join("page.adoc");
    std::fs::write(&page, "= Page\n\nifdef::cloud[]\nCloud.\nendif::[]\n").unwrap();
    let settings = Settings::load(None, Some(&root)).unwrap().with_git_opt_in();
    let mut engine = Engine::new(settings);
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(10)));
    let app = app_with(engine, cx);
    let (_workspace, mut cx) = workspace_window(&app, vec![page], cx);
    cx.run_until_parked();
    let chosen = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            app.read(cx)
                .engine
                .authoring_profile()
                .map(|profile| profile.name.clone())
        })
    };

    cx.dispatch_action(crate::editor::bindings::SelectAuthoringProfile);
    cx.run_until_parked();
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    // None, then cloud.
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert_eq!(chosen(&mut cx).as_deref(), Some("cloud"));
    cx.run_until_parked();
    let status = cx
        .debug_bounds("status-authoring")
        .expect("the status bar names the profile");
    cx.simulate_click(status.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.update(gpui_component::WindowExt::has_active_dialog),
        "a click opens the picker"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // None is first, so choosing it again takes the profile away.
    cx.dispatch_action(crate::editor::bindings::SelectAuthoringProfile);
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(chosen(&mut cx), None);
    assert!(cx.debug_bounds("status-authoring").is_none());
}
