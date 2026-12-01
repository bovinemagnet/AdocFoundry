//! WP 4.5: the engine's PDF export, of a page and of a component version as a book. The
//! generated Typst is written beside each PDF and checked for the structure it gives the book.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use adoc_diagrams::{DiagramCache, Diagrams, MermaidProvider};
use adoc_engine::{
    commands::ids, CommandArgs, Engine, EngineEvent, ExportArgs, ExportSummary, ExportTarget,
    Settings,
};

const WAIT: Duration = Duration::from_secs(120);

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The book fixture copied to a temporary directory and indexed, with Mermaid built in, and
/// `workspace_settings` as the workspace's `.adocfoundry.toml`.
fn book_workspace(workspace_settings: &str) -> (tempfile::TempDir, PathBuf, Engine) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("book");
    copy_tree(&fixture("pdf/book"), &root);
    fs::write(root.join(".adocfoundry.toml"), workspace_settings).unwrap();
    let mut settings = Settings::load(None, Some(&root)).unwrap();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    engine.set_diagrams(Diagrams::with_providers(
        DiagramCache::new(directory.path().join("cache")),
        vec![Box::new(MermaidProvider::default())],
    ));
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(WAIT));
    (directory, root, engine)
}

/// Exports `target` and returns the summary and the generated Typst.
fn export(engine: &mut Engine, directory: &Path, target: ExportTarget) -> (ExportSummary, String) {
    let output = directory.join("out.pdf");
    let typst = directory.join("out.typ");
    let summary = engine
        .export_blocking(
            ExportArgs {
                target,
                output: output.clone(),
                theme: None,
                standards: Vec::new(),
                fonts_dir: None,
                typst: Some(typst.clone()),
                attributes: Vec::new(),
            },
            WAIT,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(fs::read(&output).unwrap().starts_with(b"%PDF-"));
    (summary, fs::read_to_string(typst).unwrap())
}

fn book() -> ExportTarget {
    ExportTarget::Component {
        name: "guide".to_owned(),
        version: Some("1.0".to_owned()),
    }
}

/// The positions of `needles` in `haystack`, which must all be present.
fn positions(haystack: &str, needles: &[&str]) -> Vec<usize> {
    needles
        .iter()
        .map(|needle| {
            haystack
                .find(needle)
                .unwrap_or_else(|| panic!("{needle:?} is not in the Typst"))
        })
        .collect()
}

#[test]
fn exports_one_page() {
    let (directory, root, mut engine) = book_workspace("");
    let id = engine
        .open(&root.join("guide/modules/ROOT/pages/install.adoc"))
        .unwrap();
    let (summary, typst) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    assert_eq!(summary.pages, 1);
    assert!(typst.contains("#adoc-doctitle[#\"Install\"]"));
    assert!(
        typst.contains("#heading(level: 2, outlined: true, bookmarked: true)[#\"Requirements\"]")
    );
}

#[test]
fn exports_a_component_in_nav_order() {
    let (directory, _root, mut engine) = book_workspace("");
    let (summary, typst) = export(&mut engine, directory.path(), book());
    assert!(summary.pages >= 8, "{} pages", summary.pages);
    // The start page leads as a preface, then the two nav files as parts, in order.
    let order = positions(
        &typst,
        &[
            "#adoc-title-page(title: [#\"The Guide\"]",
            "#adoc-toc(min-level: 1)",
            "[#\"Welcome\"]",
            "#adoc-part[#\"Getting Started\"]",
            "[#\"Install\"]",
            "[#\"Configure\"]",
            "[#\"Use\"]",
            "#adoc-part[#\"Administration\"]",
            // A title that links to a page leads its part with that page.
            "[#\"Administering the Guide\"]",
            "[#\"Backup\"]",
            "[#\"Recovery\"]",
            "[#\"Restore\"]",
            // A page with no title takes its entry's text.
            "[#\"Empty Page\"]",
        ],
    );
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert!(typst.contains("revision: [#\"Version 1.0\"]"));
}

#[test]
fn nav_depth_shifts_section_levels() {
    let (directory, _root, mut engine) = book_workspace("");
    let (_, typst) = export(&mut engine, directory.path(), book());
    // A chapter is a level 2 Typst heading (h2), a page beneath it a level 3, and each
    // page's own sections move down by its depth.
    assert!(typst.contains("#heading(level: 2, outlined: true, bookmarked: true)[#\"Install\"]"));
    assert!(typst.contains("#heading(level: 3, outlined: true, bookmarked: true)[#\"Configure\"]"));
    assert!(typst.contains("[#\"Requirements\"]"));
    let requirements = typst.find("[#\"Requirements\"]").unwrap();
    let line_start = typst[..requirements].rfind('\n').unwrap();
    assert!(typst[line_start..requirements].contains("#heading(level: 3"));
    let options = typst.find("[#\"Options\"]").unwrap();
    let line_start = typst[..options].rfind('\n').unwrap();
    assert!(typst[line_start..options].contains("#heading(level: 4"));
}

#[test]
fn xrefs_between_book_pages_are_internal() {
    let (directory, _root, mut engine) = book_workspace("");
    let (_, typst) = export(&mut engine, directory.path(), book());
    // Install refers to Configure's `_options` section; Use refers to Install's page.
    assert!(
        typst.contains("#adoc-link(label(\"p3#_options\"), [#\"the options\"])"),
        "{typst}"
    );
    assert!(typst.contains("#adoc-link(label(\"p2\"), [#\"Install\"])"));
}

#[test]
fn xrefs_out_of_the_book_use_the_site_url() {
    let (directory, _root, mut engine) =
        book_workspace("[pdf]\nsite_url = \"https://docs.example.com/\"\n");
    let (_, typst) = export(&mut engine, directory.path(), book());
    assert!(
        typst.contains(
            "#adoc-link(\"https://docs.example.com/other/index.html\", [#\"other component\"])"
        ),
        "{typst}"
    );
    // Without a site, the reference is text.
    let (directory, _root, mut engine) = book_workspace("");
    let (_, typst) = export(&mut engine, directory.path(), book());
    assert!(typst.contains("#\"other component\""));
    assert!(!typst.contains("other/index.html"));
}

#[test]
fn a_page_s_xrefs_to_other_pages_keep_their_coordinates() {
    // A page exported alone links every page it names to its place on the site, with the
    // component, version and module, as a book links the pages it does not hold.
    let expected = [
        "#adoc-link(\"https://docs.example.com/guide/1.0/configure.html#_options\", [#\"the options\"])",
        "#adoc-link(\"https://docs.example.com/other/index.html\", [#\"other component\"])",
    ];
    let (directory, root, mut engine) =
        book_workspace("[pdf]\nsite_url = \"https://docs.example.com/\"\n");
    let page = engine
        .open(&root.join("guide/modules/ROOT/pages/install.adoc"))
        .unwrap();
    let (_, typst) = export(&mut engine, directory.path(), ExportTarget::Page(page));
    for link in expected {
        assert!(typst.contains(link), "{link} in {typst}");
    }

    // The playbook's `site.url` serves when the settings name no site.
    let (directory, root, _) = book_workspace("");
    fs::write(
        root.join("antora-playbook.yml"),
        "site:\n  title: Docs\n  url: https://docs.example.com\n",
    )
    .unwrap();
    let mut settings = Settings::load(None, Some(&root)).unwrap();
    settings.git.enabled = false;
    let mut engine = Engine::new(settings);
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(WAIT));
    let page = engine
        .open(&root.join("guide/modules/ROOT/pages/install.adoc"))
        .unwrap();
    let (_, typst) = export(&mut engine, directory.path(), ExportTarget::Page(page));
    for link in expected {
        assert!(typst.contains(link), "{link} in {typst}");
    }
}

#[test]
fn diagrams_render_before_compiling() {
    let (directory, _root, mut engine) = book_workspace("");
    let (summary, typst) = export(&mut engine, directory.path(), book());
    assert!(
        typst.contains("#adoc-image(image(\"/files/"),
        "the diagram is an image"
    );
    assert!(
        !typst.contains("graph LR"),
        "the diagram's source is not shown"
    );
    assert!(
        summary
            .diagnostics
            .iter()
            .all(|d| !d.message.contains("diagram")),
        "{:?}",
        summary.diagnostics
    );
}

#[test]
fn export_runs_off_the_engine_thread() {
    let (directory, root, mut engine) = book_workspace("");
    let events = engine.subscribe();
    let id = engine
        .open(&root.join("guide/modules/ROOT/pages/use.adoc"))
        .unwrap();
    let output = directory.path().join("async.pdf");
    engine
        .invoke(
            ids::EXPORT_PDF_PAGE,
            CommandArgs::Export(ExportArgs {
                target: ExportTarget::Page(id),
                output: output.clone(),
                theme: None,
                standards: Vec::new(),
                fonts_dir: None,
                typst: None,
                attributes: Vec::new(),
            }),
        )
        .unwrap();
    // The command returns at once; the export finishes on workers.
    assert!(engine.is_exporting());
    assert!(engine.wait_for_workers(WAIT));
    assert!(!engine.is_exporting());
    let finished = events.try_iter().find_map(|event| match event {
        EngineEvent::ExportFinished { output, result } => Some((output, result)),
        _ => None,
    });
    let (written, result) = finished.expect("an ExportFinished event");
    assert_eq!(written, output);
    assert_eq!(result.unwrap().pages, 1);
    assert!(output.is_file());
}

#[test]
fn unsaved_buffers_are_exported() {
    let (directory, root, mut engine) = book_workspace("");
    let page = root.join("guide/modules/ROOT/pages/use.adoc");
    let id = engine.open(&page).unwrap();
    let end = engine.document(id).unwrap().text.to_string().len();
    engine
        .invoke(
            ids::EDIT_INSERT_TEXT,
            CommandArgs::Text {
                id,
                range: adoc_core::SourceRange::new(end, end),
                text: "\nAn unsaved sentence.\n".to_owned(),
            },
        )
        .unwrap();
    let (_, typst) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    assert!(typst.contains("An unsaved sentence."));
    assert!(!fs::read_to_string(&page).unwrap().contains("unsaved"));
    // A book reads the open buffer too.
    let (_, typst) = export(&mut engine, directory.path(), book());
    assert!(typst.contains("An unsaved sentence."));
}

#[test]
fn theme_setting_selects_the_theme() {
    let (directory, root, mut engine) = book_workspace("[pdf]\ntheme = \"default-sans\"\n");
    let id = engine
        .open(&root.join("guide/modules/ROOT/pages/use.adoc"))
        .unwrap();
    let (_, typst) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    assert!(typst.contains("\"base_font_family\": \"Noto Sans\""));
    // The export's own theme wins over the setting.
    let summary = engine
        .export_blocking(
            ExportArgs {
                target: ExportTarget::Page(id),
                output: directory.path().join("print.pdf"),
                theme: Some("default-for-print".to_owned()),
                standards: Vec::new(),
                fonts_dir: None,
                typst: Some(directory.path().join("print.typ")),
                attributes: Vec::new(),
            },
            WAIT,
        )
        .unwrap();
    assert_eq!(summary.pages, 1);
    let typst = fs::read_to_string(directory.path().join("print.typ")).unwrap();
    assert!(typst.contains("\"link_font_color\": none"));
    // A theme that does not exist is an error, not a PDF.
    let error = engine
        .export_blocking(
            ExportArgs {
                target: ExportTarget::Page(id),
                output: directory.path().join("missing.pdf"),
                theme: Some("nowhere".to_owned()),
                standards: Vec::new(),
                fonts_dir: None,
                typst: None,
                attributes: Vec::new(),
            },
            WAIT,
        )
        .unwrap_err();
    assert!(error.to_string().contains("nowhere"), "{error}");
}

/// The book written to `ADOC_PDF_OUT` for inspection.
#[test]
#[ignore = "writes files for inspection; needs ADOC_PDF_OUT"]
fn writes_the_book() {
    let out = PathBuf::from(std::env::var("ADOC_PDF_OUT").expect("ADOC_PDF_OUT"));
    let (directory, _root, mut engine) = book_workspace("");
    let (summary, _) = export(&mut engine, directory.path(), book());
    fs::copy(directory.path().join("out.pdf"), out.join("book.pdf")).unwrap();
    fs::copy(directory.path().join("out.typ"), out.join("book.typ")).unwrap();
    eprintln!("{} pages, {:?}", summary.pages, summary.diagnostics);
}

#[test]
fn pages_the_parser_cannot_read_are_reported() {
    let (directory, root, mut engine) = book_workspace("");
    let page = root.join("guide/modules/ROOT/pages/unreadable.adoc");
    // A line range acdc cannot read makes it reject the page.
    fs::write(&page, "= Unreadable\n\ninclude::install.adoc[lines=abc]\n").unwrap();
    let id = engine.open(&page).unwrap();
    let (summary, _) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    let reported = summary.diagnostics.iter().find(|diagnostic| {
        diagnostic
            .location
            .as_ref()
            .is_some_and(|(path, _)| path == &page)
    });
    let reported = reported.unwrap_or_else(|| panic!("{:?}", summary.diagnostics));
    assert!(
        reported.message.contains("shown as its source"),
        "{reported}"
    );
}

#[test]
fn unconvertible_stem_is_reported() {
    let (directory, root, mut engine) = book_workspace("");
    let page = root.join("guide/modules/ROOT/pages/maths.adoc");
    fs::write(
        &page,
        "= Maths\n\nA typeset formula: latexmath:[\\frac{a}{b}].\n\n[latexmath]\n++++\n\\href{https://example.com}{x}\n++++\n",
    )
    .unwrap();
    let id = engine.open(&page).unwrap();
    let (summary, typst) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    assert!(typst.contains("#adoc-stem(\"frac(a ,b )\""), "{typst}");
    let reported = summary
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.starts_with("STEM not typeset"))
        .unwrap_or_else(|| panic!("{:?}", summary.diagnostics));
    assert_eq!(
        reported
            .location
            .as_ref()
            .map(|(path, line)| (path.as_path(), *line)),
        Some((page.as_path(), 5))
    );
}

/// A renderer whose every diagram fails, as one with its tool missing does.
struct Fails;

impl adoc_diagrams::DiagramProvider for Fails {
    fn kinds(&self) -> &[&str] {
        &["graphviz"]
    }

    fn render(
        &self,
        request: &adoc_diagrams::DiagramRequest,
    ) -> Result<String, adoc_diagrams::DiagramError> {
        Err(adoc_diagrams::DiagramError::Failed(format!(
            "cannot draw {}",
            request.source.trim()
        )))
    }
}

/// The export's failed-diagram warnings for a page holding `text`, with their lines.
fn failed_diagrams(text: &str) -> Vec<(String, u32)> {
    let (directory, root, mut engine) = book_workspace("");
    engine.set_diagrams(Diagrams::with_providers(
        DiagramCache::new(directory.path().join("failing-cache")),
        vec![Box::new(Fails)],
    ));
    let page = root.join("guide/modules/ROOT/pages/diagrams.adoc");
    fs::write(&page, text).unwrap();
    let id = engine.open(&page).unwrap();
    let (summary, _) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    summary
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.message.contains("diagram not rendered"))
        .map(|diagnostic| {
            let (path, line) = diagnostic.location.clone().expect("a location");
            assert_eq!(path, page);
            (diagnostic.message.clone(), line)
        })
        .collect()
}

fn not_rendered(name: &str, line: u32) -> Vec<(String, u32)> {
    vec![(
        format!("graphviz diagram not rendered: cannot draw {name}"),
        line,
    )]
}

#[test]
fn a_failed_diagram_at_the_top_of_the_page_is_reported() {
    let failed = failed_diagrams("= Page\n\n[graphviz]\n....\ntop\n....\n");
    assert_eq!(failed, not_rendered("top", 3));
}

#[test]
fn a_failed_diagram_in_a_list_item_is_reported() {
    let failed = failed_diagrams("= Page\n\n* An item\n+\n[graphviz]\n....\nin-list\n....\n");
    assert_eq!(failed, not_rendered("in-list", 5));
}

#[test]
fn a_failed_diagram_in_a_description_list_is_reported() {
    let failed = failed_diagrams(
        "= Page\n\nTerm:: A description\n+\n[graphviz]\n....\nin-description\n....\n",
    );
    assert_eq!(failed, not_rendered("in-description", 5));
}

#[test]
fn a_failed_diagram_in_a_callout_list_is_reported() {
    let failed = failed_diagrams(
        "= Page\n\n----\nsome code <1>\n----\n<1> A callout\n+\n[graphviz]\n....\nin-callout\n....\n",
    );
    assert_eq!(failed, not_rendered("in-callout", 8));
}

#[test]
fn a_failed_diagram_in_a_table_cell_is_reported() {
    let failed = failed_diagrams("= Page\n\n|===\na|\n[graphviz]\n....\nin-cell\n....\n|===\n");
    assert_eq!(failed, not_rendered("in-cell", 5));
}

/// Writes `entry` into the header of the book fixture's page at `page`, under its title.
fn mark(root: &Path, page: &str, entry: &str) {
    let path = root.join("guide/modules").join(page);
    let text = fs::read_to_string(&path).unwrap();
    let (title, rest) = text.split_once('\n').unwrap();
    fs::write(&path, format!("{title}\n{entry}\n{rest}")).unwrap();
}

/// #825: a page marked `:exclude-export:` is left out of the book. A page with an entry under
/// it leaves a heading with its entry's text in its place, an xref to it is no longer a link
/// into the book, and the summary says which pages were left out and where.
#[test]
fn exclude_export_leaves_a_page_out_of_the_book() {
    let (directory, root, mut engine) = book_workspace("");
    mark(&root, "ROOT/pages/install.adoc", ":exclude-export:");
    mark(
        &root,
        "admin/pages/backup.adoc",
        ":exclude-export: pdf, docx",
    );
    let (summary, typst) = export(&mut engine, directory.path(), book());

    // Install's content is gone, a heading keeps its place over Configure, and Backup, with
    // nothing under it, is gone entirely.
    assert!(!typst.contains("takes a few minutes"), "{typst}");
    assert!(!typst.contains("Back up the workspace folder"));
    assert!(!typst.contains("[#\"Backup\"]"));
    let order = positions(
        &typst,
        &[
            "#adoc-part[#\"Getting Started\"]",
            "[#\"Install\"]",
            "[#\"Configure\"]",
            "[#\"Use\"]",
        ],
    );
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    // Use's xref to Install is text now, not a link into the book.
    assert!(!typst.contains("[#\"Install\"])"), "{typst}");
    assert!(summary
        .sources
        .iter()
        .all(|source| !source.ends_with("install.adoc") && !source.ends_with("backup.adoc")));
    let excluded: Vec<String> = summary
        .excluded
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(excluded, ["install.adoc", "backup.adoc"]);

    let notes: Vec<(String, u32)> = summary
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == adoc_core::DiagnosticSeverity::Information)
        .filter_map(|diagnostic| {
            let (path, line) = diagnostic.location.as_ref()?;
            Some((path.file_name()?.to_string_lossy().into_owned(), *line))
        })
        .collect();
    assert_eq!(
        notes,
        vec![
            ("install.adoc".to_owned(), 2),
            ("backup.adoc".to_owned(), 2)
        ]
    );
    assert!(summary
        .diagnostics
        .iter()
        .all(
            |diagnostic| diagnostic.severity != adoc_core::DiagnosticSeverity::Warning
                || !diagnostic.message.contains("exclude-export")
        ));
}

/// An excluded start page leaves the book with no preface, and nothing takes its place; a
/// heading whose only page is excluded goes with it.
#[test]
fn an_excluded_preface_and_an_emptied_heading_leave_nothing() {
    let (directory, root, mut engine) = book_workspace("");
    mark(&root, "ROOT/pages/index.adoc", ":exclude-export: true");
    mark(&root, "admin/pages/restore.adoc", ":exclude-export:");
    let (_, typst) = export(&mut engine, directory.path(), book());
    assert!(!typst.contains("[#\"Welcome\"]"), "{typst}");
    assert!(!typst.contains("[#\"Recovery\"]"), "{typst}");
    assert!(!typst.contains("[#\"Restore\"]"));
    let order = positions(
        &typst,
        &[
            "#adoc-toc(min-level: 1)",
            "#adoc-part[#\"Getting Started\"]",
            "[#\"Install\"]",
        ],
    );
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
}

/// A format the entry does not name keeps the page, a page exported on its own is exported as
/// asked, a value that names no formats leaves the page out and warns, and a book with every
/// page left out is refused.
#[test]
fn exclude_export_names_formats_and_books_only() {
    let (directory, root, mut engine) = book_workspace("");
    mark(&root, "ROOT/pages/use.adoc", ":exclude-export: docx");
    mark(&root, "ROOT/pages/configure.adoc", ":exclude-export: print");
    let (summary, typst) = export(&mut engine, directory.path(), book());
    assert!(typst.contains("Start the product"), "PDF is not named");
    assert!(!typst.contains("Each option has a default"));
    let warning = summary
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity == adoc_core::DiagnosticSeverity::Warning)
        .expect("a warning for the value");
    assert!(warning.message.contains("`print`"), "{}", warning.message);

    let id = engine
        .open(&root.join("guide/modules/ROOT/pages/configure.adoc"))
        .unwrap();
    let (summary, typst) = export(&mut engine, directory.path(), ExportTarget::Page(id));
    assert!(typst.contains("Each option has a default"));
    assert!(summary.diagnostics.is_empty(), "{:?}", summary.diagnostics);

    for page in [
        "ROOT/pages/index.adoc",
        "ROOT/pages/install.adoc",
        "ROOT/pages/use.adoc",
        "admin/pages/index.adoc",
        "admin/pages/backup.adoc",
        "admin/pages/restore.adoc",
        "admin/pages/empty.adoc",
    ] {
        let path = root.join("guide/modules").join(page);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!(":exclude-export:\n{text}")).unwrap();
    }
    let error = engine
        .export_blocking(
            ExportArgs {
                target: book(),
                output: directory.path().join("none.pdf"),
                theme: None,
                standards: Vec::new(),
                fonts_dir: None,
                typst: None,
                attributes: Vec::new(),
            },
            WAIT,
        )
        .unwrap_err();
    assert!(error.to_string().contains("exclude-export"), "{error}");
}

/// The book fixture's navigation file for `module`, and the place of the entry whose line
/// starts with `line`.
fn nav_entry(root: &Path, module: &str, line: &str) -> (PathBuf, adoc_core::SourceRange) {
    let file = root.join("guide/modules").join(module).join("nav.adoc");
    let text = fs::read_to_string(&file).unwrap();
    let start = text
        .find(line)
        .unwrap_or_else(|| panic!("{line:?} is not in {}", file.display()));
    (file, adoc_core::SourceRange::new(start, start + line.len()))
}

fn branch(file: PathBuf, entry: Option<adoc_core::SourceRange>) -> ExportTarget {
    ExportTarget::Branch {
        files: vec![file],
        entry,
    }
}

/// #825: a titled list exported as a book: its linked page is the preface, the entries under
/// it are the chapters, the list's title titles the book over the component's, and nothing
/// from elsewhere in the component, its start page included, is in it.
#[test]
fn a_navigation_branch_is_a_book_of_its_own() {
    let (directory, root, mut engine) = book_workspace("");
    let (file, range) = nav_entry(&root, "admin", ".xref:index.adoc[Administration]");
    let (summary, typst) = export(&mut engine, directory.path(), branch(file, Some(range)));
    let order = positions(
        &typst,
        &[
            "#adoc-title-page(title: [#\"Administration\"], subtitle: [#\"The Guide\"]",
            // No parts, so the contents start at the chapters.
            "#adoc-toc(min-level: 2)",
            "[#\"Administering the Guide\"]",
            "[#\"Backup\"]",
            "[#\"Recovery\"]",
            "[#\"Restore\"]",
            "[#\"Empty Page\"]",
        ],
    );
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert!(typst.contains("revision: [#\"Version 1.0\"]"));
    for absent in ["[#\"Welcome\"]", "[#\"Install\"]", "#adoc-part["] {
        assert!(!typst.contains(absent), "{absent} is in the book");
    }
    let names: Vec<String> = summary
        .sources
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["index.adoc", "backup.adoc", "restore.adoc", "empty.adoc"]
    );
    // The same list, as the module's navigation, which is that one list.
    let (file, _) = nav_entry(&root, "admin", ".xref");
    let (again, _) = export(&mut engine, directory.path(), branch(file, None));
    assert_eq!(again.sources, summary.sources);
}

/// An entry with entries under it: its page leads as the preface, xrefs inside the branch are
/// links into the book, and those to pages outside it are not.
#[test]
fn an_entry_s_branch_links_inside_and_not_outside() {
    let (directory, root, mut engine) = book_workspace("");
    let (file, range) = nav_entry(&root, "ROOT", "* xref:install.adoc[Install]");
    let (summary, typst) = export(&mut engine, directory.path(), branch(file, Some(range)));
    assert_eq!(summary.sources.len(), 2, "{:?}", summary.sources);
    let order = positions(
        &typst,
        &[
            "#adoc-title-page(title: [#\"Install\"], subtitle: [#\"The Guide\"]",
            "takes a few minutes",
            "[#\"Configure\"]",
        ],
    );
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert!(
        typst.contains("#adoc-link(label(\"p2#_options\"), [#\"the options\"])"),
        "{typst}"
    );
    assert!(
        !typst.contains("Start the product"),
        "Use is not in the branch"
    );
}

/// A navigation whose title links no page is led by its first page, and titled by the list.
#[test]
fn a_branch_without_a_page_of_its_own_is_led_by_its_first() {
    let (directory, root, mut engine) = book_workspace("");
    let (file, _) = nav_entry(&root, "ROOT", ".Getting Started");
    let (summary, typst) = export(&mut engine, directory.path(), branch(file, None));
    assert!(
        typst
            .contains("#adoc-title-page(title: [#\"Getting Started\"], subtitle: [#\"The Guide\"]"),
        "{typst}"
    );
    let names: Vec<String> = summary
        .sources
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["install.adoc", "configure.adoc", "use.adoc"]);
}

/// The lead page's own header sets the title page; a `pdf-title` for the whole component does
/// not title a branch; an excluded lead leaves no preface but still titles the book.
#[test]
fn the_lead_page_sets_the_title_page() {
    let (directory, root, mut engine) = book_workspace("");
    let antora = root.join("guide/antora.yml");
    let text = fs::read_to_string(&antora).unwrap();
    fs::write(
        &antora,
        format!("{text}asciidoc:\n  attributes:\n    pdf-title: The Whole Guide\n"),
    )
    .unwrap();
    engine.open_workspace(vec![root.clone()]).unwrap();
    assert!(engine.wait_for_workers(WAIT));
    let (file, range) = nav_entry(&root, "admin", ".xref:index.adoc[Administration]");
    let (_, typst) = export(
        &mut engine,
        directory.path(),
        branch(file.clone(), Some(range)),
    );
    assert!(
        typst.contains("#adoc-title-page(title: [#\"Administration\"]"),
        "{typst}"
    );

    mark(
        &root,
        "admin/pages/index.adoc",
        ":pdf-title: Admin Handbook\n:author: Ada Writer\n:revnumber: 2.5\n:revdate: 2026-12-01",
    );
    let (_, typst) = export(
        &mut engine,
        directory.path(),
        branch(file.clone(), Some(range)),
    );
    assert!(
        typst.contains(
            "#adoc-title-page(title: [#\"Admin Handbook\"], subtitle: [#\"The Guide\"], \
             authors: [#\"Ada Writer\"], revision: [#\"Version 2.5, 2026-12-01\"]"
        ),
        "{typst}"
    );

    mark(&root, "admin/pages/index.adoc", ":exclude-export:");
    let (summary, typst) = export(&mut engine, directory.path(), branch(file, Some(range)));
    assert!(typst.contains("#adoc-title-page(title: [#\"Admin Handbook\"]"));
    assert!(!typst.contains("[#\"Administering the Guide\"]"));
    assert!(summary.sources[0].ends_with("backup.adoc"));

    // A branch whose entry has gone is refused.
    let error = engine
        .export_blocking(
            ExportArgs {
                target: branch(
                    root.join("guide/modules/admin/nav.adoc"),
                    Some(adoc_core::SourceRange::new(9999, 10000)),
                ),
                output: directory.path().join("gone.pdf"),
                theme: None,
                standards: Vec::new(),
                fonts_dir: None,
                typst: None,
                attributes: Vec::new(),
            },
            WAIT,
        )
        .unwrap_err();
    assert!(error.to_string().contains("no longer there"), "{error}");
}
