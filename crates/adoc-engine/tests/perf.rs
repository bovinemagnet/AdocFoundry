//! Timing probes for the keystroke path. Ignored by default; run with
//! `cargo test --release -p adoc-engine --test perf -- --ignored --nocapture`.

use std::{fmt::Write as _, fs, time::Instant};

use adoc_core::SourceRange;
use adoc_engine::{commands::ids, CommandArgs, Engine, Settings};

/// A 5,000-line document with sections, xrefs, includes, attributes and blocks.
fn synthetic_document() -> String {
    let mut text = String::from("= Synthetic\n:product: Foundry\n\n");
    let mut section = 0;
    while text.lines().count() < 5_000 {
        section += 1;
        let _ = write!(
            text,
            "== Section {section}\n\nSee xref:other.adoc#part-{section}[part {section}] and <<section-{}>>.\n\
             The {{product}} value is used here.\n\n[source,rust]\n----\nfn main() {{}}\n----\n\n\
             * item one\n* item two\n\n",
            section.max(2) - 1
        );
    }
    text
}

#[test]
#[ignore = "timing probe"]
fn keystroke_on_a_5000_line_document() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("synthetic.adoc");
    fs::write(&path, synthetic_document()).unwrap();
    fs::write(directory.path().join("other.adoc"), "= Other\n").unwrap();
    // A workspace of 500 further pages linking to one another.
    for page in 0..500 {
        fs::write(
            directory.path().join(format!("page-{page}.adoc")),
            format!(
                "= Page {page}\n\n== Body\n\nSee xref:page-{}.adoc#body[next] and xref:missing-{page}.adoc[].\n",
                (page + 1) % 500
            ),
        )
        .unwrap();
    }

    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    engine.wait_for_workers(std::time::Duration::from_secs(30));
    let id = engine.open(&path).unwrap();
    let lines = engine.document(id).unwrap().parsed().text.lines().count();

    let mut samples = Vec::new();
    for offset in (100..20_100).step_by(100) {
        let started = Instant::now();
        engine
            .invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(offset, offset),
                    text: "x".to_owned(),
                },
            )
            .unwrap();
        samples.push(started.elapsed());
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    let worst = samples[samples.len() - 1];
    println!(
        "{lines} lines: keystroke (re-parse, index, diagnostics) median {median:?}, worst {worst:?}"
    );

    let started = Instant::now();
    let diagnostics = engine.workspace_diagnostics();
    println!(
        "workspace diagnostics: {:?} for {} file(s)",
        started.elapsed(),
        diagnostics.len()
    );
}

/// The synthetic document open in a workspace of 500 linked pages, with `tabs` of those pages
/// open as well, as tabs are.
fn typing_workspace(tabs: usize) -> (tempfile::TempDir, Engine, adoc_engine::DocumentId) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("synthetic.adoc");
    fs::write(&path, synthetic_document()).unwrap();
    fs::write(directory.path().join("other.adoc"), "= Other\n").unwrap();
    for page in 0..500 {
        fs::write(
            directory.path().join(format!("page-{page}.adoc")),
            format!(
                "= Page {page}\n\n== Body\n\nSee xref:page-{}.adoc#body[next] and xref:missing-{page}.adoc[].\n",
                (page + 1) % 500
            ),
        )
        .unwrap();
    }
    let mut engine = Engine::new(Settings::default());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    engine.wait_for_workers(std::time::Duration::from_secs(30));
    for page in 0..tabs {
        engine
            .open(&directory.path().join(format!("page-{page}.adoc")))
            .unwrap();
    }
    let id = engine.open(&path).unwrap();
    (directory, engine, id)
}

fn report(what: &str, mut samples: Vec<std::time::Duration>) {
    samples.sort();
    println!(
        "{what}: median {:?}, worst {:?}",
        samples[samples.len() / 2],
        samples[samples.len() - 1]
    );
}

/// Backspace held down: one-byte deletions through `edit.replace_range`, with 20 tabs open.
#[test]
#[ignore = "timing probe"]
fn backspace_loop() {
    let (_directory, mut engine, id) = typing_workspace(20);
    let mut samples = Vec::new();
    for _ in 0..200 {
        let end = engine.document(id).unwrap().text.len();
        let started = Instant::now();
        engine
            .invoke(
                ids::EDIT_REPLACE_RANGE,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(end - 1, end),
                    text: String::new(),
                },
            )
            .unwrap();
        samples.push(started.elapsed());
    }
    report("backspace (20 tabs)", samples);
}

/// Typing in the visual editor: one character at a time through `visual.insert_text`, with
/// 20 tabs open.
#[test]
#[ignore = "timing probe"]
fn visual_typing_loop() {
    let (_directory, mut engine, id) = typing_workspace(20);
    engine
        .invoke(ids::VIEW_SHOW_VISUAL, CommandArgs::Document(id))
        .unwrap();
    let start = engine
        .document(id)
        .unwrap()
        .text_string()
        .find("The ")
        .unwrap()
        + 4;
    let mut samples = Vec::new();
    for at in start..start + 200 {
        let args = adoc_engine::VisualArgs {
            id,
            version: engine.document(id).unwrap().version,
            selection: SourceRange::new(at, at),
            marks: adoc_engine::MarkSet::EMPTY,
            value: adoc_engine::VisualValue::Text("x".to_owned()),
        };
        let started = Instant::now();
        engine
            .invoke(ids::VISUAL_INSERT_TEXT, CommandArgs::Visual(args))
            .unwrap();
        samples.push(started.elapsed());
    }
    report("visual typing (20 tabs)", samples);
}

/// A pause in typing in split mode, the preview shown and 20 tabs open: the longest one pump
/// holds the engine thread while the preview, the visual model, the word count and the spell
/// check catch up, which once included parsing the page there (#183), and the whole settle.
#[test]
#[ignore = "timing probe"]
fn settle_in_split_mode() {
    use std::time::Duration;

    let (_directory, mut engine, id) = typing_workspace(20);
    engine.enable_word_count();
    engine.enable_spelling();
    engine
        .invoke(ids::VIEW_SHOW_SPLIT, CommandArgs::Document(id))
        .unwrap();
    engine
        .invoke(ids::VIEW_TOGGLE_PREVIEW, CommandArgs::None)
        .unwrap();
    let settle = |engine: &mut Engine| {
        let started = Instant::now();
        let mut longest = Duration::ZERO;
        while engine.has_pending() {
            let pump = Instant::now();
            engine.pump();
            longest = longest.max(pump.elapsed());
            std::thread::sleep(Duration::from_millis(2));
            assert!(started.elapsed() < Duration::from_secs(60), "never settled");
        }
        (longest, started.elapsed())
    };
    settle(&mut engine);
    let at = engine
        .document(id)
        .unwrap()
        .text_string()
        .find("The ")
        .unwrap();
    let (mut longest, mut whole) = (Vec::new(), Vec::new());
    for _ in 0..10 {
        engine
            .invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(at, at),
                    text: "x".to_owned(),
                },
            )
            .unwrap();
        let (pump, settled) = settle(&mut engine);
        longest.push(pump);
        whole.push(settled);
    }
    report("longest pump of a settle in split mode (20 tabs)", longest);
    report("whole settle in split mode (20 tabs)", whole);
}

/// A book's export, for its time and peak memory: 300 pages of sections, admonitions, code and
/// tables in one component's navigation. Run it under `/usr/bin/time -l` (macOS) or
/// `/usr/bin/time -v` (Linux) to read the peak; a 1,833-page documentation book peaked at
/// 9.3 GB and took 13 s once blocks known to fit stopped being measured. This book, 1,284 PDF
/// pages, then peaked at 11.8 GB in 24 s, until running titles stopped asking every heading's
/// page on every page: 2.0 GB in 2.3 s (#34).
#[test]
#[ignore = "memory probe"]
fn book_memory_probe() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("probe");
    let pages = root.join("modules/ROOT/pages");
    fs::create_dir_all(&pages).unwrap();
    fs::write(
        root.join("antora.yml"),
        "name: probe\ntitle: Probe\nversion: '1.0'\nnav:\n- modules/ROOT/nav.adoc\n",
    )
    .unwrap();
    let mut nav = String::new();
    for page in 0..300 {
        let mut text = format!("= Page {page}\n\nAn introduction to page {page}.\n\n");
        for section in 0..10 {
            let _ = write!(
                text,
                "== Section {section}\n\nA paragraph of the section, long enough to wrap onto a second line of the page.\n\n\
                 NOTE: A note in section {section}.\n\n[source,rust]\n----\nfn section_{section}() {{}}\n----\n\n\
                 |===\n|Key |Value\n|one |1\n|two |2\n|===\n\n"
            );
        }
        fs::write(pages.join(format!("page-{page}.adoc")), text).unwrap();
        let _ = writeln!(nav, "* xref:page-{page}.adoc[Page {page}]");
    }
    fs::write(root.join("modules/ROOT/nav.adoc"), nav).unwrap();

    let mut settings = Settings::load(None, None).unwrap();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(120)));
    let started = Instant::now();
    let summary = engine
        .export_blocking(
            adoc_engine::ExportArgs {
                target: adoc_engine::ExportTarget::Component {
                    name: "probe".to_owned(),
                    version: Some("1.0".to_owned()),
                },
                output: directory.path().join("probe.pdf"),
                theme: None,
                standards: Vec::new(),
                fonts_dir: None,
                typst: None,
                attributes: Vec::new(),
            },
            std::time::Duration::from_secs(600),
        )
        .unwrap_or_else(|error| panic!("{error}"));
    eprintln!(
        "book of {} pages exported in {:.1} s",
        summary.pages,
        started.elapsed().as_secs_f64()
    );
}

#[test]
#[ignore = "timing probe"]
fn spelling_a_5000_line_document() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("synthetic.adoc");
    fs::write(&path, synthetic_document()).unwrap();
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.enable_spelling();
    let id = engine.open(&path).unwrap();
    let started = Instant::now();
    engine.pump();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(60)));
    let elapsed = started.elapsed();
    println!(
        "spelling: {elapsed:?} for {} misspellings (dictionary load included)",
        engine.misspellings(id).len()
    );
    assert!(elapsed < std::time::Duration::from_secs(5), "{elapsed:?}");
}

#[test]
#[ignore = "timing probe"]
fn pdf_preview_after_typing() {
    // Issue #62: an ordinary page's PDF preview follows typing within a second or two. The
    // reference article: four pages of every block kind, an image, a table and a footnote.
    let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/pdf/reference/article.adoc");
    let directory = tempfile::tempdir().unwrap();
    let copy = directory.path().join("article.adoc");
    fs::copy(&page, &copy).unwrap();
    fs::create_dir_all(directory.path().join("images")).unwrap();
    for entry in fs::read_dir(page.parent().unwrap().join("images")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(
            entry.path(),
            directory.path().join("images").join(entry.file_name()),
        )
        .unwrap();
    }
    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    let events = engine.subscribe();
    let id = engine.open(&copy).unwrap();
    engine
        .invoke(ids::VIEW_TOGGLE_PDF_PREVIEW, CommandArgs::None)
        .unwrap();
    let ready = |engine: &mut Engine| {
        let started = Instant::now();
        loop {
            engine.pump();
            engine.wait_for_workers(std::time::Duration::from_millis(20));
            if events
                .try_iter()
                .any(|event| matches!(event, adoc_engine::EngineEvent::PdfPreviewReady { .. }))
            {
                return started.elapsed();
            }
            assert!(started.elapsed().as_secs() < 30, "no PDF preview");
        }
    };
    println!("first PDF preview: {:?}", ready(&mut engine));
    for round in 0..5 {
        // Anything still arriving from the round before.
        engine.wait_for_workers(std::time::Duration::from_secs(5));
        let _ = events.try_iter().count();
        let started = Instant::now();
        engine
            .invoke(
                ids::EDIT_INSERT_TEXT,
                CommandArgs::Text {
                    id,
                    range: SourceRange::new(0, 0),
                    text: "// edited\n".to_owned(),
                },
            )
            .unwrap();
        let edit = started.elapsed();
        let latency = ready(&mut engine);
        println!(
            "round {round}: edit {edit:?}, PDF preview {:?} after the edit",
            edit + latency
        );
    }
}

/// Quick Open over an Antora component of 20,000 pages, so every file has a resource id. Each
/// query is asked twice: the first after the index changed, the second as the next keystroke.
#[test]
#[ignore = "timing probe"]
fn quick_open_in_a_workspace_of_20000_pages() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("antora.yml"),
        "name: docs\nversion: '1.0'\n",
    )
    .unwrap();
    for module in 0..200 {
        let pages = directory
            .path()
            .join(format!("modules/module-{module}/pages"));
        fs::create_dir_all(&pages).unwrap();
        for page in 0..100 {
            fs::write(
                pages.join(format!("topic-{page}.adoc")),
                format!("= Topic {page} of Module {module}\n"),
            )
            .unwrap();
        }
    }
    let mut engine = Engine::new(Settings::load(None, None).unwrap().with_git_opt_in());
    engine
        .open_workspace(vec![directory.path().to_path_buf()])
        .unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(120)));
    assert_eq!(engine.workspace().index.files().count(), 20_000);
    let started = Instant::now();
    let _ = engine.quick_open("", 1);
    println!("first: {:?}", started.elapsed());
    let mut worst = std::time::Duration::ZERO;
    for query in ["", "t", "top", "topic 42", "mod 7 top 99", "docs:module-3"] {
        for _ in 0..2 {
            let started = Instant::now();
            let found = engine
                .quick_open(query, adoc_engine::QUICK_OPEN_LIMIT)
                .len();
            let took = started.elapsed();
            println!("{query:?}: {found} files in {took:?}");
            worst = worst.max(took);
        }
    }
    // After an edit only the edited page's item changes, as the palette opens.
    let page = directory.path().join("modules/module-7/pages/topic-3.adoc");
    let id = engine.open(&page).unwrap();
    engine
        .invoke(
            ids::EDIT_INSERT_TEXT,
            CommandArgs::Text {
                id,
                range: SourceRange::new(2, 2),
                text: "Edited ".to_owned(),
            },
        )
        .unwrap();
    let started = Instant::now();
    engine
        .invoke(
            ids::WORKSPACE_QUICK_OPEN,
            CommandArgs::Query {
                query: String::new(),
                document: None,
            },
        )
        .unwrap();
    let took = started.elapsed();
    println!("after an edit: {took:?}");
    worst = worst.max(took);
    println!("worst after the first: {worst:?}");
}

/// The engine-thread cost of keeping the audit and its problems current in an Antora component
/// of 2,000 pages, half of them unlisted and each with an image without text: assembling the
/// kept audit (what the Quality overview shows), and one edit's update of the problems, without
/// the audit and with it.
#[test]
#[ignore = "timing probe"]
fn audit_upkeep_in_a_component_of_2000_pages() {
    use std::{sync::Arc, time::Duration};

    use adoc_engine::{audit::AuditScope, EngineEvent, ManualClock, INDEX_SETTLE};

    let directory = tempfile::tempdir().unwrap();
    let root = adoc_engine::normalize_path(directory.path());
    let pages = root.join("modules/ROOT/pages");
    fs::create_dir_all(&pages).unwrap();
    fs::write(
        root.join("antora.yml"),
        "name: big\nversion: '1.0'\nnav:\n- modules/ROOT/nav.adoc\n",
    )
    .unwrap();
    let mut nav = String::new();
    for page in 0..2_000 {
        fs::write(
            pages.join(format!("page-{page}.adoc")),
            format!(
                "= Page {page}\n\nText.\n\nimage::p-{page}.png[]\n\nSee xref:missing-{page}.adoc[].\n"
            ),
        )
        .unwrap();
        if page % 2 == 0 {
            let _ = writeln!(nav, "* xref:page-{page}.adoc[]");
        }
    }
    fs::write(root.join("modules/ROOT/nav.adoc"), nav).unwrap();

    let clock = ManualClock::new();
    let mut engine = Engine::with_clock(
        Settings::default().with_git_opt_in(),
        Arc::new(clock.clone()),
    );
    let events = engine.subscribe();
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(Duration::from_secs(60)));
    let settle = |engine: &mut Engine| {
        while engine.has_pending() {
            engine.pump();
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    engine.enable_problems();
    settle(&mut engine);

    let id = engine.open(&pages.join("page-1.adoc")).unwrap();
    // Pumps after each of 20 edits until `until` arrives, timing the pumps.
    let edits = |engine: &mut Engine, until: EngineEvent| -> Vec<Duration> {
        (0..20)
            .map(|round| {
                engine
                    .invoke(
                        ids::EDIT_INSERT_TEXT,
                        CommandArgs::Text {
                            id,
                            range: SourceRange::new(0, 0),
                            text: if round % 2 == 0 { "\n" } else { "x" }.to_owned(),
                        },
                    )
                    .unwrap();
                clock.advance(INDEX_SETTLE);
                let _ = events.try_iter().count();
                let mut spent = Duration::ZERO;
                loop {
                    let start = Instant::now();
                    engine.pump();
                    spent += start.elapsed();
                    if events.try_iter().any(|event| event == until) {
                        break;
                    }
                }
                spent
            })
            .collect()
    };
    report(
        "one edit's problems, without the audit",
        edits(&mut engine, EngineEvent::ProblemsChanged),
    );

    engine.enable_audit();
    let built = Instant::now();
    while engine.audit_builds() == 0 || engine.has_pending() {
        engine.pump();
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("first audit, on a worker: {:?}", built.elapsed());
    println!("problems: {}", engine.problem_count());
    let samples = (0..20)
        .map(|_| {
            let start = Instant::now();
            let report = engine.audit_report(&AuditScope::Workspace).unwrap();
            assert!(report.findings().len() >= 4_000);
            start.elapsed()
        })
        .collect();
    report("assembling the kept audit", samples);
    report(
        "one edit's problems and audit",
        edits(&mut engine, EngineEvent::AuditChanged),
    );
}

/// Discovery in a workspace of 20,000 pages (MCP PRD §9.3): listing pages a page of 500 at a
/// time, resumed where the last stopped, and finding the references to a page and an anchor.
/// A listing reads only the resources it returns and those it skips on the way; references
/// come from the index's reverse maps.
#[test]
#[ignore = "timing probe"]
fn discovery_in_a_workspace_of_20000_pages() {
    use adoc_core::probe::{self, Probe};
    use adoc_engine::{ResourceFamily, ResourceQuery};

    let directory = tempfile::tempdir().unwrap();
    let root = adoc_engine::normalize_path(directory.path());
    fs::write(
        root.join("antora.yml"),
        "name: docs\nversion: '1.0'\nnav:\n- modules/module-0/nav.adoc\n",
    )
    .unwrap();
    let mut nav = String::new();
    for module in 0..200 {
        let pages = root.join(format!("modules/module-{module}/pages"));
        fs::create_dir_all(&pages).unwrap();
        for page in 0..100 {
            fs::write(
                pages.join(format!("topic-{page}.adoc")),
                format!(
                    "= Topic {page} of Module {module}\n\n[#a{page}]\n== Part\n\nSee \
                     xref:module-0:topic-0.adoc#a0[the first].\n"
                ),
            )
            .unwrap();
            if module == 0 {
                let _ = writeln!(nav, "* xref:topic-{page}.adoc[]");
            }
        }
    }
    fs::write(root.join("modules/module-0/nav.adoc"), nav).unwrap();
    let mut engine = Engine::new(Settings::load(None, None).unwrap().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(300)));
    engine.build_graph_blocking();

    let pages = ResourceQuery {
        family: Some(ResourceFamily::Page),
        ..ResourceQuery::default()
    };
    let mut after = None;
    let mut listed = 0;
    let mut samples = Vec::new();
    loop {
        probe::reset();
        let started = Instant::now();
        let (entries, more) = engine.resources_after(&pages, after.as_ref(), 500);
        samples.push(started.elapsed());
        assert!(probe::count(Probe::ListResource) <= 501);
        listed += entries.len();
        if !more {
            break;
        }
        after = entries.last().map(|entry| entry.coordinate.clone());
    }
    assert_eq!(listed, 20_000);
    report("a page of 500", samples);

    let one_module = ResourceQuery {
        component: Some("docs".into()),
        version: Some(Some("1.0".into())),
        module: Some("module-150".into()),
        ..pages.clone()
    };
    probe::reset();
    let started = Instant::now();
    let (entries, _) = engine.resources_after(&one_module, None, 500);
    println!(
        "one module's 100 pages: {:?}, {} resources read",
        started.elapsed(),
        probe::count(Probe::ListResource)
    );
    assert_eq!(entries.len(), 100);

    let first = root.join("modules/module-0/pages/topic-0.adoc");
    let started = Instant::now();
    let to_page = engine.incoming_references(&first, None);
    println!(
        "references to a page: {} in {:?}",
        to_page.len(),
        started.elapsed()
    );
    let started = Instant::now();
    let to_anchor = engine.incoming_references(&first, Some("a0"));
    println!(
        "references to an anchor: {} in {:?}",
        to_anchor.len(),
        started.elapsed()
    );
    let lonely = root.join("modules/module-9/pages/topic-9.adoc");
    let started = Instant::now();
    assert!(engine.incoming_references(&lonely, None).is_empty());
    println!("references to an unlinked page: {:?}", started.elapsed());
}

/// Impact analysis between two commits of a 2,000-page component (Impact PRD §6.1, "Cost"):
/// both revisions' snapshots built from Git objects, then the same comparison again with them
/// cached by tree id.
#[test]
#[ignore = "timing probe"]
fn impact_between_two_revisions_of_2000_pages() {
    use adoc_engine::{impact::Limits, ChangeSource};

    let directory = tempfile::tempdir().unwrap();
    let root = adoc_engine::normalize_path(directory.path());
    let repo = adoc_git::testing::TestRepo::init(&root);
    repo.write(
        "antora.yml",
        "name: big\nversion: '1.0'\nnav:\n- modules/ROOT/nav.adoc\n",
    );
    let mut nav = String::new();
    for page in 0..2_000 {
        repo.write(
            &format!("modules/ROOT/pages/page-{page}.adoc"),
            &format!(
                "= Page {page}\n\ninclude::partial$shared.adoc[]\n\nSee xref:page-{}.adoc[].\n",
                (page + 1) % 2_000
            ),
        );
        let _ = writeln!(nav, "* xref:page-{page}.adoc[]");
    }
    repo.write("modules/ROOT/nav.adoc", &nav);
    repo.write("modules/ROOT/partials/shared.adoc", "Shared.\n");
    let base = repo.commit_all("base");
    repo.write("modules/ROOT/partials/shared.adoc", "Shared, changed.\n");
    let head = repo.commit_all("head");

    let mut engine = Engine::new(Settings::default().with_git_opt_in());
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(std::time::Duration::from_secs(120)));
    let source = ChangeSource::GitRefs { base, head };
    let started = Instant::now();
    let report = engine
        .analyse_impact(
            &source,
            Limits {
                depth: 32,
                impacts: 5_000,
            },
        )
        .unwrap();
    println!(
        "first comparison (two snapshots built): {:?}, {} impacts",
        started.elapsed(),
        report.impacts.len()
    );
    assert_eq!(report.counts.render, 2_000);
    let started = Instant::now();
    let again = engine
        .analyse_impact(
            &source,
            Limits {
                depth: 32,
                impacts: 5_000,
            },
        )
        .unwrap();
    println!("again, snapshots cached: {:?}", started.elapsed());
    assert_eq!(again, report);
}
